// SPDX-License-Identifier: Apache-2.0
//! team174 (USER s174 #310: "get bitter teams going so I can play 3v3 ... feel like a native basketball videogame"): 3-on-3
//! half-court streetball on the retail Projects court, child module of hoop171.rs (reuses its ball physics, shot model, mocap
//! bodies (hoop173), arm IK, sounds). STILWATER_TEAM174 (default ON, =0 = c173_1: E starts the 1v1 at once).
//!  - Mode select at the court (E): 3 ON 3 vs VICE KINGS / LOS CARNALES / WESTSIDE ROLLERZ, or 1 ON 1 (today's hoop172 mode).
//!  - Teams = SR1 gangs (retail ped presets VERIFIED in character.xtbl; the retail gang outfits are already in gang colours):
//!    3rd Street Saints = the player + 2 Saints (TS_X_M_KillaB / TS_X_M_KillaC, the purple-jacket Saints) vs 3 rivals of the picked gang.
//!  - Rules (GUESSED from FIBA 3x3): east half court, to 21, 2s and 3s by the arc, alternate possession after a make (check ball
//!    at the top), defensive rebound / steal = clear past the arc, 12 s shot clock (violation = turnover, rim touch resets),
//!    out of bounds = loose ball at the fence / past the centre line (last touch loses it), 10:00 game clock.
//!  - Passing (RMB / R, pad A): to the teammate the stick points at (none = the open man), chest pass or bounce pass (a defender
//!    near the lane), lead pass to a cutter, interceptions of passes thrown through a defender. Defence: RMB / R = switch to the
//!    defender nearest the ball. X (pad LB) = call a screen; with a homie holding the ball RMB = call for it.
//!  - Teammate + rival AI: spacing slots (top / wings / corners), cuts when their man ball-watches, screens (pick-and-roll), give
//!    and go, iso for the rivals' best player, man-to-man with switches on screens, help + recover, box out + rebound, contests,
//!    blocks, steals, bumps on drives (bodies are solid). Homies give the ball back to you ~70% (GUESSED: you are the star).
//!  - Per-player stats PTS REB AST STL BLK + FG for the box score; everything published read-only for look174 (HoopView174).
//! Every rule / number here is GUESSED unless marked VERIFIED (SR1 has no basketball).
use super::*;
use crate::entities::{Anim, GpuChar, LoadedChar, advance_global, load_char, palette_of, upload_char};
use sr_character::Locomotion;
use std::sync::mpsc::{Receiver, channel};

pub(in crate::app) fn on174() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    hoop172::on172() && *ON.get_or_init(|| std::env::var("STILWATER_TEAM174").map_or(true, |v| v.trim() != "0"))
}
static ACTIVE: AtomicBool = AtomicBool::new(false);
static MENU: AtomicBool = AtomicBool::new(false);
/// 3v3 running or the mode menu open: the player controller gets no keys (team174 moves the player's body itself).
pub(super) fn menu_open() -> bool {
    MENU.load(Ordering::Relaxed)
}
pub(super) fn blocks_keys() -> bool {
    ACTIVE.load(Ordering::Relaxed) || MENU.load(Ordering::Relaxed)
}

// ---------------------------------------------------------------- read-only view for look174 (board 19:2xZ INTERFACE)
#[derive(Clone, Debug, Default)]
pub(crate) struct TeamView174 {
    pub name: String,
    pub tag: String,
    /// 0 Saints, 1 Vice Kings, 2 Los Carnales, 3 Westside Rollerz, 9 CPU (1v1)
    pub gang: u8,
    pub prim: [f32; 3],
    pub sec: [f32; 3],
    pub score: u32,
}
#[derive(Clone, Debug, Default)]
pub(crate) struct PlayerView174 {
    pub team: u8,
    pub name: String,
    pub feet: Vec3,
    pub facing: f32,
    pub has_ball: bool,
    pub user: bool,
    /// 0 none, 1 jump shot, 2 layup, 3 dunk, 4 contest, 5 pass, 6 catch, 7 screen, 8 celebrate
    pub act: u8,
    /// shot meter 0..1 while shooting (green 0.80-0.90)
    pub meter: Option<f32>,
    /// PTS REB AST STL BLK
    pub stats: [u32; 5],
    /// FG makes, FG shots, 3PT makes
    pub fg: [u32; 3],
}
#[derive(Clone, Debug, Default)]
pub(crate) struct EventView174 {
    /// 1 make2, 2 make3, 3 dunk, 4 block, 5 steal, 6 miss, 7 turnover (shot clock / out of bounds), 8 check, 9 game over,
    /// 10 and-one (unused), 11 assist
    pub kind: u8,
    pub team: u8,
    pub player: usize,
    pub points: u32,
    pub frame: u64,
}
#[derive(Clone, Debug, Default)]
pub(crate) struct MenuView174 {
    pub title: String,
    pub items: Vec<String>,
    pub sel: usize,
}
#[derive(Clone, Debug, Default)]
pub(crate) struct HoopView174 {
    /// 1 = 1v1, 3 = 3v3, 0 = only the menu is open
    pub mode: u8,
    pub teams: [TeamView174; 2],
    pub target: u32,
    pub clock: f32,
    pub shot_clock: Option<f32>,
    /// 0 home, 1 away, 2 loose / shot in the air
    pub poss: u8,
    pub hoop: usize,
    pub ball: Vec3,
    pub players: Vec<PlayerView174>,
    pub user: usize,
    pub pass_to: Option<usize>,
    pub event: Option<EventView174>,
    pub over: bool,
    pub check: bool,
    pub menu: Option<MenuView174>,
    pub frame: u64,
    /// seconds since the tip (< 0 = intro, seconds until the tip)
    pub started: f32,
}

// ---------------------------------------------------------------- gangs (presets VERIFIED: research/interiors/xtbl/character.xtbl)
pub(super) struct Gang {
    pub(super) name: &'static str,
    pub(super) tag: &'static str,
    pub(super) prim: [f32; 3],
    pub(super) sec: [f32; 3],
    /// [best player (iso), 2, 3]; Saints slot 0 = the player
    pub(super) presets: [&'static str; 3],
    pub(super) nums: [u32; 3],
}
/// Colours GUESSED from the retail gang looks (Saints purple, Vice Kings gold, Carnales red, Rollerz blue).
pub(super) const GANGS: [Gang; 4] = [
    Gang { name: "3RD STREET SAINTS", tag: "SAINTS", prim: [0.42, 0.16, 0.64], sec: [0.95, 0.93, 0.98], presets: ["", "TS_X_M_KillaB", "TS_X_M_KillaC"], nums: [3, 12, 23] },
    Gang { name: "VICE KINGS", tag: "VICE KINGS", prim: [0.97, 0.76, 0.12], sec: [0.12, 0.09, 0.05], presets: ["VK_X_M_Killa1-02", "VK_X_M_Thug1-01", "VK_X_M_Thug2-02"], nums: [1, 7, 34] },
    Gang { name: "LOS CARNALES", tag: "CARNALES", prim: [0.80, 0.10, 0.12], sec: [0.10, 0.10, 0.10], presets: ["LC_X_M_Killa1-01", "LC_X_M_Thug1-01", "LC_X_M_Thug2-01"], nums: [5, 11, 21] },
    Gang { name: "WESTSIDE ROLLERZ", tag: "ROLLERZ", prim: [0.16, 0.38, 0.88], sec: [0.88, 0.88, 0.90], presets: ["WR_X_M_Killa2-01", "WR_X_M_Thug1-01", "WR_X_M_Thug2-01"], nums: [8, 15, 44] },
];
const MENU_ITEMS: [&str; 4] = ["3 ON 3  -  vs VICE KINGS", "3 ON 3  -  vs LOS CARNALES", "3 ON 3  -  vs WESTSIDE ROLLERZ", "1 ON 1  -  vs CPU"];

// ---------------------------------------------------------------- tuning (GUESSED)
const BODY_R: f32 = 0.40; // hoop176: was 0.36 (see hoop172)
const RUN_V: f32 = 4.7;
const SPRINT_V: f32 = 6.3;
const ACC: f32 = 16.0;
const SHOT_CLOCK: f32 = 12.0; // FIBA 3x3
const GAME_CLOCK: f32 = 600.0; // 10:00 (FIBA 3x3)
const PASS_V: f32 = 10.5; // chest pass speed m/s (GUESSED)
const GIVE_BACK: f32 = 0.7; // homie gives it back to you (GUESSED)

/// move175 KIT175 (USER row: "Saints purple vs Rollerz blue hard to tell apart": every retail gang outfit is nearly black on the court):
/// the shirt of a 3v3 body in its team colour. Shirt = the texels under triangles skinned to the torso / arms that are not skin; the
/// cloth shading and light prints stay. Runs on the loader thread, own texture names (street peds of the same preset keep the retail
/// clothes). Colours GUESSED. STILWATER_KIT175=0 = retail outfits.
fn dress175(c: &mut LoadedChar, preset: &str) {
    if !m175() || std::env::var("STILWATER_KIT175").is_ok_and(|v| v.trim() == "0") {
        return;
    }
    let col = match preset.get(..2).unwrap_or("") {
        "TS" => [0.60f32, 0.26, 0.92],
        "VK" => [0.96, 0.74, 0.10],
        "LC" => [0.80, 0.09, 0.10],
        "WR" => [0.14, 0.60, 1.0],
        _ => return,
    };
    let rig = &c.ch.rig;
    let torso: Vec<bool> = rig.bones.iter().map(|b| ["Spine", "Clavicle", "UpperArm", "ForeTwist"].iter().any(|k| b.name.contains(k))).collect();
    let mut done: Vec<String> = Vec::new();
    for ti in 0..c.textures.len() {
        let name = c.textures[ti].name.clone();
        let (w, h) = (c.textures[ti].w as usize, c.textures[ti].h as usize);
        let low = name.to_ascii_lowercase();
        if ["head", "chain", "gld", "hair", "eye", "hand", "body"].iter().any(|k| low.contains(k)) || w < 8 || h < 8 || c.textures[ti].rgba.len() != w * h * 4 {
            continue;
        }
        let mut mask = vec![false; w * h];
        let mut tint = [1.0f32; 3]; // grey cloth textures get their (very dark) gang colour from the material tint
        let mut hit = false;
        for part in &c.ch.parts {
            for d in &part.draws {
                let Some(m) = part.materials.get(d.material) else { continue };
                if !m.diffuse.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(&name)) || m.kind != sr_character::MaterialKind::Opaque || m.subsurf.is_some() {
                    continue;
                }
                let ix = &part.indices[d.first as usize..(d.first + d.count) as usize];
                // move176: whole pieces of cloth (triangles sharing vertices = one UV island): a shirt keeps its hem even where that is
                // skinned to the hips (was: purple chest, grey belly). Pieces that reach the lower legs stay as they are.
                let mut root: std::collections::HashMap<u32, u32> = Default::default();
                fn top(m: &mut std::collections::HashMap<u32, u32>, a: u32) -> u32 {
                    let mut x = a;
                    while let Some(&p) = m.get(&x) && p != x {
                        x = p;
                    }
                    m.insert(a, x);
                    x
                }
                for t in ix.chunks_exact(3) {
                    let a = top(&mut root, t[0]);
                    for &k in &t[1..] {
                        let b = top(&mut root, k);
                        root.insert(b, a);
                    }
                }
                let mut isl: std::collections::HashMap<u32, [u32; 3]> = Default::default(); // torso, lower leg, all
                for t in ix.chunks_exact(3) {
                    let r = top(&mut root, t[0]);
                    let e = isl.entry(r).or_default();
                    e[2] += 1;
                    for &k in t {
                        let v = &part.vertices[k as usize];
                        let j = (0..4).max_by(|a, b| v.weights[*a].partial_cmp(&v.weights[*b]).unwrap()).unwrap();
                        let j = v.joints[j] as usize;
                        if torso.get(j).copied().unwrap_or(false) {
                            e[0] += 1;
                        } else if rig.bones.get(j).is_some_and(|b| ["Calf", "Foot", "Toe"].iter().any(|k| b.name.contains(k))) {
                            e[1] += 1;
                        }
                    }
                }
                for tri in ix.chunks_exact(3) {
                    let piece = isl.get(&top(&mut root, tri[0])).is_some_and(|e| e[1] == 0 && e[0] >= e[2]); // a third of the corners on the torso
                    let v = [&part.vertices[tri[0] as usize], &part.vertices[tri[1] as usize], &part.vertices[tri[2] as usize]];
                    let on = piece || v.iter().all(|v| {
                        let k = (0..4).max_by(|a, b| v.weights[*a].partial_cmp(&v.weights[*b]).unwrap()).unwrap();
                        torso.get(v.joints[k] as usize).copied().unwrap_or(false)
                    });
                    if !on {
                        continue;
                    }
                    hit = true;
                    tint = [m.tint[0], m.tint[1], m.tint[2]];
                    let p: Vec<[f32; 2]> = v.iter().map(|v| [v.uv[0] * w as f32, v.uv[1] * h as f32]).collect();
                    let (x0, x1) = (p.iter().map(|q| q[0]).fold(f32::MAX, f32::min), p.iter().map(|q| q[0]).fold(f32::MIN, f32::max));
                    let (y0, y1) = (p.iter().map(|q| q[1]).fold(f32::MAX, f32::min), p.iter().map(|q| q[1]).fold(f32::MIN, f32::max));
                    if !(x1 - x0 < w as f32 && y1 - y0 < h as f32) {
                        continue;
                    }
                    let e = |a: [f32; 2], b: [f32; 2], x: f32, y: f32| (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0]);
                    let area = e(p[0], p[1], p[2][0], p[2][1]);
                    let s = if area < 0.0 { -1.0 } else { 1.0 };
                    let pad = 1.2 * ((x1 - x0).max(y1 - y0)).max(1.0);
                    for y in y0.floor() as i32 - 1..=y1.ceil() as i32 + 1 {
                        for x in x0.floor() as i32 - 1..=x1.ceil() as i32 + 1 {
                            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                            if (0..3).all(|k| s * e(p[k], p[(k + 1) % 3], fx, fy) >= -pad) {
                                mask[y.rem_euclid(h as i32) as usize * w + x.rem_euclid(w as i32) as usize] = true;
                            }
                        }
                    }
                }
            }
        }
        if !hit {
            continue;
        }
        let px = &mut c.textures[ti].rgba;
        let skin = |r: f32, g: f32, b: f32| r > 70.0 && r > g * 1.12 && g > b * 1.03 && r - b > 28.0;
        let (mut sum, mut n) = (0.0f64, 0u32);
        for (k, on) in mask.iter_mut().enumerate() {
            let (r, g, b) = (px[k * 4] as f32, px[k * 4 + 1] as f32, px[k * 4 + 2] as f32);
            if *on && skin(r, g, b) && !preset.starts_with("VK") {
                *on = false;
            }
            if *on {
                sum += (0.3 * r + 0.59 * g + 0.11 * b) as f64;
                n += 1;
            }
        }
        if n < 64 {
            continue;
        }
        let mean = (sum / n as f64) as f32;
        for (k, on) in mask.iter().enumerate() {
            if !*on {
                for ch in 0..3 {
                    // the tint goes away below: keep it in the texels that are not shirt
                    let v = (px[k * 4 + ch] as f32 / 255.0) * tint[ch].max(0.0).powf(1.0 / 2.2);
                    px[k * 4 + ch] = (v.min(1.0) * 255.0) as u8;
                }
                continue;
            }
            let l = 0.3 * px[k * 4] as f32 + 0.59 * px[k * 4 + 1] as f32 + 0.11 * px[k * 4 + 2] as f32;
            let s = (0.86 + (l - mean) / 90.0).clamp(0.35, 1.12);
            let white = smooth((l - mean - 95.0) / 60.0); // light prints / trims stay light
            for ch in 0..3 {
                let v = (col[ch] * s).min(1.0) * (1.0 - white) + 0.95 * white;
                px[k * 4 + ch] = (v * 255.0) as u8;
            }
        }
        log::info!("move175: {preset}: team shirt on {name} ({w}x{h}, {} texels, mean {mean:.0}, tint {tint:.2?})", n);
        done.push(name);
    }
    for t in c.textures.iter_mut() {
        if done.contains(&t.name) {
            t.name = format!("kit175_{}_{}", &preset[..2].to_ascii_lowercase(), t.name); // move176: the gang in the name (Saints KillaB + Rollerz Killa2 wear the same retail shirt file = both came out purple)
        }
    }
    for part in c.ch.parts.iter_mut() {
        for m in part.materials.iter_mut() {
            if let Some(d) = m.diffuse.as_mut()
                && done.iter().any(|x| x.eq_ignore_ascii_case(d))
            {
                *d = format!("kit175_{}_{}", &preset[..2].to_ascii_lowercase(), d.to_ascii_lowercase());
                m.tint = [1.0; 4];
            }
        }
    }
}

// ---------------------------------------------------------------- bodies (GPU side, lives in Running.hoop174)
struct CharSlot {
    ch: Option<GpuChar>,
    rx: Option<Receiver<Option<Box<LoadedChar>>>>,
    failed: bool,
    up175: Option<super::hoop175_load::CharUp>, // world175: textures going up staged
}
#[derive(Default)]
pub(in crate::app) struct Gfx174 {
    chars: std::collections::HashMap<String, CharSlot>,
    /// bodies 1..5 (index 0 = body 1): preset, palette, transform, shown
    want: [String; 5],
    pal: [Vec<Mat4>; 5],
    xf: [Mat4; 5],
    show: [bool; 5],
}
impl Gfx174 {
    fn request(&mut self, preset: &str, packs: &Option<std::path::PathBuf>) {
        if preset.is_empty() || self.chars.contains_key(preset) {
            return;
        }
        let Some(dir) = packs.clone().or_else(|| std::env::var_os("SR1_PACKFILES").map(Into::into)) else {
            self.chars.insert(preset.to_string(), CharSlot { ch: None, rx: None, failed: true, up175: None });
            return;
        };
        let (tx, rx) = channel();
        let p = preset.to_string();
        let _ = std::thread::Builder::new().name("team174".into()).spawn(move || {
            let load = || -> Option<Box<LoadedChar>> {
                let packs = sr_formats::vpp::PackSet::open_dir(&dir).ok()?;
                let assets = sr_character::Assets::from_packset(std::sync::Arc::new(packs));
                match load_char(&assets, &p) {
                    Ok(mut c) => {
                        dress175(&mut c, &p); // move175: team shirt
                        c.prebuild_textures();
                        Some(Box::new(c))
                    }
                    Err(e) => {
                        log::warn!("team174: preset {p}: {e}");
                        None
                    }
                }
            };
            let _ = tx.send(load());
        });
        self.chars.insert(preset.to_string(), CharSlot { ch: None, rx: Some(rx), failed: false, up175: None });
    }
    /// at most one upload per frame (no hitch)
    fn poll(&mut self, renderer: &mut sr_render::Renderer) {
        for (name, s) in self.chars.iter_mut() {
            if s.ch.is_some() || s.failed {
                continue;
            }
            if let Some(u) = s.up175.as_mut() { // world175: textures over several frames, then the models
                if u.step(renderer) && let Some(u) = s.up175.take() {
                    s.ch = u.finish(renderer, name);
                    s.failed = s.ch.is_none();
                }
                return;
            }
            let Some(rx) = &s.rx else { continue };
            if let Ok(mut m) = rx.try_recv() {
                s.rx = None;
                if super::hoop175_load::on175() && let Some(c) = m.take() { // world175
                    s.up175 = Some(super::hoop175_load::CharUp::new(c));
                    return;
                }
                match m.and_then(|c| upload_char(renderer, *c)) {
                    Some(c) => {
                        log::info!("team174: body {name} ready ({} bones, {} locomotion clips)", c.ch.rig.bones.len(), c.clips.len());
                        s.ch = Some(c);
                    }
                    None => {
                        log::warn!("team174: body {name} failed");
                        s.failed = true;
                    }
                }
                return;
            }
        }
    }
    fn ready(&self, preset: &str) -> bool {
        self.chars.get(preset).is_some_and(|s| s.ch.is_some() || s.failed)
    }
    fn get(&self, preset: &str) -> Option<&GpuChar> {
        self.chars.get(preset).and_then(|s| s.ch.as_ref())
    }
    /// The 5 AI bodies (call next to hoop171_instances).
    pub(in crate::app) fn instances(&self) -> Vec<sr_render::EntityInstance<'_>> {
        let mut out = Vec::new();
        if !ACTIVE.load(Ordering::Relaxed) || !playing() {
            return out;
        }
        for b in 0..5 {
            if !self.show[b] || self.pal[b].is_empty() {
                continue;
            }
            if let Some(c) = self.get(&self.want[b]) {
                for model in &c.models {
                    out.push(sr_render::EntityInstance { model, transform: self.xf[b], palette: Some(&self.pal[b]), paint: [1.0; 3] });
                }
            }
        }
        out
    }
}

// ---------------------------------------------------------------- game state
#[derive(Clone, Copy, Debug, PartialEq)]
enum Plan {
    Clear,
    Size,
    Drive,
    Pnr,
}

#[derive(Clone, Copy, Debug)]
struct Pass {
    from: usize,
    to: usize,
    t: f32,
    dur: f32,
    p0: Vec3,
    p1: Vec3,
    bounce: bool,
    /// interceptor + time it reaches the ball
    picked: Option<(usize, f32)>,
}

#[derive(Clone, Copy, Debug)]
struct Shot {
    by: usize,
    team: u8,
    pts: u32,
    kind: Kind,
    hits: Hits,
    t: f32,
    valid: bool,
    block: Option<(f32, usize)>,
    blocked: bool,
    assist: Option<usize>,
}

struct Pl {
    team: u8,
    name: String,
    preset: String,
    feet: Vec3,
    facing: f32,
    vel: Vec3,
    act: Option<Act>,
    mv: Option<hoop172::Mv>,
    side: f32,
    phase: f32,
    cross: Option<f32>,
    catch_t: Option<f32>,
    pass_t: Option<(f32, Vec3)>,
    anim: Anim,
    clock: hoop173::Clock,
    hands: [Vec3; 2],
    stats: [u32; 5],
    fg: [u32; 3],
    mark: usize,
    // AI
    slot: usize,
    slot_t: f32,
    cut: f32,
    cut_to: Vec3,
    screen: Option<(usize, f32)>,
    roll: f32,
    plan: Plan,
    plan_t: f32,
    drive_side: f32,
    blocked_t: f32,
    hold_t: f32,
    give_t: f32,
    give_back: bool,
    lag: Vec3,
    steal_cd: f32,
    swipe: f32,
    react: Option<f32>,
    stumble: f32,
    celebrate: f32,
    gng: f32,
    speed_cap: f32,
    sk: hoop174_shot::Skill, // shot175
    /// move175: rebound jump (seconds since it started), cooldown; no new cut before cut_cd
    reb: Option<f32>,
    reb_cd: f32,
    cut_cd: f32,
    /// beaten off the dribble (seconds left)
    sk_beat: f32,
}

pub(super) struct Team {
    opp: usize,
    pl: Vec<Pl>,
    user: usize,
    holder: Option<usize>,
    score: [u32; 2],
    poss: u8,
    cleared: bool,
    shot_clock: f32,
    clock: f32,
    check: Option<(f32, u8)>,
    live_t: f32,
    intro: f32,
    pass: Option<Pass>,
    shot: Option<Shot>,
    last_pass: Option<(usize, usize, f32)>,
    last_touch: u8,
    loose_t: f32,
    event: Option<EventView174>,
    frame: u64,
    seed: u32,
    over: Option<f32>,
    auto: bool,
    pass_to: Option<usize>,
    log_t: f32,
    started: f32,
    prev_pad: u32,
    prev_rmb: bool,
    pose_dt: f32,
    bark_t: f32,
    force: Option<String>,
    rim_reset: bool,
    evshot: Option<String>,
    /// move175 QA: body the cam: verb looks at
    cam_i: Option<usize>,
    fast: u32,
    /// QA (EVSHOT): frame burst left, step, label
    burst: (u32, u32, &'static str),
}

struct Menu {
    sel: usize,
}

#[derive(Default)]
struct Side {
    team: Option<Team>,
    menu: Option<Menu>,
    last: usize,
    view: Option<HoopView174>,
    hud: Option<crate::mission::hud::Hoop171View>,
    frame: u64,
    shot: Option<String>,
}
thread_local! { static SIDE: std::cell::RefCell<Side> = std::cell::RefCell::new(Side::default()); }

fn rnd(s: &mut u32) -> f32 {
    *s ^= *s << 13;
    *s ^= *s >> 17;
    *s ^= *s << 5;
    *s as f32 / u32::MAX as f32
}
// move175: rebound jump timeline (clip move_jump2: dip, takeoff, land)
pub(super) const REB_T0: f32 = 0.18;
pub(super) const REB_AIR: f32 = 0.55;
pub(super) const REB_END: f32 = 1.05;
pub(super) fn reb_lift(t: f32) -> f32 {
    let u = (t - REB_T0) / REB_AIR;
    if (0.0..=1.0).contains(&u) { 0.34 * 4.0 * u * (1.0 - u) } else { 0.0 } // + ~0.25 m in the clip itself
}
/// hoop176: where the ball is when the hands of a jump that starts NOW are at the top. The real ball physics run ahead; None while it still
/// goes in or is not at hand height then (was: a plain parabola = he jumped at a ball that hit the rim once more).
pub(super) fn reb_at176(ball: &Ball) -> Option<Vec3> {
    if ball.p.y < FLOOR + 1.6 {
        return None;
    }
    let mut b = *ball;
    let mut hits = Hits::default();
    for _ in 0..96 {
        // 0.40 s, bounces on the rim / board included (a ball off the rim is at hand height less than 0.4 s after its last touch)
        if b.step(1.0 / 240.0, &mut hits) || hits.floor > 0 {
            return None;
        }
    }
    (b.v.y < 0.6 && b.p.y > FLOOR + 2.2 && b.p.y < FLOOR + 2.92).then(|| floor_at(b.p))
}
/// where both hands hold / reach for the ball during a rebound jump (world)
pub(super) fn reb_hands(feet: Vec3, facing: f32, t: f32) -> Vec3 {
    let k = smooth((t - 0.6) / 0.3);
    feet + Vec3::Y * ((reb_lift(t) + 2.32) * (1.0 - k) + 1.18 * k) + fwd_of(facing) * (0.16 + 0.2 * k)
}
fn qa_burst() -> bool {
    std::env::var("STILWATER_TEAM174_EVSHOT").is_ok_and(|v| v.trim() == "2")
}
fn m175() -> bool {
    hoop174_loco::move175_on()
}
fn floor_at(p: Vec3) -> Vec3 {
    Vec3::new(p.x, FLOOR, p.z)
}
const H: usize = hoop172::HOOP;
fn rimh() -> Vec3 {
    rim(H)
}
fn sidev() -> Vec3 {
    let o = out_dir(H);
    Vec3::new(-o.z, 0.0, o.x)
}
/// Court spot `d` m from the rim at `ang` degrees from the straight-out line (+ = towards +side).
fn spot(d: f32, ang: f32) -> Vec3 {
    let a = ang.to_radians();
    floor_at(rimh() + (out_dir(H) * a.cos() + sidev() * a.sin()) * d)
}
/// along the court from the rim towards the centre line (m)
fn along(p: Vec3) -> f32 {
    flat(p - rimh()).dot(out_dir(H))
}
fn along_max() -> f32 {
    along(centre()) - 0.3
}
fn clamp_court(p: Vec3) -> Vec3 {
    let mut q = Vec3::new(p.x.clamp(FX[0] + 0.35, FX[1] - 0.35), FLOOR, p.z.clamp(FZ[0] + 0.35, FZ[1] - 0.35));
    let a = along(q);
    if a > along_max() {
        q -= out_dir(H) * (a - along_max());
    }
    q
}
fn drim(p: Vec3) -> f32 {
    flat(rimh() - p).length()
}
fn to_rim(p: Vec3) -> Vec3 {
    flat(rimh() - p).normalize_or(-out_dir(H))
}
const SLOTS: [(f32, f32); 5] = [(6.9, 0.0), (6.4, 50.0), (6.4, -50.0), (6.3, 86.0), (6.3, -86.0)];

fn cpu_meter(seed: &mut u32, kind: Kind, skill: f32) -> f32 {
    let x = rnd(seed);
    let s = if rnd(seed) < 0.5 { -1.0 } else { 1.0 };
    let m: f32 = if kind != Kind::Jump {
        if x < 0.74 + 0.1 * skill { 0.85 } else { 0.85 + s * 0.09 }
    } else if x < 0.5 + 0.12 * skill {
        0.85
    } else if x < 0.86 {
        0.85 + s * 0.075
    } else {
        0.85 + s * 0.15
    };
    m.min(0.99)
}

/// Shot error -> launch velocity (same tuning as hoop171_release / hoop172 aim: GUESSED).
fn aim(p0: Vec3, kind: Kind, e: f32, k_seed: f32) -> Vec3 {
    let r = rimh();
    let d = flat(r - p0).length();
    let dir = flat(r - p0).normalize_or(Vec3::X);
    let side = Vec3::new(-dir.z, 0.0, dir.x);
    let scale = 0.6 + d / 7.0;
    let long = if e == 0.0 { 0.0 } else { e.signum() * (0.10 + 1.3 * e.abs()) * scale };
    let k = ((k_seed * 2.399 + 1.3).sin() + (d * 3.1).cos() * 0.5).clamp(-1.0, 1.0);
    let lat = k * 0.9 * e.abs() * scale;
    let t = r + dir * long + side * lat;
    let base = match kind {
        Kind::Layup => 62f32,
        _ if d < 2.0 => 58f32,
        _ => 52f32,
    };
    // team174: close / low releases (layups from under the rim) clipped the front rim at 62 deg (test team174_green_shots_go_in:
    // apex only 0.11 m over the ring) -> steepen until the ball clears the front of the ring by 0.17 m (GUESSED margin)
    let mut best = None;
    for k in 0..8 {
        let ang = (base + 3.0 * k as f32).to_radians();
        let Some(v) = launch(p0, t, ang) else { continue };
        let vh = flat(v).length().max(1e-3);
        let x = (flat(t - p0).length() - RING_R - 0.04).max(0.0);
        let tt = x / vh;
        let y = p0.y + v.y * tt - 0.5 * G * tt * tt;
        best = Some(v);
        if y - t.y > BALL_R + RING_T + 0.17 || x <= 0.0 {
            break;
        }
    }
    best.unwrap_or(dir * 4.0 + Vec3::Y * 4.0)
}

fn new_pl(team: u8, name: String, preset: String, feet: Vec3, mark: usize, seed: u32) -> Pl {
    Pl {
        team,
        name,
        preset,
        feet,
        facing: face(feet, rimh()),
        vel: Vec3::ZERO,
        act: None,
        mv: None,
        side: 1.0,
        phase: 0.5,
        cross: None,
        catch_t: None,
        pass_t: None,
        sk: Default::default(), // shot175
        anim: Anim::new(Locomotion::Idle, 0.0),
        clock: hoop173::Clock::default(),
        hands: [feet + Vec3::Y; 2],
        stats: [0; 5],
        fg: [0; 3],
        mark,
        slot: 0,
        slot_t: 0.0,
        cut: 0.0,
        cut_to: feet,
        screen: None,
        roll: 0.0,
        plan: Plan::Size,
        plan_t: 0.0,
        drive_side: 1.0,
        blocked_t: 0.0,
        hold_t: 0.0,
        give_t: 0.8,
        give_back: true,
        lag: feet,
        steal_cd: 2.0 + (seed % 7) as f32 * 0.3,
        swipe: 0.0,
        react: None,
        stumble: 0.0,
        celebrate: 0.0,
        gng: 0.0,
        speed_cap: 1.0,
        reb: None,
        reb_cd: 0.0,
        cut_cd: 2.0 + (seed % 5) as f32,
        sk_beat: 0.0,
    }
}

impl Team {
    fn new(opp: usize, player_name: String) -> Team {
        let g0 = &GANGS[0];
        let go = &GANGS[opp];
        let mut pl = Vec::new();
        // QA / look: STILWATER_TEAM174_HOMIES=<preset>,<preset> overrides the two Saints
        let ov: Vec<String> = std::env::var("STILWATER_TEAM174_HOMIES").ok().map(|v| v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default();
        for i in 0..3 {
            let name = if i == 0 { player_name.clone() } else { format!("{} #{}", g0.tag, g0.nums[i]) };
            let preset = if i > 0 && ov.len() >= i { ov[i - 1].clone() } else { g0.presets[i].to_string() };
            pl.push(new_pl(0, name, preset, spot(6.0, -40.0 + 40.0 * i as f32), 3 + i, 17 + i as u32));
        }
        for i in 0..3 {
            let short = ["3SS", "VK", "LC", "WR"][opp];
            pl.push(new_pl(1, format!("{} #{}", short, go.nums[i]), go.presets[i].to_string(), spot(4.5, -40.0 + 40.0 * i as f32), i, 31 + i as u32));
        }
        // court slots differ per player so the start spacing looks natural
        pl[1].slot = 1;
        pl[2].slot = 4;
        pl[4].slot = 2;
        pl[5].slot = 3;
        Team {
            opp,
            pl,
            user: 0,
            holder: None,
            score: [0; 2],
            poss: 0,
            cleared: true,
            shot_clock: SHOT_CLOCK,
            clock: GAME_CLOCK,
            check: None,
            live_t: 0.0,
            intro: 3.0,
            pass: None,
            shot: None,
            last_pass: None,
            last_touch: 0,
            loose_t: 0.0,
            event: None,
            frame: 0,
            seed: 0x51ed_270b ^ (opp as u32 * 7919),
            over: None,
            auto: false,
            pass_to: None,
            log_t: 0.0,
            started: 0.0,
            prev_pad: 0,
            prev_rmb: false,
            pose_dt: 1.0 / 60.0,
            bark_t: 2.0,
            force: None,
            rim_reset: false,
            evshot: None,
            cam_i: None,
            fast: 1,
            burst: (0, 1, ""),
        }
    }
    fn ev(&mut self, kind: u8, team: u8, player: usize, points: u32) {
        self.event = Some(EventView174 { kind, team, player, points, frame: self.frame });
        if std::env::var("STILWATER_TEAM174_EVSHOT").is_ok_and(|v| v.trim() == "1") && matches!(kind, 1 | 2 | 3 | 4 | 5 | 11) {
            self.evshot = Some(format!("ev{}_{}_{}", self.frame, kind, player));
        }
    }
    fn mates(&self, i: usize) -> [usize; 2] {
        let b = if i < 3 { 0 } else { 3 };
        let mut o = [0; 2];
        let mut k = 0;
        for j in b..b + 3 {
            if j != i && k < 2 {
                o[k] = j;
                k += 1;
            }
        }
        o
    }
    fn opps(&self, i: usize) -> [usize; 3] {
        if i < 3 { [3, 4, 5] } else { [0, 1, 2] }
    }
    /// defender guarding `i` (the opponent whose mark is i), else the nearest opponent
    fn defender_of(&self, i: usize) -> usize {
        let o = self.opps(i);
        o.iter().copied().find(|&j| self.pl[j].mark == i).unwrap_or_else(|| self.nearest_of(o, self.pl[i].feet))
    }
    fn nearest_of(&self, set: [usize; 3], p: Vec3) -> usize {
        let mut best = (f32::MAX, set[0]);
        for j in set {
            let d = flat(self.pl[j].feet - p).length();
            if d < best.0 {
                best = (d, j);
            }
        }
        best.1
    }
    /// how open `i` is (distance to the nearest opponent)
    fn openness(&self, i: usize) -> f32 {
        let p = self.pl[i].feet;
        self.opps(i).iter().map(|&j| flat(self.pl[j].feet - p).length()).fold(f32::MAX, f32::min)
    }
    fn ai(&self, i: usize) -> bool {
        self.auto || i != self.user
    }
    /// Retail gang voice line (persona situation names VERIFIED in persona_situations.xtbl; which situation fits which play is
    /// GUESSED): rivals talk trash ('observe - PC (insult ...)'), congratulate themselves, your homies hype you up
    /// ('combat - congratulate player'). At most one line every 4 s, never from the player's own body.
    fn bark(&mut self, i: usize, situation: &str, chance: f32) {
        if i == 0 || self.bark_t > 0.0 || i >= self.pl.len() || rnd(&mut self.seed) > chance {
            return;
        }
        let preset = self.pl[i].preset.clone();
        let id = i as u64 + self.opp as u64 * 10;
        let Some(persona) = crate::recruit167::persona_of(&preset, None, id) else {
            log::info!("team174: bark '{situation}' skipped: no persona for {preset} (character.xtbl loading?)");
            return;
        };
        self.bark_t = 4.0;
        log::info!("team174: bark '{situation}' by {} ({preset}, persona {persona})", self.pl[i].name);
        crate::mvoice119::play_persona167(&crate::ped_audio::cue_prefix(&persona), &preset, id, situation, 1.0);
    }
}

// ---------------------------------------------------------------- AI (team side, no engine access)
#[derive(Clone, Copy, Debug, Default)]
struct Intent {
    target: Vec3,
    speed: f32,
    look: Option<Vec3>,
    shoot: Option<(Kind, Option<f32>)>,
    pass: Option<usize>,
    steal: bool,
    contest: bool,
}

impl Team {
    fn idle_intent(&self, i: usize) -> Intent {
        Intent { target: self.pl[i].feet, speed: 0.0, ..Default::default() }
    }
    fn think(&mut self, i: usize, ball: Vec3, ballv: Vec3, dt: f32) -> Intent {
        let mut it = self.idle_intent(i);
        let feet = self.pl[i].feet;
        let r = rimh();
        let loose = self.holder.is_none() && self.pass.is_none();
        if loose && m175() {
            return self.think_loose175(i, ball, ballv);
        }
        if loose {
            let shot_air = self.shot.is_some_and(|s| !s.hits.made && !s.blocked) && ball.y > FLOOR + 1.3;
            if let Some(s) = self.shot.filter(|_| shot_air) {
                if self.pl[i].team != s.team {
                    // box out the man who crashes, else hold the paint edge between him and the rim
                    let m = self.pl[i].mark;
                    let mf = self.pl[m].feet;
                    it.target = if drim(mf) < 4.6 { floor_at(mf + to_rim(mf) * 0.75) } else { floor_at(r + flat(mf - r).normalize_or(out_dir(H)) * 3.3) };
                    it.look = Some(mf);
                } else {
                    // one man crashes (the one nearest the rim, not the shooter), the other gets back up top, the shooter follows a step
                    let crasher = self.mates(s.by).into_iter().min_by(|&a, &b| drim(self.pl[a].feet).total_cmp(&drim(self.pl[b].feet)));
                    it.target = if i == s.by {
                        feet.lerp(floor_at(r), 0.12)
                    } else if Some(i) == crasher {
                        let o = flat(ball - r).normalize_or(out_dir(H));
                        let sd = if flat(feet - r).dot(sidev()) > 0.0 { 1.0 } else { -1.0 };
                        floor_at(r + o * 1.6 + sidev() * sd * 0.8)
                    } else {
                        spot(7.0, 0.0)
                    };
                    it.look = Some(ball);
                }
                it.speed = RUN_V;
            } else {
                let p = floor_at(ball + flat(ballv) * 0.25);
                let d = flat(p - feet).length();
                let mates = self.mates(i);
                let rank = mates.iter().filter(|&&j| flat(p - self.pl[j].feet).length() < d).count();
                if rank < 1 {
                    it.target = p;
                    it.speed = SPRINT_V;
                } else {
                    it.target = feet.lerp(p, 0.25);
                    it.speed = RUN_V * 0.6;
                }
                it.look = Some(ball);
            }
            return it;
        }
        if self.pl[i].team == self.poss {
            if self.holder == Some(i) { self.think_holder(i, dt) } else { self.think_off(i, ball, dt) }
        } else {
            self.think_def(i, ball, dt)
        }
    }

    /// move175: nobody on the ball. One man per side goes for it, the others box out / hold their spot (no more six-man scrum).
    fn think_loose175(&mut self, i: usize, ball: Vec3, ballv: Vec3) -> Intent {
        let mut it = self.idle_intent(i);
        let feet = self.pl[i].feet;
        let r = rimh();
        it.look = Some(ball);
        let air = self.shot.filter(|s| !s.hits.made && !s.blocked && ball.y > FLOOR + 1.3);
        // where the ball comes down to hand height
        let h = ball.y - (FLOOR + 2.3);
        let tf = if h > 0.0 { (ballv.y + (ballv.y * ballv.y + 2.0 * G * h).max(0.0).sqrt()) / G } else { 0.12 };
        let land = if air.is_some_and(|s| s.hits.rim + s.hits.board == 0) { r } else { ball + flat(ballv) * tf.min(1.2) };
        let land = clamp_court(floor_at(land));
        let off = match air { Some(s) => self.pl[i].team == s.team, None => self.pl[i].team == self.poss };
        let d = flat(land - feet).length();
        let first = !self.mates(i).iter().any(|&j| self.pl[j].act.is_none() && flat(land - self.pl[j].feet).length() < d);
        if let Some(s) = air {
            if i == s.by {
                return it; // hold the follow-through
            }
            if !off {
                // box out: between the man and the rim, back to him, eyes on the ball; the closest one goes to the ball once it is off the rim
                let mf = self.pl[self.pl[i].mark].feet;
                if s.hits.rim + s.hits.board > 0 && first && d < 3.2 {
                    it.target = land;
                    it.speed = SPRINT_V;
                } else if drim(mf) < 5.4 {
                    it.target = floor_at(mf + to_rim(mf) * 0.72);
                    it.speed = RUN_V;
                } else {
                    it.target = floor_at(mf + to_rim(mf) * (drim(mf) * 0.42));
                    it.speed = RUN_V * 0.8;
                }
            } else {
                let crash = self.mates(s.by).into_iter().min_by(|&a, &b| drim(self.pl[a].feet).total_cmp(&drim(self.pl[b].feet)));
                if Some(i) == crash && drim(feet) < 6.8 {
                    it.target = if s.hits.rim + s.hits.board > 0 { land } else {
                        let sd = if flat(feet - r).dot(sidev()) > 0.0 { 1.0 } else { -1.0 };
                        floor_at(r + out_dir(H) * 1.3 + sidev() * sd * 1.3)
                    };
                    it.speed = RUN_V;
                } else {
                    it.target = spot(6.9, 0.0); // safety: back up top
                    it.speed = 3.6;
                }
            }
        } else if first {
            it.target = floor_at(ball + flat(ballv) * 0.25);
            it.speed = SPRINT_V;
        } else if off {
            let (sd, a) = SLOTS[self.pl[i].slot];
            it.target = spot(sd, a);
            it.speed = 3.0;
        } else {
            let mf = self.pl[self.pl[i].mark].feet;
            it.target = floor_at(mf + to_rim(mf) * (drim(mf) * 0.3).min(1.8));
            it.speed = RUN_V * 0.8;
        }
        it
    }

    fn most_open_mate(&self, i: usize) -> Option<(usize, f32)> {
        self.mates(i).iter().map(|&j| (j, self.openness(j))).max_by(|a, b| a.1.total_cmp(&b.1))
    }

    fn think_holder(&mut self, i: usize, dt: f32) -> Intent {
        let mut it = self.idle_intent(i);
        let feet = self.pl[i].feet;
        let r = rimh();
        let dr = drim(feet);
        let defn = self.defender_of(i);
        let df = self.pl[defn].feet;
        let dd = flat(df - feet).length();
        let tr = to_rim(feet);
        let between = flat(df - feet).dot(tr) > 0.0 && dd < 2.2;
        it.look = Some(r);
        {
            let p = &mut self.pl[i];
            p.hold_t += dt;
            p.plan_t += dt;
        }
        if self.pl[i].catch_t.is_some() || self.pl[i].mv.is_some() {
            return it;
        }
        // shot clock running out: put it up
        if self.shot_clock < 2.2 && dr < 9.0 {
            let m = cpu_meter(&mut self.seed, Kind::Jump, 0.0);
            it.shoot = Some((Kind::Jump, Some(m)));
            return it;
        }
        if self.cleared && dr < 2.0 && self.pl[i].hold_t < 0.9 && self.pl[i].hold_t > 0.25 && self.pl[i].plan == Plan::Size {
            // put-back off the offensive rebound (GUESSED 60%), else kick it out
            self.pl[i].plan = Plan::Drive;
            if rnd(&mut self.seed) < 0.6 {
                let m = cpu_meter(&mut self.seed, Kind::Layup, 0.0);
                it.shoot = Some((Kind::Layup, Some(m)));
                return it;
            }
            if let Some((j, _)) = self.most_open_mate(i) {
                it.pass = Some(j);
                return it;
            }
        }
        if !self.cleared {
            let out = flat(feet - r).normalize_or(out_dir(H));
            it.target = floor_at(r + out * (r3() + 1.2));
            it.speed = RUN_V;
            it.look = Some(it.target);
            return it;
        }
        // a cutter / rolling screener open near the rim: hit him (give-and-go, pick-and-roll)
        for j in self.mates(i) {
            let q = &self.pl[j];
            if (q.cut > 0.2 || q.roll > 0.2 || q.gng > 0.2) && drim(q.feet) < 3.6 && self.openness(j) > 1.3 && self.pl[i].hold_t > 0.3 {
                it.pass = Some(j);
                return it;
            }
        }
        // homies give it back to the star most of the time (GUESSED 70%)
        if self.pl[i].team == 0 && i != self.user && self.pl[i].give_back && self.pl[i].hold_t > self.pl[i].give_t {
            self.pl[i].give_back = false;
            let roll = rnd(&mut self.seed);
            if roll < GIVE_BACK && self.openness(self.user) > 1.1 {
                it.pass = Some(self.user);
                return it;
            }
        }
        let star = i == 3 || (i == self.user && self.auto);
        let plan = self.pl[i].plan;
        let plan_t = self.pl[i].plan_t;
        match plan {
            Plan::Clear | Plan::Size => {
                it.target = feet;
                let wait = 0.35 + (self.pl[i].give_t * 0.7).min(0.9);
                if plan_t > wait {
                    self.pl[i].plan_t = 0.0;
                    self.pl[i].blocked_t = 0.0;
                    let x = rnd(&mut self.seed);
                    let open = dd > 1.7 || (!between && dd > 1.2);
                    let side = Vec3::new(-tr.z, 0.0, tr.x);
                    self.pl[i].drive_side = if flat(df - feet).dot(side) > 0.0 { -1.0 } else { 1.0 };
                    if let Some(f) = self.force.take() {
                        match f.as_str() {
                            "shoot" => { it.shoot = Some((Kind::Jump, Some(0.85))); return it; }
                            "pnr" => { self.call_screen(i); self.pl[i].plan = Plan::Pnr; return it; }
                            "pass" => { if let Some((j, _)) = self.most_open_mate(i) { it.pass = Some(j); self.pl[i].gng = 1.6; } return it; }
                            _ => { self.pl[i].plan = Plan::Drive; return it; }
                        }
                    }
                    if open && dr <= 7.4 && x < 0.42 {
                        let m = cpu_meter(&mut self.seed, Kind::Jump, if star { 1.0 } else { 0.0 });
                        it.shoot = Some((Kind::Jump, Some(m)));
                    } else if star && x < 0.62 {
                        self.pl[i].plan = Plan::Drive; // iso
                    } else if x < 0.76 {
                        self.call_screen(i);
                        self.pl[i].plan = Plan::Pnr;
                    } else if x < 0.93 {
                        if let Some((j, o)) = self.most_open_mate(i)
                            && o > 1.4
                        {
                            it.pass = Some(j);
                            self.pl[i].gng = if rnd(&mut self.seed) < 0.5 { 1.6 } else { 0.0 }; // give-and-go cut
                        } else {
                            self.pl[i].plan = Plan::Drive;
                        }
                    } else {
                        self.pl[i].plan = Plan::Drive;
                    }
                }
            }
            Plan::Pnr => {
                it.target = feet;
                let set = self.mates(i).iter().any(|&j| self.pl[j].screen.is_some_and(|(_, t)| t > 0.3));
                if set || plan_t > 2.6 {
                    if let Some(&j) = self.mates(i).iter().find(|&&j| self.pl[j].screen.is_some()) {
                        let side = Vec3::new(-tr.z, 0.0, tr.x);
                        self.pl[i].drive_side = if flat(self.pl[j].feet - feet).dot(side) > 0.0 { 1.0 } else { -1.0 };
                    }
                    self.pl[i].plan = Plan::Drive;
                    self.pl[i].plan_t = 0.0;
                }
            }
            Plan::Drive => {
                let side = Vec3::new(-tr.z, 0.0, tr.x);
                it.target = floor_at(r + flat(feet - r).normalize_or(out_dir(H)) * 0.8 + side * self.pl[i].drive_side * 0.55);
                it.speed = 5.6;
                it.look = Some(it.target);
                if m175() && plan_t < dt * 1.5 {
                    // move175: the first step: a tight man gets beaten 45% of the time (star 60%), a sagging one stays in front (GUESSED)
                    let k = if star { 0.6 } else { 0.45 } * smooth((2.4 - dd) / 0.9);
                    if rnd(&mut self.seed) < k {
                        self.pl[defn].sk_beat = 0.95; // move176: was 0.7 (7 layups against 56 jumpers)
                        log::info!("move175: {} beats {} off the dribble", self.pl[i].name, self.pl[defn].name);
                    }
                }
                if between && dd < 1.0 {
                    self.pl[i].blocked_t += dt;
                }
                // help came: kick it out
                let help = self.opps(i).iter().any(|&j| j != defn && flat(self.pl[j].feet - feet).length() < 1.3 && flat(self.pl[j].feet - feet).dot(tr) > 0.0);
                let kick = !m175() || rnd(&mut self.seed) < dt * 3.0; // move176: he does not give it up the moment help shows, some drives go to the rim
                if help && kick && dr > 2.2
                    && let Some((j, o)) = self.most_open_mate(i)
                    && o > 1.8
                {
                    it.pass = Some(j);
                    self.pl[i].plan = Plan::Size;
                } else if dr < 2.9 {
                    let sp = flat(self.pl[i].vel).length();
                    let dunk = sp > 4.0 && rnd(&mut self.seed) < 0.3;
                    let m = cpu_meter(&mut self.seed, Kind::Layup, 0.0);
                    it.shoot = Some((if dunk { Kind::Dunk } else { Kind::Layup }, Some(m)));
                    self.pl[i].plan = Plan::Size;
                } else if self.pl[i].blocked_t > if m175() { 0.95 } else { 0.7 } || plan_t > 3.2 {
                    self.pl[i].plan_t = 0.0;
                    self.pl[i].plan = Plan::Size;
                    if dr <= 7.4 {
                        let m = cpu_meter(&mut self.seed, Kind::Jump, 0.0);
                        it.shoot = Some((Kind::Jump, Some(m)));
                    }
                }
            }
        }
        it
    }

    /// the nearest teammate of the holder `h` sets a screen on h's defender
    fn call_screen(&mut self, h: usize) {
        let d = self.defender_of(h);
        let hf = self.pl[h].feet;
        let mut best = None;
        for j in self.mates(h) {
            if self.pl[j].act.is_some() {
                continue;
            }
            let dist = flat(self.pl[j].feet - hf).length();
            if best.is_none_or(|(bd, _)| dist < bd) {
                best = Some((dist, j));
            }
        }
        if let Some((_, j)) = best {
            self.pl[j].screen = Some((d, 0.0));
            self.pl[j].cut = 0.0;
            log::info!("team174: {} sets a screen on {} for {}", self.pl[j].name, self.pl[d].name, self.pl[h].name);
        }
    }

    fn think_off(&mut self, i: usize, ball: Vec3, dt: f32) -> Intent {
        let mut it = self.idle_intent(i);
        let feet = self.pl[i].feet;
        let r = rimh();
        it.look = Some(ball);
        let holder = self.holder;
        // screen
        if let Some((d, mut t)) = self.pl[i].screen {
            let Some(h) = holder else {
                self.pl[i].screen = None;
                return it;
            };
            let hf = self.pl[h].feet;
            let tr = to_rim(hf);
            let side = Vec3::new(-tr.z, 0.0, tr.x);
            let sgn = if flat(centre() - hf).dot(side) > 0.0 { 1.0 } else { -1.0 };
            let df = self.pl[d].feet;
            let sp = floor_at(df + side * sgn * 0.72 - tr * 0.1);
            if flat(sp - feet).length() < 0.4 || t > 0.0 {
                t += dt;
                it.target = feet;
                it.look = Some(df);
            } else {
                it.target = sp;
                it.speed = 5.0;
            }
            self.pl[i].screen = Some((d, t));
            if t > 1.7 || self.pl[i].plan_t > 4.0 {
                self.pl[i].screen = None;
                self.pl[i].roll = 1.5; // roll to the rim
                let s2 = if flat(feet - r).dot(sidev()) > 0.0 { 1.0 } else { -1.0 };
                self.pl[i].cut_to = floor_at(r + out_dir(H) * 1.4 + sidev() * s2 * 0.6);
            }
            self.pl[i].plan_t += dt;
            return it;
        }
        self.pl[i].plan_t = 0.0;
        // cuts: give-and-go, roll, backdoor
        if self.pl[i].gng > 0.0 && self.pl[i].cut <= 0.0 && self.pl[i].roll <= 0.0 {
            let s2 = if flat(feet - r).dot(sidev()) > 0.0 { 1.0 } else { -1.0 };
            self.pl[i].cut_to = floor_at(r + out_dir(H) * 1.3 + sidev() * s2 * 0.5);
            self.pl[i].cut = self.pl[i].gng;
            self.pl[i].gng = 0.0;
        }
        self.pl[i].cut_cd -= dt; // move175
        if (self.pl[i].cut > 0.0 || self.pl[i].roll > 0.0) && m175() {
            // move175: the cut ends at the rim; no pass there -> clear out to a free spot instead of standing in the paint
            let stay = if flat(self.pl[i].cut_to - feet).length() < 0.7 { 3.5 } else { 1.0 };
            self.pl[i].cut -= dt * stay;
            self.pl[i].roll -= dt * stay;
            it.target = self.pl[i].cut_to;
            it.speed = 5.8;
            if self.pl[i].cut <= 0.0 && self.pl[i].roll <= 0.0 {
                self.pl[i].cut_cd = 5.0;
                self.pl[i].slot_t = 0.0;
            }
            return it;
        }
        if self.pl[i].cut > 0.0 || self.pl[i].roll > 0.0 {
            self.pl[i].cut -= dt;
            self.pl[i].roll -= dt;
            it.target = self.pl[i].cut_to;
            it.speed = 5.8;
            return it;
        }
        // spacing slots (re-picked every 1.2 s): far from the ball and from the other off-ball man
        self.pl[i].slot_t -= dt;
        if self.pl[i].slot_t <= 0.0 {
            self.pl[i].slot_t = 1.2;
            let hf = holder.map_or(ball, |h| self.pl[h].feet);
            let other = self.mates(i).into_iter().find(|&j| Some(j) != holder).map(|j| spot(SLOTS[self.pl[j].slot].0, SLOTS[self.pl[j].slot].1));
            let mut best = (f32::MIN, self.pl[i].slot);
            for (k, s) in SLOTS.iter().enumerate() {
                let p = spot(s.0, s.1);
                let a = flat(p - hf).length().min(5.5);
                let b = other.map_or(5.0, |o| flat(p - o).length().min(5.0));
                let stay = if k == self.pl[i].slot { 0.6 } else { 0.0 };
                let score = a.min(b) + 0.3 * (a + b) + stay;
                if score > best.0 {
                    best = (score, k);
                }
            }
            self.pl[i].slot = best.1;
        }
        let (d, a) = SLOTS[self.pl[i].slot];
        it.target = spot(d, a);
        it.speed = 3.8;
        if m175() {
            // move175: keep the floor spread: never closer than ~3.4 m to a teammate, hurry out of the paint
            for j in self.mates(i) {
                let q = &self.pl[j];
                let o = flat(it.target - q.feet);
                if o.length() < 3.4 && Some(j) == holder {
                    it.target = clamp_court(floor_at(q.feet + o.normalize_or(sidev()) * 3.4));
                }
            }
            if drim(feet) < 4.0 {
                it.speed = 4.9;
            }
            if self.pl[i].cut_cd > 0.0 || holder.is_none_or(|h| drim(self.pl[h].feet) < 4.2) || self.mates(i).iter().any(|&j| self.pl[j].cut > 0.0 || self.pl[j].roll > 0.0 || self.pl[j].screen.is_some()) {
                return it; // one cutter at a time, nobody cuts into a drive
            }
        }
        // backdoor cut when my man ball-watches
        let defn = self.defender_of(i);
        let df = self.pl[defn].feet;
        let watching = fwd_of(self.pl[defn].facing).dot(flat(ball - df).normalize_or_zero()) > 0.7;
        let lane = self.pl.iter().filter(|q| drim(q.feet) < 2.4).count();
        if watching && lane < 2 && flat(df - feet).length() > 1.9 && rnd(&mut self.seed) < 0.22 * dt {
            let s2 = if flat(feet - r).dot(sidev()) > 0.0 { 1.0 } else { -1.0 };
            self.pl[i].cut_to = floor_at(r + out_dir(H) * 1.2 + sidev() * s2 * 0.7);
            self.pl[i].cut = 1.4;
            log::info!("team174: {} cuts backdoor", self.pl[i].name);
        }
        it
    }

    fn think_def(&mut self, i: usize, ball: Vec3, dt: f32) -> Intent {
        let mut it = self.idle_intent(i);
        let m = self.pl[i].mark;
        let mf = self.pl[m].feet;
        let feet = self.pl[i].feet;
        let r = rimh();
        it.look = Some(ball);
        if self.holder == Some(m) {
            let dr = drim(mf);
            let gap = if dr > r3() + 1.6 { 1.7 } else if dr > 4.0 { 1.1 } else { 0.85 };
            let target = floor_at(mf + to_rim(mf) * gap);
            let p = &mut self.pl[i];
            if p.stumble <= 0.0 {
                p.lag += (target - p.lag) * (1.0 - (-7.0 * dt).exp());
            }
            it.target = p.lag;
            it.speed = if p.stumble > 0.0 { 0.6 } else { 5.0 };
            if m175() && p.stumble <= 0.0 && p.sk_beat > 0.0 {
                it.speed = 3.9; // move175: beaten by the first step, he recovers from the side
            }
            it.look = Some(mf);
            let busy = self.pl[m].cross.is_some() || self.pl[m].mv.is_some() || self.pl[m].catch_t.is_some() || self.pl[m].act.is_some();
            if self.pl[i].steal_cd <= 0.0 && flat(mf - feet).length() < 1.25 && !busy && self.pl[i].stumble <= 0.0 {
                it.steal = true;
            }
            return it;
        }
        // help on a drive: the nearest free defender steps in front of a holder who beat his man
        if let Some(h) = self.holder {
            let hf = self.pl[h].feet;
            let hd = self.defender_of(h);
            let beat = drim(self.pl[hd].feet) > drim(hf) + 0.3;
            if drim(hf) < 3.6 && beat {
                let me_d = flat(feet - hf).length();
                let closer = self.opps(h).iter().any(|&j| j != hd && j != i && flat(self.pl[j].feet - hf).length() < me_d);
                if !closer {
                    it.target = floor_at(hf + to_rim(hf) * 0.9);
                    it.speed = 5.2;
                    it.look = Some(hf);
                    return it;
                }
            }
        }
        // off the ball: sag towards the rim and the ball (help position)
        let t = mf + (r - mf) * 0.3 + flat(ball - mf) * 0.14;
        it.target = floor_at(t);
        if m175() {
            // move175: one pass away = up on the man, two passes away = a step into the lane (was 44% off everybody: all six in the paint)
            let away = smooth((flat(ball - mf).length() - 4.0) / 5.0);
            let sag = 0.17 + 0.14 * away;
            it.target = floor_at(mf + (r - mf) * sag + flat(ball - mf).normalize_or_zero() * 0.45);
        }
        it.speed = 4.8;
        it
    }
}

// ---------------------------------------------------------------- hooks called from hoop171 (all marked // team174 there)
/// No game this frame: close the menu off the court, forget a finished 3v3.
pub(super) fn idle(near: bool) {
    SIDE.with(|s| {
        let mut sd = s.borrow_mut();
        if !near && sd.menu.is_some() {
            sd.menu = None;
        }
        if sd.team.is_some() {
            sd.team = None;
            log::info!("team174: 3v3 finished");
        }
        if sd.menu.is_none() {
            sd.view = None;
            sd.hud = None;
        }
        MENU.store(sd.menu.is_some(), Ordering::Relaxed);
        ACTIVE.store(false, Ordering::Relaxed);
    });
}
/// Event screenshot label (QA, STILWATER_TEAM174_EVSHOT=1).
pub(super) fn take_shot() -> Option<String> {
    let tag = std::env::var("STILWATER_QA_TAG").unwrap_or_else(|_| "s174/team174/ev".into());
    SIDE.with(|s| s.borrow_mut().shot.take()).map(|l| format!("{tag}_{l}"))
}
/// look174's read-only view (None = no game / menu).
pub(crate) fn hoop174_view() -> Option<HoopView174> {
    SIDE.with(|s| s.borrow().view.clone())
}
pub(super) fn team_active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

fn key_down(keys: &std::collections::HashSet<KeyCode>, ks: &[KeyCode]) -> bool {
    ks.iter().any(|k| keys.contains(k))
}

impl crate::app::Running {
    /// On the court with no game: E opens the mode menu, W/S pick, E / SPACE / ENTER / pad A start, BACKSPACE / pad B close.
    /// Some(game) = a mode was picked (1v1 = today's hoop172 game, 3v3 = team174).
    pub(super) fn hoop174_menu(&mut self, st: &mut State, keys: &std::collections::HashSet<KeyCode>) -> Option<Game> {
        for p in GANGS[0].presets {
            self.hoop174.request(p, &self.cs_packs);
        }
        self.hoop174.poll(&mut self.renderer);
        let pad = self.pad.pad.last();
        let (pick, opened) = SIDE.with(|s| {
            let mut sd = s.borrow_mut();
            if sd.menu.is_none() {
                if hit(st, keys, KeyCode::KeyE) {
                    let last = sd.last;
                    sd.menu = Some(Menu { sel: last });
                    MENU.store(true, Ordering::Relaxed);
                    log::info!("team174: mode menu open");
                    return (None, true);
                }
                return (None, false);
            }
            let up = hit(st, keys, KeyCode::KeyW) || hit(st, keys, KeyCode::ArrowUp);
            let down = hit(st, keys, KeyCode::KeyS) || hit(st, keys, KeyCode::ArrowDown);
            let ok = hit(st, keys, KeyCode::KeyE) || hit(st, keys, KeyCode::Space) || hit(st, keys, KeyCode::Enter) || pad.pressed & crate::input_device::A != 0;
            let back = hit(st, keys, KeyCode::Backspace) || hit(st, keys, KeyCode::KeyQ);
            let m = sd.menu.as_mut().unwrap();
            if up {
                m.sel = (m.sel + MENU_ITEMS.len() - 1) % MENU_ITEMS.len();
            }
            if down {
                m.sel = (m.sel + 1) % MENU_ITEMS.len();
            }
            let sel = m.sel;
            sd.view = Some(HoopView174 { mode: 0, menu: Some(MenuView174 { title: "PROJECTS COURT".into(), items: MENU_ITEMS.iter().map(|s| s.to_string()).collect(), sel }), target: TARGET, ..Default::default() });
            if back {
                sd.menu = None;
                MENU.store(false, Ordering::Relaxed);
                return (None, false);
            }
            if ok {
                sd.menu = None;
                sd.last = sel;
                MENU.store(false, Ordering::Relaxed);
                return (Some(sel), false);
            }
            (None, true)
        });
        let _ = opened;
        let sel = pick?;
        Some(self.hoop174_start_mode(sel))
    }

    /// Start the picked mode (menu row `sel`: 0..2 = 3v3 vs gang 1..3, 3 = 1v1).
    fn hoop174_start_mode(&mut self, sel: usize) -> Game {
        let mut g = self.hoop171_start();
        if sel >= 3 {
            log::info!("team174: 1v1 picked");
            return g;
        }
        let opp = sel + 1;
        g.v1 = None;
        g.has_ball = false;
        g.clock = GAME_CLOCK;
        let mut tm = Team::new(opp, "PLAYA".into()); // GUESSED: fans call the SR1 hero 'Playa'
        tm.auto = std::env::var("STILWATER_TEAM174_AUTO").is_ok_and(|v| v.trim() == "1");
        for p in tm.pl.iter().skip(1) {
            self.hoop174.request(&p.preset, &self.cs_packs);
        }
        for b in 0..5 {
            self.hoop174.want[b] = tm.pl[b + 1].preset.clone();
            self.hoop174.show[b] = false;
        }
        tm.check = None;
        Self::hoop174_place(&mut tm, 0);
        let p0 = tm.pl[0].feet + Vec3::Y * 0.05;
        self.player.place(p0, tm.pl[0].facing);
        g.ball.p = tm.pl[0].feet + Vec3::Y * 0.9;
        log::info!("team174: 3v3 SAINTS vs {} started (presets {:?})", GANGS[opp].name, tm.pl.iter().map(|p| p.preset.clone()).collect::<Vec<_>>());
        let view = Self::hoop174_build_view(&tm, &g);
        SIDE.with(|s| {
            let mut sd = s.borrow_mut();
            sd.view = Some(view); // look174: the intro card needs the matchup before the first 3v3 frame
            sd.team = Some(tm);
        });
        ACTIVE.store(true, Ordering::Relaxed);
        g
    }

    /// move175: `i` goes up for the ball that will be at `bp`.
    fn rebound175(tm: &mut Team, i: usize, bp: Vec3) {
        let p = &mut tm.pl[i];
        p.reb = Some(0.0);
        if qa_burst() && tm.burst.0 == 0 {
            tm.burst = (72, 6, "reb");
        }
        let p = &mut tm.pl[i];
        p.reb_cd = 1.6;
        p.vel = (flat(bp - p.feet) / 0.42).clamp_length_max(3.4);
        if flat(bp - p.feet).length() > 0.25 {
            p.facing = face(p.feet, bp);
        }
        log::info!("move175: {} goes up for the rebound ({:.2} m away)", p.name, flat(bp - p.feet).length());
    }
    /// move175: check-ball spots of all six (same places hoop174_place uses).
    fn check_spots175(tm: &Team, team: u8) -> [Vec3; 6] {
        let base = if team == 0 { 0 } else { 3 };
        let mut out = [Vec3::ZERO; 6];
        for (k, p) in [spot(7.4, 0.0), spot(6.3, 52.0), spot(6.3, -52.0)].into_iter().enumerate() {
            out[base + k] = p;
        }
        for d in 3 - base..6 - base {
            let m = tm.pl[d].mark;
            out[d] = floor_at(out[m] + to_rim(out[m]) * if m == base { 1.5 } else { 1.7 });
        }
        out
    }
    /// move175: bodies stay solid while everybody walks back.
    fn bodies175(tm: &mut Team) {
        for i in 0..6 {
            for j in i + 1..6 {
                let d = flat(tm.pl[j].feet - tm.pl[i].feet);
                let len = d.length();
                if len < BODY_R * 2.0 && len > 1e-4 {
                    let push = d / len * (BODY_R * 2.0 - len) * 0.5;
                    tm.pl[i].feet = clamp_court(tm.pl[i].feet - push);
                    tm.pl[j].feet = clamp_court(tm.pl[j].feet + push);
                }
            }
        }
    }

    /// Check-ball positions: `team` has the ball at the top.
    fn hoop174_place(tm: &mut Team, team: u8) {
        let base = if team == 0 { 0 } else { 3 };
        let dbase = 3 - base;
        let offs = [spot(7.4, 0.0), spot(6.3, 52.0), spot(6.3, -52.0)];
        for k in 0..3 {
            let i = base + k;
            if !m175() || flat(tm.pl[i].feet - offs[k]).length() > 0.9 {
                tm.pl[i].feet = offs[k];
            }
            tm.pl[i].slot = [0, 1, 2][k];
        }
        for k in 0..3 {
            let d = dbase + k;
            let m = tm.pl[d].mark;
            let mf = tm.pl[m].feet;
            let want = floor_at(mf + to_rim(mf) * if m == base { 1.5 } else { 1.7 });
            if !m175() || flat(tm.pl[d].feet - want).length() > 0.9 {
                tm.pl[d].feet = want;
            }
        }
        for p in tm.pl.iter_mut() {
            p.vel = Vec3::ZERO;
            p.act = None;
            p.mv = None;
            p.cross = None;
            p.catch_t = None;
            p.pass_t = None;
            p.sk = Default::default(); // shot175
            p.screen = None;
            p.cut = 0.0;
            p.roll = 0.0;
            p.gng = 0.0;
            p.react = None;
            p.stumble = 0.0;
            p.celebrate = 0.0;
            p.plan = Plan::Size;
            p.plan_t = 0.0;
            p.hold_t = 0.0;
            p.lag = p.feet;
            p.slot_t = 0.0;
            p.reb = None;
        }
        for i in 0..6 {
            let look = if tm.pl[i].team == team { rimh() } else { tm.pl[tm.pl[i].mark].feet };
            tm.pl[i].facing = face(tm.pl[i].feet, look);
        }
        let h = base;
        tm.holder = Some(h);
        tm.pl[h].sk = hoop174_shot::Skill::check(); // shot175
        tm.pl[h].phase = 0.5;
        tm.pl[h].give_back = true;
        tm.poss = team;
        tm.cleared = true;
        tm.shot_clock = SHOT_CLOCK;
        tm.shot = None;
        tm.pass = None;
        tm.last_pass = None;
        tm.last_touch = team;
        tm.live_t = 0.0;
        tm.user = 0;
    }

    /// The running 3v3 (from hoop171_play): false = it ended.
    pub(super) fn hoop174_play(&mut self, st: &mut State, g: &mut Game, keys: &std::collections::HashSet<KeyCode>, lmb: bool, dt: f32) -> bool {
        let Some(mut tm) = SIDE.with(|s| s.borrow_mut().team.take()) else { return false };
        let mut keep = self.hoop174_step(st, g, &mut tm, keys, lmb, dt);
        for _ in 1..tm.fast {
            // QA t3fast: more game per second for the statistics
            keep = keep && self.hoop174_step(st, g, &mut tm, keys, lmb, dt);
        }
        let view = Self::hoop174_build_view(&tm, g);
        let hud = self.hoop174_hud_view(st, &tm, g);
        if tm.burst.0 > 0 {
            if tm.burst.0 % tm.burst.1 == 0 && tm.evshot.is_none() {
                tm.evshot = Some(format!("{}{:06}", tm.burst.2, tm.frame));
            }
            tm.burst.0 -= 1;
        }
        let shot = tm.evshot.take();
        SIDE.with(|s| {
            let mut sd = s.borrow_mut();
            sd.view = Some(view);
            sd.hud = Some(hud);
            if shot.is_some() {
                sd.shot = shot;
            }
            if keep {
                sd.team = Some(tm);
            }
        });
        keep
    }

    fn hoop174_step(&mut self, st: &mut State, g: &mut Game, tm: &mut Team, keys: &std::collections::HashSet<KeyCode>, lmb: bool, dt: f32) -> bool {
        tm.frame += 1;
        self.hoop174.poll(&mut self.renderer);
        for b in 0..5 {
            let p = tm.pl[b + 1].preset.clone();
            self.hoop174.request(&p, &self.cs_packs);
        }
        let pad = self.pad.pad.last();
        let pad_edge = |bit: u32, prev: u32| pad.held & bit != 0 && prev & bit == 0;
        let prev_pad = tm.prev_pad;
        tm.prev_pad = pad.held;
        // ---- inputs (screen-relative to the broadcast camera)
        let cf = flat(self.camera.forward()).normalize_or(-Vec3::Z);
        let cr = flat(self.camera.right()).normalize_or(Vec3::X);
        let mut ix = 0.0;
        let mut iy = 0.0;
        if keys.contains(&KeyCode::KeyD) { ix += 1.0; }
        if keys.contains(&KeyCode::KeyA) { ix -= 1.0; }
        if keys.contains(&KeyCode::KeyW) { iy += 1.0; }
        if keys.contains(&KeyCode::KeyS) { iy -= 1.0; }
        if pad.connected && (pad.lx * pad.lx + pad.ly * pad.ly) > 0.04 {
            ix = pad.lx;
            iy = pad.ly;
        }
        let input = (cr * ix + cf * iy).clamp_length_max(1.0);
        let sprint = key_down(keys, &[KeyCode::ShiftLeft, KeyCode::ShiftRight]);
        let shoot_held = keys.contains(&KeyCode::Space) || lmb;
        let shoot_down = shoot_held && !(st.prev.contains(&KeyCode::Space) || st.prev_lmb);
        let qa_force = tm.force.clone().filter(|f| f.starts_with('u'));
        if qa_force.is_some() {
            tm.force = None;
        }
        let qf = |w: &str| qa_force.as_deref() == Some(w);
        let pass_down = hit(st, keys, KeyCode::KeyR) || pad_edge(crate::input_device::A, prev_pad) || (self.rmb && !tm.prev_rmb) || qf("upass");
        tm.prev_rmb = self.rmb;
        let screen_down = hit(st, keys, KeyCode::KeyX) || pad_edge(crate::input_device::LB, prev_pad) || qf("uscreen");
        let e_hit = hit(st, keys, KeyCode::KeyE);
        let q_hit = hit(st, keys, KeyCode::KeyQ);
        let f_hit = hit(st, keys, KeyCode::KeyF);
        let c_hit = hit(st, keys, KeyCode::KeyC);
        // ---- intro (bodies loading, look174's matchup card): everyone at the check spots
        let all_ready = (1..6).all(|i| self.hoop174.ready(&tm.pl[i].preset));
        if tm.intro > -50.0 && (tm.intro > 0.0 || (!all_ready && tm.intro > -6.0)) {
            tm.intro -= dt;
            if tm.intro <= 0.0 && (all_ready || tm.intro <= -6.0) {
                tm.intro = -100.0;
                tm.check = Some((0.0, 0));
                log::info!("team174: tip-off (bodies ready {all_ready})");
            }
            self.hoop174_sync_player(tm);
            self.hoop174_camera(g, tm, dt);
            return true;
        }
        // ---- game over
        if let Some(t) = tm.over.as_mut() {
            *t += dt;
            g.over = Some(*t);
            let t = *t;
            for p in tm.pl.iter_mut() {
                p.vel *= 0.9;
            }
            if m175() {
                self.hoop174_acts(st, g, tm, false, dt);
            }
            if t > 9.0 || (t > 1.5 && e_hit) {
                return false;
            }
            self.hoop174_anim_tick(tm, g, dt);
            self.hoop174_sync_player(tm);
            self.hoop174_camera(g, tm, dt);
            return true;
        }
        let live = tm.check.is_none() && tm.live_t > 0.9;
        if live || tm.check.is_none() {
            tm.clock = (tm.clock - dt).max(0.0);
            g.clock = tm.clock;
        }
        tm.started += dt;
        if tm.fast > 1 {
            tm.clock = GAME_CLOCK; // QA statistics: no end
        }
        if tm.fast == 1 && (tm.score[0] >= TARGET || tm.score[1] >= TARGET) || tm.clock <= 0.0 {
            let w: u8 = if tm.score[0] >= tm.score[1] { 0 } else { 1 };
            tm.over = Some(0.0);
            tm.ev(9, w, 0, tm.score[w as usize]);
            let head = if tm.score[0] == tm.score[1] { "TIE GAME".to_string() } else { format!("{} WIN {}-{}", GANGS[if w == 0 { 0 } else { tm.opp }].tag, tm.score[w as usize], tm.score[1 - w as usize]) };
            st.note = Some((head.clone(), 5.0));
            for i in 0..6 {
                if tm.pl[i].team == w {
                    tm.pl[i].celebrate = 3.0;
                }
            }
            tm.bark_t = 0.0;
            if w == 1 { tm.bark(3, "observe - PC (insult rank 3)", 1.0) } else { tm.bark(1, "combat - congratulate player", 1.0) }
            log::info!("team174: GAME OVER {head} (SAINTS {} - {} {})", tm.score[0], tm.score[1], GANGS[tm.opp].tag);
            for p in &tm.pl {
                log::info!("team174: box {:<14} PTS {:>2} REB {:>2} AST {:>2} STL {:>2} BLK {:>2} FG {}/{} 3PT {}", p.name, p.stats[0], p.stats[1], p.stats[2], p.stats[3], p.stats[4], p.fg[0], p.fg[1], p.fg[2]);
            }
            return true;
        }
        // ---- check ball after a make / turnover
        if let Some((t, team)) = tm.check {
            let t = t - dt;
            tm.check = Some((t, team));
            if qa_burst() && tm.burst.0 == 0 {
                tm.burst = (300, 25, "chk");
            }
            if m175() {
                // move175: a short celebration, then everybody jogs to his check-ball spot (was: six statues, then a teleport)
                let sp = Self::check_spots175(tm, team);
                let mut far = 0.0f32;
                for i in 0..6 {
                    let p = &mut tm.pl[i];
                    if let Some(rt) = p.reb.as_mut() {
                        *rt += dt;
                        if *rt > REB_END {
                            p.reb = None;
                        }
                    }
                    p.catch_t = None;
                    p.pass_t = None;
                    p.celebrate -= dt;
                    if p.act.is_some() {
                        far = far.max(1.0);
                        continue;
                    }
                    let d = flat(sp[i] - p.feet);
                    far = far.max(d.length());
                    let go = if t > 1.9 - 0.7 && p.celebrate > 0.0 { 0.0 } else if t > 1.5 { 1.4 } else { 4.0 };
                    let want = if d.length() < 0.08 { Vec3::ZERO } else { d.normalize_or_zero() * go * (d.length() / 0.9).min(1.0) };
                    p.vel += (want - p.vel).clamp_length_max(9.0 * dt);
                    p.feet = clamp_court(p.feet + p.vel * dt);
                    let look = if flat(p.vel).length() > 1.6 { p.feet + p.vel } else if p.team == team { rimh() } else { sp[(i + 3) % 6] };
                    let df = (face(p.feet, look) - p.facing + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
                    p.facing += df.clamp(-7.0 * dt, 7.0 * dt);
                }
                Self::bodies175(tm);
                for p in tm.pl.iter_mut() {
                    if p.act.is_some_and(|a| a.kind != Kind::Contest && !a.released) {
                        p.act = None; // the whistle went before the release
                    }
                }
                self.hoop174_acts(st, g, tm, false, dt); // a layup / dunk that just scored finishes (was frozen in the air until the check)
                if t <= 0.0 && far > 0.55 && t > -3.0 {
                    self.hoop174_ball(st, g, tm, dt, false);
                    self.hoop174_anim_tick(tm, g, dt);
                    self.hoop174_sync_player(tm);
                    self.hoop174_camera(g, tm, dt);
                    return true;
                }
            }
            // the scorer's team gathers round him, the others jog back up top (no AI)
            for i in 0..if m175() { 0 } else { 6 } {
                if tm.pl[i].act.is_some() {
                    continue;
                }
                let celeb = tm.pl.iter().position(|p| p.celebrate > 0.0);
                let target = match celeb {
                    Some(c) if tm.pl[i].team == tm.pl[c].team && c != i => tm.pl[c].feet + flat(tm.pl[i].feet - tm.pl[c].feet).normalize_or(Vec3::X) * 1.0,
                    Some(c) if c == i && tm.pl[i].team == 1 => {
                        // rivals: celebrate in your face (step towards the nearest Saint)
                        let n = tm.nearest_of([0, 1, 2], tm.pl[i].feet);
                        let nf = tm.pl[n].feet;
                        tm.pl[i].facing = face(tm.pl[i].feet, nf);
                        nf + flat(tm.pl[i].feet - nf).normalize_or(Vec3::X) * 1.1
                    }
                    _ => tm.pl[i].feet.lerp(spot(6.5, -40.0 + 40.0 * (i % 3) as f32), (dt * 0.8).min(1.0)),
                };
                let want = flat(target - tm.pl[i].feet).clamp_length_max(2.2);
                let v0 = tm.pl[i].vel;
                tm.pl[i].vel = v0 + (want - v0).clamp_length_max(ACC * dt);
                tm.pl[i].feet = clamp_court(tm.pl[i].feet + tm.pl[i].vel * dt);
                if flat(tm.pl[i].vel).length() > 0.5 && tm.pl[i].celebrate <= 0.0 {
                    tm.pl[i].facing = face(tm.pl[i].feet, tm.pl[i].feet + tm.pl[i].vel);
                }
            }
            if t <= 0.0 {
                Self::hoop174_place(tm, team);
                tm.check = None;
                let tag = GANGS[if team == 0 { 0 } else { tm.opp }].tag;
                st.note = Some((format!("{tag} BALL - CHECK"), 1.2));
                tm.ev(8, team, tm.holder.unwrap_or(0), 0);
                g.ball.p = dribble_pos(tm.pl[tm.holder.unwrap_or(0)].feet, tm.pl[tm.holder.unwrap_or(0)].facing, 1.0, 0.5, 0.0);
                log::info!("team174: check ball -> {tag} (SAINTS {} - {} {})", tm.score[0], tm.score[1], GANGS[tm.opp].tag);
            }
            self.hoop174_ball(st, g, tm, dt, false);
            self.hoop174_anim_tick(tm, g, dt);
            self.hoop174_sync_player(tm);
            self.hoop174_camera(g, tm, dt);
            return true;
        }
        tm.live_t += dt;
        if tm.live_t < 0.9 {
            // check: hold the spots a beat
            for p in tm.pl.iter_mut() {
                p.vel = Vec3::ZERO;
            }
            self.hoop174_ball(st, g, tm, dt, false);
            self.hoop174_anim_tick(tm, g, dt);
            self.hoop174_sync_player(tm);
            self.hoop174_camera(g, tm, dt);
            return true;
        }
        // ---- shot clock
        if tm.holder.is_some() || tm.pass.is_some() {
            tm.shot_clock -= dt;
            if tm.shot_clock <= 0.0 {
                let team = tm.poss;
                st.note = Some(("SHOT CLOCK VIOLATION".into(), 1.6));
                tm.ev(7, team, tm.holder.unwrap_or(0), 0);
                tm.check = Some((1.2, 1 - team));
                tm.holder = None;
                tm.pass = None;
                log::info!("team174: shot clock violation ({})", if team == 0 { "SAINTS" } else { GANGS[tm.opp].tag });
                return true;
            }
        }
        // ---- timers
        tm.bark_t -= dt;
        for p in tm.pl.iter_mut() {
            p.steal_cd -= dt;
            p.swipe -= dt;
            p.stumble -= dt;
            p.celebrate -= dt;
            if let Some(c) = p.catch_t.as_mut() {
                *c += dt;
                if *c > if hoop174_shot::on() { hoop174_shot::CATCH_DUR } else { 0.28 } { // shot175
                    p.catch_t = None;
                }
            }
            if let Some((t, _)) = p.pass_t.as_mut() {
                *t += dt;
                if *t > 0.4 {
                    p.pass_t = None;
                }
            }
            if let Some(t) = p.react.as_mut() {
                *t -= dt;
            }
        }
        // ---- control: back to the star when we get the ball
        if tm.poss == 0 && tm.user != 0 && tm.holder.is_some_and(|h| h < 3) {
            tm.user = 0;
        }
        let ball = g.ball.p;
        let ballv = g.ball.v;
        // ---- intents
        let mut its = [Intent::default(); 6];
        for i in 0..6 {
            its[i] = if tm.ai(i) { tm.think(i, ball, ballv, dt) } else { tm.idle_intent(i) };
        }
        let u = tm.user;
        if !tm.auto {
            let me = &tm.pl[u];
            let holding = tm.holder == Some(u);
            let slide = hoop174_loco::slide175_on() && tm.poss != 0 && tm.holder.is_some(); // move175: defence without SHIFT = slides
            let sp = if sprint { SPRINT_V } else if slide { hoop174_loco::SLIDE_V } else { RUN_V } * if holding { 0.93 } else { 1.0 } * input.length().min(1.0);
            let mut it = Intent { target: me.feet + input * 2.0, speed: sp, look: None, ..Default::default() };
            let offence = tm.poss == 0;
            if holding {
                if input.length() < 0.1 {
                    it.look = Some(rimh());
                }
                if qf("ushoot") {
                    it.shoot = Some((Kind::Jump, Some(0.85)));
                } else if shoot_down {
                    let d = drim(me.feet);
                    let speed = flat(me.vel).length();
                    let kind = if d < 3.6 && speed > 4.2 && sprint { Kind::Dunk } else if d < 3.4 && speed > 1.2 { Kind::Layup } else { Kind::Jump };
                    it.shoot = Some((kind, None));
                } else if pass_down {
                    it.pass = tm.pass_target(u, input);
                }
            } else if offence {
                if pass_down
                    && let Some(h) = tm.holder
                    && h != u
                {
                    // call for the ball: the homie gives it up now
                    its[h].pass = Some(u);
                    its[h].shoot = None;
                    log::info!("team174: you call for the ball");
                }
                if screen_down && let Some(h) = tm.holder {
                    if h == u { tm.call_screen(u) } else { tm.call_screen(h) }
                }
                it.look = Some(ball);
            } else {
                // defence
                it.look = Some(tm.holder.map_or(ball, |h| tm.pl[h].feet));
                if shoot_down {
                    it.contest = true;
                }
                if e_hit || qf("usteal") {
                    it.steal = true;
                }
                if pass_down {
                    // switch to the defender nearest the ball
                    let n = (0..3).filter(|&j| j != u).min_by(|&a, &b| flat(tm.pl[a].feet - ball).length().total_cmp(&flat(tm.pl[b].feet - ball).length()));
                    if let Some(n) = n {
                        tm.user = n;
                        log::info!("team174: control switch -> {}", tm.pl[n].name);
                    }
                }
            }
            if holding && screen_down {
                tm.call_screen(u);
            }
            if tm.user == u {
                its[u] = it;
            } else {
                its[u] = tm.think(u, ball, ballv, dt);
            }
            // moves (user, with the ball)
            if holding && tm.pl[u].act.is_none() && tm.pl[u].mv.is_none() && tm.pl[u].cross.is_none() && its[u].shoot.is_none() && its[u].pass.is_none() {
                let f0 = face(tm.pl[u].feet, rimh());
                let mut started = None;
                if q_hit {
                    tm.pl[u].cross = Some(0.0);
                    let (sd, sp) = (tm.pl[u].side, flat(tm.pl[u].vel).length());
                    tm.pl[u].sk.start_legs(sd, sp); // shot176
                    tm.pl[u].phase = 0.0;
                    started = Some(0.28);
                } else if c_hit {
                    tm.pl[u].mv = Some(hoop172::Mv { kind: 1, t: 0.0, f0, dir: -fwd_of(f0), done_k: 0.0 });
                    started = Some(0.3);
                } else if f_hit {
                    let v = flat(tm.pl[u].vel);
                    let dir = if v.length() > 0.6 { v.normalize() } else { fwd_of(tm.pl[u].facing) };
                    tm.pl[u].mv = Some(hoop172::Mv { kind: 2, t: 0.0, f0: tm.pl[u].facing, dir, done_k: 0.0 });
                    started = Some(0.4);
                }
                if let Some(p) = started {
                    let d = tm.defender_of(u);
                    if flat(tm.pl[d].feet - tm.pl[u].feet).length() < 1.9 && rnd(&mut tm.seed) < p {
                        tm.pl[d].stumble = 0.85;
                        st.note = Some(("ANKLES!".into(), 1.2));
                        log::info!("team174: ankle breaker on {}", tm.pl[d].name);
                    }
                }
            }
        }
        // AI crossover when pressured (life in the handle)
        if let Some(h) = tm.holder
            && tm.ai(h)
            && tm.pl[h].cross.is_none()
            && tm.pl[h].act.is_none()
            && tm.pl[h].mv.is_none()
        {
            let d = tm.defender_of(h);
            if flat(tm.pl[d].feet - tm.pl[h].feet).length() < 1.6 && rnd(&mut tm.seed) < 0.5 * dt {
                tm.pl[h].cross = Some(0.0);
                let (sd, sp) = (tm.pl[h].side, flat(tm.pl[h].vel).length());
                tm.pl[h].sk.start_legs(sd, sp); // shot176
                tm.pl[h].phase = 0.0;
            }
        }
        tm.pass_to = if tm.holder == Some(tm.user) { tm.pass_target(tm.user, input) } else { None };
        // shot175: shot fakes (user E with the ball, AI against a tight man) + a passer turns to his man and slows down
        if hoop174_shot::on() {
            if !tm.auto && (e_hit || qf("ufake")) && tm.holder == Some(tm.user) {
                tm.fake175(tm.user);
            }
            if let Some(h) = tm.holder
                && tm.ai(h)
                && tm.pl[h].sk.tt
                && !tm.pl[h].sk.faking()
            {
                let d = tm.defender_of(h);
                let near = flat(tm.pl[d].feet - tm.pl[h].feet).length() < 1.8 && drim(tm.pl[h].feet) < 7.6;
                if near && rnd(&mut tm.seed) < 0.35 * dt {
                    tm.fake175(h);
                }
            }
            for i in 0..6 {
                let sk = tm.pl[i].sk;
                if let Some((_, t)) = sk.pass
                    && t < 0.25
                {
                    let to = tm.pl[sk.to].feet;
                    its[i].look = Some(to);
                    its[i].speed = its[i].speed.min(1.2);
                }
                if sk.winding() || sk.fake_t.is_some_and(|t| t < 0.45) {
                    its[i].shoot = None;
                    its[i].pass = None;
                }
                if sk.faking() {
                    its[i].speed = 0.0;
                    its[i].look = Some(rimh());
                }
            }
        }
        // ---- apply intents: movement
        for i in 0..6 {
            let it = its[i];
            if tm.pl[i].act.is_some() || tm.pl[i].mv.is_some() {
                continue;
            }
            if let Some(rt) = tm.pl[i].reb {
                // move175: the jump carries the body, the landing kills the speed
                let p = &mut tm.pl[i];
                if rt > REB_T0 + REB_AIR {
                    p.vel *= (-9.0 * dt).exp();
                }
                p.feet = clamp_court(p.feet + p.vel * dt);
                p.reb = (rt + dt < REB_END).then_some(rt + dt);
                if p.reb.is_none() && tm.holder == Some(i) {
                    p.sk.recv(Some(g.ball.p - p.feet)); // hoop176: from the chest into triple threat
                }
                continue;
            }
            let p = &mut tm.pl[i];
            let d = flat(it.target - p.feet);
            let len = d.length();
            let cap = if p.stumble > 0.0 { 0.7 } else { 99.0 };
            let want = if len < 0.05 || it.speed <= 0.0 { Vec3::ZERO } else { d / len * it.speed.min(len * 4.0).min(cap) };
            let acc = if p.stumble > 0.0 { 4.0 } else { ACC };
            p.vel += (want - p.vel).clamp_length_max(acc * dt);
            p.feet = clamp_court(p.feet + p.vel * dt);
            let look = it.look.filter(|_| (flat(p.vel).length() < 2.6 || p.team != tm.poss || tm.holder == Some(i))).unwrap_or(p.feet + p.vel);
            let want_f = if flat(look - p.feet).length() > 0.05 { if m175() { hoop174_loco::face175(p.feet, look, flat(p.vel)) } else { face(p.feet, look) } } else { p.facing };
            let mut df = (want_f - p.facing).rem_euclid(std::f32::consts::TAU);
            if df > std::f32::consts::PI {
                df -= std::f32::consts::TAU;
            }
            let rate = if p.sk.winding() { 15.0 } else { 10.0 }; // shot175
            p.facing += df.clamp(-rate * dt, rate * dt);
        }
        // ---- actions
        for i in 0..6 {
            let it = its[i];
            if tm.pl[i].act.is_some() || tm.pl[i].reb.is_some() {
                continue;
            }
            if let Some((kind, meter)) = it.shoot
                && tm.holder == Some(i)
                && tm.pl[i].mv.is_none()
            {
                self.hoop174_begin(tm, g, i, kind, meter);
            } else if let Some(to) = it.pass
                && tm.holder == Some(i)
                && tm.pl[i].mv.is_none()
            {
                self.hoop174_pass(st, g, tm, i, to);
            } else if it.contest && tm.pl[i].team != tm.poss && !(m175() && tm.shot.is_some_and(|s| s.hits.rim + s.hits.board > 0)) {
                Self::hoop174_contest(tm, i);
            }
            if it.steal {
                self.hoop174_steal(st, g, tm, i);
            }
        }
        // contest reactions (AI defenders jump at a shot)
        for i in 0..6 {
            if let Some(t) = tm.pl[i].react
                && t <= 0.0
            {
                tm.pl[i].react = None;
                if tm.pl[i].act.is_none() && tm.ai(i) {
                    Self::hoop174_contest(tm, i);
                }
            }
        }
        // ---- move175: rebound jumps (one per side when the ball comes off the rim, you with SPACE)
        for p in tm.pl.iter_mut() {
            p.reb_cd -= dt;
            p.sk_beat -= dt;
        }
        if m175() && tm.holder.is_none() && tm.pass.is_none() && let Some(s0) = tm.shot && s0.t > 0.35 && !s0.hits.made && !s0.blocked {
            let lt = 0.36; // the hands are at the top this long after the start
            let bp = floor_at(g.ball.p + g.ball.v * lt);
            let sure = reb_at176(&g.ball); // hoop176
            let bp = sure.unwrap_or(bp);
            if sure.is_some() {
                for team in 0..2usize {
                    let c = (team * 3..team * 3 + 3)
                        .filter(|&i| tm.ai(i) && tm.pl[i].act.is_none() && tm.pl[i].mv.is_none() && tm.pl[i].reb.is_none() && tm.pl[i].reb_cd <= 0.0 && tm.pl[i].stumble <= 0.0)
                        .map(|i| (flat(bp - tm.pl[i].feet).length(), i))
                        .min_by(|a, b| a.0.total_cmp(&b.0));
                    if let Some((d, i)) = c
                        && d < 1.5
                    {
                        Self::rebound175(tm, i, bp);
                    }
                }
            }
            if !tm.auto && s0.hits.rim + s0.hits.board > 0 && shoot_down && tm.pl[u].reb.is_none() && tm.pl[u].act.is_none() {
                Self::rebound175(tm, u, bp);
            }
        }
        // ---- screens: a defender guarding the holder runs into a set screen -> switch or hung up
        if let Some(h) = tm.holder {
            for s in tm.mates(h) {
                let Some((d, t)) = tm.pl[s].screen else { continue };
                if t <= 0.0 || t > 50.0 {
                    continue;
                }
                let dh = tm.defender_of(h);
                if flat(tm.pl[dh].feet - tm.pl[s].feet).length() < 0.8 && flat(tm.pl[h].feet - tm.pl[s].feet).length() < 2.0 {
                    let sd = tm.defender_of(s);
                    if rnd(&mut tm.seed) < 0.55 && sd != dh {
                        let (a, b) = (tm.pl[dh].mark, tm.pl[sd].mark);
                        tm.pl[dh].mark = b;
                        tm.pl[sd].mark = a;
                        log::info!("team174: SWITCH on the screen ({} <-> {})", tm.pl[dh].name, tm.pl[sd].name);
                        if tm.pl[dh].team == 1 {
                            st.note = Some(("SWITCH".into(), 0.8));
                        }
                    } else {
                        tm.pl[dh].stumble = 0.7;
                        log::info!("team174: {} hung up on the screen", tm.pl[dh].name);
                    }
                    tm.pl[s].screen = Some((d, 60.0));
                    let _ = d;
                }
            }
        }
        // ---- moves in progress (spin / step-back carry the body)
        for i in 0..6 {
            if let Some(mut m) = tm.pl[i].mv.take() {
                m.t += dt;
                let dur = hoop172::mv_dur(m.kind);
                let k = smooth(m.t / dur);
                let step = m.dir * (k - m.done_k) * if m.kind == 1 { 1.25 } else { 1.35 };
                m.done_k = k;
                tm.pl[i].feet = clamp_court(tm.pl[i].feet + step);
                tm.pl[i].facing = if m.kind == 1 { m.f0 } else { m.f0 - tm.pl[i].side * std::f32::consts::TAU * k };
                if m.t < dur && tm.holder == Some(i) {
                    tm.pl[i].mv = Some(m);
                } else {
                    if m.kind == 2 {
                        tm.pl[i].side = -tm.pl[i].side;
                        tm.pl[i].facing = m.f0;
                    }
                }
            }
        }
        // ---- shots in progress
        self.hoop174_acts(st, g, tm, shoot_held, dt);
        // ---- ball
        self.hoop174_ball(st, g, tm, dt, true);
        // ---- bodies: solid, bumps on drives
        for i in 0..6 {
            for j in i + 1..6 {
                let d = flat(tm.pl[j].feet - tm.pl[i].feet);
                let len = d.length();
                if len < BODY_R * 2.0 && len > 1e-4 {
                    let n = d / len;
                    let push = BODY_R * 2.0 - len;
                    let (wi, wj) = match (tm.pl[i].act.is_some(), tm.pl[j].act.is_some()) {
                        (true, false) => (0.15, 0.85),
                        (false, true) => (0.85, 0.15),
                        _ => (0.5, 0.5),
                    };
                    tm.pl[i].feet = clamp_court(tm.pl[i].feet - n * push * wi);
                    tm.pl[j].feet = clamp_court(tm.pl[j].feet + n * push * wj);
                    let hi = tm.holder == Some(i) || tm.holder == Some(j);
                    let fast = flat(tm.pl[i].vel - tm.pl[j].vel).length() > 3.2;
                    if hi && fast && tm.pl[i].team != tm.pl[j].team {
                        tm.pl[i].vel *= 0.55;
                        tm.pl[j].vel *= 0.55;
                        play(Snd::Bounce, tm.pl[i].feet, 0.0);
                    }
                }
            }
        }
        // ---- clear the ball past the arc after a change of possession
        if let Some(h) = tm.holder
            && !tm.cleared
            && drim(tm.pl[h].feet) > r3() + 0.3
        {
            tm.cleared = true;
            if h == tm.user || tm.pl[h].team == 0 {
                st.note = Some(("CLEARED".into(), 0.8));
            }
        }
        tm.log_t += dt;
        if tm.log_t > 2.0 {
            tm.log_t = 0.0;
            log::info!("team174: t {:.1} SAINTS {} - {} {} poss {} holder {:?} user {} cleared {} sc {:.1} pass {} shot {}", tm.started, tm.score[0], tm.score[1], GANGS[tm.opp].tag, tm.poss, tm.holder.map(|h| tm.pl[h].name.clone()), tm.user, tm.cleared, tm.shot_clock, tm.pass.is_some(), tm.shot.is_some());
        }
        self.hoop174_anim_tick(tm, g, dt);
        self.hoop174_sync_player(tm);
        self.hoop174_camera(g, tm, dt);
        true
    }
}

/// Where the ball is during a shot before the release (same path as hoop171_ball_in_move, free fn for the tests).
fn ball_at(a: &Act, feet: Vec3) -> Vec3 {
    if let Some(p) = hoop174_shot::ball_at(a, feet) {
        return p; // shot175: the mocap hands
    }
    let f = fwd_of(a.facing);
    let r = right_of(a.facing);
    let base = Vec3::new(feet.x, feet.y + body_lift(a), feet.z);
    match a.kind {
        Kind::Jump => {
            let t_apex = a.j0 + a.air * 0.5;
            let set = base + r * 0.06 + f * 0.30 + Vec3::Y * 1.35;
            let top = base + r * 0.08 + f * 0.20 + Vec3::Y * 2.05;
            let k1 = smooth(a.t / 0.22);
            let k2 = smooth((a.t - 0.15) / (t_apex - 0.15).max(0.1));
            let low = base + r * 0.28 + f * 0.35 + Vec3::Y * 0.9;
            low.lerp(set, k1).lerp(top, k2)
        }
        Kind::Layup => {
            let up = smooth((a.t - a.j0 * 0.5) / (a.j0 + a.air * 0.4));
            let low = base + r * 0.25 + f * 0.35 + Vec3::Y * 1.0;
            let top = base + r * 0.15 + f * 0.30 + Vec3::Y * 2.25;
            low.lerp(top, up)
        }
        Kind::Dunk => {
            let up = smooth((a.t - a.j0 * 0.5) / (a.j0 + a.air * 0.45));
            let low = base + r * 0.25 + f * 0.35 + Vec3::Y * 1.0;
            let top = base + r * 0.10 + f * 0.35 + Vec3::Y * 2.45;
            low.lerp(top, up)
        }
        Kind::Contest => base + f * 0.3 + Vec3::Y * 2.2,
    }
}

fn seg_dist(a: Vec3, b: Vec3, p: Vec3) -> (f32, f32) {
    let ab = flat(b - a);
    let l2 = ab.length_squared().max(1e-6);
    let u = (flat(p - a).dot(ab) / l2).clamp(0.0, 1.0);
    (flat(a + ab * u - p).length(), u)
}

impl Team {
    fn assist_for(&self, i: usize) -> Option<usize> {
        self.last_pass.and_then(|(from, to, t)| (to == i && self.started - t < 3.5 && self.pl[from].team == self.pl[i].team).then_some(from))
    }
    fn pass_target(&self, u: usize, input: Vec3) -> Option<usize> {
        let f = self.pl[u].feet;
        let mates = self.mates(u);
        if input.length() > 0.3 {
            let dir = input.normalize();
            let best = mates.iter().copied().map(|j| (j, flat(self.pl[j].feet - f).normalize_or_zero().dot(dir))).max_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((j, d)) = best
                && d > 0.2
            {
                return Some(j);
            }
        }
        mates.iter().copied().map(|j| (j, self.openness(j))).max_by(|a, b| a.1.total_cmp(&b.1)).map(|x| x.0)
    }
    /// shot175: body `i` pump fakes; the men near him may leave their feet (GUESSED 40%)
    fn fake175(&mut self, i: usize) {
        if self.pl[i].act.is_some() || self.pl[i].mv.is_some() || self.pl[i].cross.is_some() || !self.pl[i].sk.start_fake() {
            return;
        }
        let f = self.pl[i].feet;
        for j in self.opps(i) {
            if self.pl[j].act.is_none() && self.pl[j].react.is_none() && flat(self.pl[j].feet - f).length() < 1.9 && rnd(&mut self.seed) < 0.4 {
                self.pl[j].react = Some(0.16);
                log::info!("shot175: {} bites on the fake", self.pl[j].name);
            }
        }
        log::info!("shot175: {} shot fake", self.pl[i].name);
    }
    fn start_act(&mut self, i: usize, kind: Kind, meter: Option<f32>) {
        let c = CLIPS.get();
        let (j0, air, lift) = match kind {
            Kind::Jump => (c.and_then(|c| c.jm_jump.as_ref()).map_or(0.3, |a| a.duration().clamp(0.15, 0.6)), 0.62, 0.42),
            Kind::Layup => (0.3, 0.72, 0.55),
            Kind::Dunk => (0.32, 0.95, 0.85),
            Kind::Contest => (0.14, 0.62, 0.5),
        };
        let feet = self.pl[i].feet;
        let hop = if kind == Kind::Layup && drim(feet) > 2.2 { 0.26 } else { 0.0 };
        let j0 = if kind == Kind::Jump { hoop174_shot::jump_j0(j0) } else { j0 } + hop; // shot175
        let facing = if kind == Kind::Contest { self.pl[i].facing } else { face(feet, rimh()) };
        let p = &mut self.pl[i];
        let turn = hoop174_shot::turn(p.facing, facing); // shot175
        p.facing = facing;
        p.cross = None;
        p.catch_t = None;
        p.mv = None;
        if matches!(kind, Kind::Jump | Kind::Contest) {
            p.vel = Vec3::ZERO;
        }
        p.act = Some(Act { kind, t: 0.0, hoop: H, from: feet, qa_meter: meter, released: kind == Kind::Contest, rel_t: 0.0, facing, j0, air, lift, hop, b0: None, turn });
        if kind != Kind::Contest {
            for j in self.opps(i) {
                let front = flat(self.pl[j].feet - feet).dot(to_rim(feet)) > -0.2;
                if self.pl[j].act.is_none() && self.pl[j].react.is_none() && front && flat(self.pl[j].feet - feet).length() < 2.0 {
                    let r = 0.1 + rnd(&mut self.seed) * 0.12;
                    self.pl[j].react = Some(r);
                }
            }
        }
        log::info!("team174: {} {kind:?} from {:.1} m (meter {meter:?})", self.pl[i].name, drim(feet));
    }
    /// `i` gets the ball (loose ball / rebound / steal). Returns the call-out.
    fn gain(&mut self, i: usize, steal: bool) -> String {
        let team = self.pl[i].team;
        let shot = self.shot.take().filter(|s| !s.hits.made);
        let mut call = String::new();
        if steal {
            self.pl[i].stats[3] += 1;
            self.ev(5, team, i, 0);
            call = if team == 0 { "STEAL!".into() } else { "PICKED OFF".into() };
            if team == 1 {
                self.bark(i, "observe - PC (insult)", 0.7);
            }
        } else if let Some(s) = shot {
            self.pl[i].stats[1] += 1;
            call = if team != s.team { "REBOUND".into() } else { "OFFENSIVE REBOUND".into() };
        }
        if team != self.poss {
            self.poss = team;
            self.cleared = false;
            self.shot_clock = SHOT_CLOCK;
            self.last_pass = None;
            if call.is_empty() {
                call = "LOOSE BALL".into();
            }
            call = format!("{call} - CLEAR IT");
        } else if self.rim_reset {
            self.shot_clock = SHOT_CLOCK;
        }
        self.rim_reset = false;
        self.holder = Some(i);
        self.pass = None;
        let p = &mut self.pl[i];
        p.catch_t = Some(0.0);
        if p.reb.is_some() {
            p.sk = Default::default(); // hoop176: the rebound jump has its own hands; the chest catch ran on top (ball 0.5 m above the hands)
        } else {
            p.sk.recv(None); // shot175
        }
        p.phase = 0.6;
        p.give_back = true;
        p.give_t = 0.5 + (self.frame % 7) as f32 * 0.1;
        p.hold_t = 0.0;
        p.plan = Plan::Size;
        p.plan_t = 0.0;
        self.last_touch = team;
        log::info!("team174: {} gets the ball ({call}) steal {steal}", self.pl[i].name);
        call
    }
}

impl crate::app::Running {
    fn hoop174_begin(&mut self, tm: &mut Team, g: &mut Game, i: usize, kind: Kind, meter: Option<f32>) {
        tm.start_act(i, kind, meter);
        if kind == Kind::Dunk {
            g.cut = Some((0.0, H));
        }
    }

    fn hoop174_contest(tm: &mut Team, i: usize) {
        if let Some(h) = tm.pl.iter().position(|p| p.act.is_some_and(|a| a.kind != Kind::Contest && !a.released)).or(tm.holder) {
            tm.pl[i].facing = face(tm.pl[i].feet, tm.pl[h].feet);
        }
        tm.start_act(i, Kind::Contest, None);
    }

    fn hoop174_steal(&mut self, st: &mut State, g: &mut Game, tm: &mut Team, i: usize) {
        let Some(h) = tm.holder else { return };
        if tm.pl[i].team == tm.pl[h].team || tm.pl[i].steal_cd > 0.0 || tm.pl[h].act.is_some() {
            return;
        }
        let user = i == tm.user && !tm.auto;
        tm.pl[i].steal_cd = if user { 0.9 } else { 2.4 + rnd(&mut tm.seed) * 2.6 };
        tm.pl[i].swipe = if hoop174_loco::legs175_on() { hoop174_loco::SWIPE_T } else { 0.35 }; // move176
        let me = tm.pl[i].feet;
        let hf = tm.pl[h].feet;
        let d = flat(g.ball.p - me).length();
        let near = flat(g.ball.p - hf).dot(flat(me - hf)) > 0.0;
        let low = g.ball.p.y < hf.y + 0.55;
        let protect = tm.pl[h].cross.is_some() || tm.pl[h].mv.is_some();
        let p = if d > 1.35 || protect { 0.0 } else if tm.force.as_deref() == Some("steal") { 1.0 } else if user { if near { 0.5 } else { 0.22 } } else if near { if low { 0.17 } else { 0.11 } } else { 0.04 };
        if rnd(&mut tm.seed) < p {
            if tm.force.as_deref() == Some("steal") {
                tm.force = None;
            }
            let call = tm.gain(i, true);
            tm.pl[h].stumble = 0.4;
            st.note = Some((call, 1.4));
            play(Snd::Bounce, floor_at(g.ball.p), 0.6);
        } else if user {
            st.note = Some((if d > 1.35 { "TOO FAR".into() } else { "REACH...".into() }, 0.7));
        }
    }

    fn hoop174_pass(&mut self, st: &mut State, g: &mut Game, tm: &mut Team, from: usize, to: usize) {
        let _ = st;
        if from == to || tm.pl[from].team != tm.pl[to].team {
            return;
        }
        let a = tm.pl[from].feet;
        let b = tm.pl[to].feet;
        // shot175: wind up first, the ball leaves from the hands when hoop174_ball says so (sk.launch)
        let s175 = hoop174_shot::on();
        if s175 && !tm.pl[from].sk.launch {
            if !tm.pl[from].sk.winding() {
                let d = flat(b - a).length();
                let lane = tm.opps(from).iter().map(|&j| seg_dist(a, b, tm.pl[j].feet)).filter(|(_, u)| *u > 0.15 && *u < 0.85).map(|x| x.0).fold(f32::MAX, f32::min);
                let kind = if lane < 1.2 && d > 2.5 && d < 7.0 {
                    hoop174_shot::PASS_BOUNCE
                } else if d > 6.5 || lane < 1.0 {
                    hoop174_shot::PASS_OVER
                } else {
                    hoop174_shot::PASS_CHEST
                };
                let kind = hoop174_shot::qa_kind(kind); // shot176 QA
                tm.pl[from].sk.start_pass(kind, to);
                tm.pl[from].cross = None;
            }
            return;
        }
        let p0 = if s175 { g.ball.p } else { a + Vec3::Y * 1.15 + fwd_of(face(a, b)) * 0.3 };
        let p1 = b + flat(tm.pl[to].vel) * 0.35 + Vec3::Y * 1.1;
        let d = flat(p1 - p0).length();
        let mut lane = f32::MAX;
        for j in tm.opps(from) {
            let (dl, u) = seg_dist(p0, p1, tm.pl[j].feet);
            if u > 0.15 && u < 0.85 {
                lane = lane.min(dl);
            }
        }
        let kind175 = tm.pl[from].sk.pass.map_or(0, |p| p.0); // shot175
        let bounce = if s175 { kind175 == hoop174_shot::PASS_BOUNCE } else { lane < 1.2 && d > 2.5 && d < 7.0 };
        let dur = d / PASS_V + 0.08 + if bounce { 0.12 } else { 0.0 };
        let mut picked = None;
        for j in tm.opps(from) {
            let q = &tm.pl[j];
            if q.act.is_some() || q.stumble > 0.0 {
                continue;
            }
            let (dl, u) = seg_dist(p0, p1, q.feet);
            if u > 0.12 && u < 0.92 && dl < 0.62 {
                let lazy = if d > 7.0 { 0.55 } else { 0.32 };
                let p = (0.62 - dl) / 0.62 * lazy * if bounce { 0.55 } else { 1.0 };
                if rnd(&mut tm.seed) < p {
                    picked = Some((j, u * dur));
                    break;
                }
            }
        }
        tm.pass = Some(Pass { from, to, t: 0.0, dur, p0, p1, bounce, picked });
        tm.holder = None;
        tm.pl[from].pass_t = Some((0.0, p1));
        tm.pl[from].cross = None;
        if s175 {
            tm.pl[from].sk.thrown();
        } else {
            tm.pl[from].facing = face(a, b);
        }
        tm.pl[from].vel *= 0.4;
        let gt = 0.5 + rnd(&mut tm.seed) * 0.8;
        let q = &mut tm.pl[to];
        q.give_back = true;
        q.give_t = gt;
        q.hold_t = 0.0;
        q.plan = Plan::Size;
        q.plan_t = 0.0;
        q.cut = 0.0;
        q.roll = 0.0;
        tm.last_touch = tm.pl[from].team;
        if std::env::var("STILWATER_TEAM174_EVSHOT").is_ok_and(|v| v.trim() == "1") {
            tm.evshot = Some(format!("ev{}_pass_{from}", tm.frame));
        }
        log::info!("team174: {} passes to {} ({} {:.1} m, {:.2} s){}", tm.pl[from].name, tm.pl[to].name, if bounce { "bounce" } else if s175 && kind175 == hoop174_shot::PASS_OVER { "overhead" } else { "chest" }, d, dur, picked.map_or(String::new(), |(j, _)| format!(" - {} reads it", tm.pl[j].name)));
    }

    fn hoop174_acts(&mut self, st: &mut State, g: &mut Game, tm: &mut Team, shoot_held: bool, dt: f32) {
        for i in 0..6 {
            let Some(mut a) = tm.pl[i].act.take() else { continue };
            a.t += dt;
            hoop174_shot::note_start(&mut a, g.ball.p, tm.pl[i].feet); // shot175
            let r = rimh();
            if matches!(a.kind, Kind::Layup | Kind::Dunk) {
                let o = flat(a.from - r).normalize_or(out_dir(H));
                let end = floor_at(r + o * if a.kind == Kind::Dunk { 0.7 } else { 1.0 });
                let k = hoop174_shot::carry(&a); // shot175
                tm.pl[i].feet = a.from.lerp(end, k);
            }
            let user_held = i == tm.user && !tm.auto;
            match a.kind {
                Kind::Jump | Kind::Layup => {
                    let t_apex = a.j0 + a.air * 0.5;
                    let m = (0.85 * a.t / t_apex).min(1.0);
                    if !a.released {
                        let rel = match a.qa_meter {
                            Some(q) => m >= q,
                            None => !shoot_held || m >= 1.0 || !user_held,
                        };
                        if rel {
                            self.hoop174_release(st, g, tm, i, &mut a, m);
                        }
                    }
                }
                Kind::Dunk => {
                    if !a.released && a.t >= a.j0 + a.air * 0.62 {
                        a.released = true;
                        a.rel_t = a.t;
                        tm.holder = None;
                        let feet = tm.pl[i].feet;
                        g.ball.p = r + Vec3::Y * 0.05 - flat(r - feet).normalize_or_zero() * 0.03;
                        g.ball.v = Vec3::new(0.0, -5.5, 0.0);
                        g.ball.w = Vec3::ZERO;
                        tm.pl[i].fg[1] += 1;
                        let team = tm.pl[i].team;
                        tm.shot = Some(Shot { by: i, team, pts: 2, kind: Kind::Dunk, hits: Hits::default(), t: 0.0, valid: tm.cleared, block: None, blocked: false, assist: tm.assist_for(i) });
                        tm.last_touch = team;
                        log::info!("team174: {} DUNK", tm.pl[i].name);
                    }
                }
                Kind::Contest => {}
            }
            if a.kind != Kind::Contest && !a.released && tm.holder == Some(i) {
                g.ball.p = ball_at(&a, tm.pl[i].feet);
                g.ball.v = Vec3::ZERO;
            }
            if a.t < a.j0 + a.air + 0.45 {
                tm.pl[i].act = Some(a);
            }
        }
    }

    fn hoop174_release(&mut self, st: &mut State, g: &mut Game, tm: &mut Team, i: usize, a: &mut Act, m: f32) {
        a.released = true;
        a.rel_t = a.t;
        tm.holder = None;
        let feet = tm.pl[i].feet;
        let team = tm.pl[i].team;
        let p0 = ball_at(a, feet);
        let e0 = meter_err(m);
        let mut e = e0;
        let dir = to_rim(a.from);
        let mut best: Option<(f32, usize, f32, bool, bool)> = None;
        for j in tm.opps(i) {
            let q = &tm.pl[j];
            let jumping = q.act.is_some_and(|x| x.kind == Kind::Contest) || q.react.is_some();
            let d = flat(q.feet - a.from).length();
            let front = flat(q.feet - a.from).dot(dir) > 0.0;
            let c = if front { ((2.3 - d) / 1.3).clamp(0.0, 1.0) * if jumping { 1.0 } else { 0.55 } } else { 0.0 };
            if best.is_none_or(|b| c > b.2) {
                best = Some((d, j, c, front, jumping));
            }
        }
        let mut block = None;
        let mut contested = false;
        if let Some((d, j, c, front, jumping)) = best {
            // move175: a perfect release over a hand still goes in sometimes (it was +-0.08 every time = 0% for jumpers with a hand up:
            // 0 baskets in the 12-21 autoplay). Make chance of a green: jumper 1 - 0.6c, at the rim 1 - 0.4c (GUESSED).
            let clean = m175() && e0 == 0.0 && rnd(&mut tm.seed) < 1.0 - c * if a.kind == Kind::Jump { 0.6 } else { 0.4 };
            let extra = if clean { 0.0 } else { c * 0.08 };
            if extra > 0.01 {
                let sg = if rnd(&mut tm.seed) < 0.5 { -1.0 } else { 1.0 };
                e = if e == 0.0 { sg * extra } else { e + e.signum() * extra };
            }
            contested = c > 0.35;
            // block odds tuned down after 17854 (7 blocks vs 1 make in 80 s of autoplay): GUESSED
            let pb = if e0 == 0.0 { 0.06 } else { 0.22 };
            let x = rnd(&mut tm.seed);
            if jumping && front && tm.pl[j].stumble <= 0.0 && ((d < 1.25 && x < pb) || (a.kind == Kind::Layup && d < 0.9 && x < 0.12)) {
                block = Some((0.11, j));
            }
        }
        if tm.force.as_deref() == Some("miss") {
            // move176 QA: every shot comes off the rim (rebounds)
            e = 0.07;
            block = None;
        }
        let vel = aim(p0, a.kind, e, tm.pl[i].fg[1] as f32 + i as f32 * 0.37 + 0.5);
        g.ball.p = p0;
        g.ball.v = vel;
        g.ball.w = Vec3::new(-dir.z, 0.0, dir.x) * -12.0;
        let pts = if a.kind == Kind::Jump && flat(a.from - rimh()).length() >= r3() { 3 } else { 2 };
        tm.pl[i].fg[1] += 1;
        tm.shot = Some(Shot { by: i, team, pts, kind: a.kind, hits: Hits::default(), t: 0.0, valid: tm.cleared, block, blocked: false, assist: tm.assist_for(i) });
        tm.last_touch = team;
        if i == tm.user && !tm.auto {
            g.flash = Some((grade_colour(m), m, 1.2));
            let call = if e0 == 0.0 { "PERFECT RELEASE" } else if e0 < -0.08 { "VERY EARLY" } else if e0 < 0.0 { "SLIGHTLY EARLY" } else if e0 > 0.06 { "VERY LATE" } else { "SLIGHTLY LATE" };
            st.note = Some((if contested { format!("{call} - CONTESTED") } else { call.to_string() }, 0.9));
        }
        log::info!("team174: {} {:?} released meter {m:.2} e {e:.3} from {:.1} m -> {pts} pt try, contested {contested}, block {block:?}, p0 {:.2?} ({:.2} m from the rim) v {:.2?}", tm.pl[i].name, a.kind, drim(a.from), p0.to_array(), drim(p0), vel.to_array());
    }

    /// The ball this frame: pass flight, dribble, or loose (physics, make / miss, out of bounds, pick-ups when `live`).
    fn hoop174_ball(&mut self, st: &mut State, g: &mut Game, tm: &mut Team, dt: f32, live: bool) {
        if let Some(mut ps) = tm.pass.take() {
            ps.t += dt;
            let rf = tm.pl[ps.to].feet;
            let want = if hoop174_shot::on() {
                tm.pl[ps.to].sk.reach(ps.dur - ps.t); // shot175: hands up, the ball flies into them
                hoop174_shot::Skill::catch_point(rf, tm.pl[ps.to].facing)
            } else {
                rf + Vec3::Y * 1.1 + fwd_of(tm.pl[ps.to].facing) * 0.3
            };
            ps.p1 = ps.p1.lerp(want, (dt * 6.0).min(1.0));
            let u = (ps.t / ps.dur).clamp(0.0, 1.0);
            let u0 = ((ps.t - dt) / ps.dur).clamp(0.0, 1.0);
            let pos = if ps.bounce {
                let bp = floor_at(ps.p0.lerp(ps.p1, 0.62)) + Vec3::Y * BALL_R;
                if u < 0.62 {
                    let k = u / 0.62;
                    ps.p0.lerp(bp, k * k * 0.3 + k * 0.7)
                } else {
                    let k = (u - 0.62) / 0.38;
                    bp.lerp(ps.p1, k) + Vec3::Y * (k * (1.0 - k) * 0.7)
                }
            } else {
                ps.p0.lerp(ps.p1, u) + Vec3::Y * (4.0 * u * (1.0 - u) * 0.1 * flat(ps.p1 - ps.p0).length() / 5.0)
            };
            if ps.bounce && u0 < 0.62 && u >= 0.62 {
                play(Snd::Bounce, pos, 0.5);
            }
            g.ball.v = (pos - g.ball.p) / dt.max(1e-3);
            g.ball.p = pos;
            let dirv = flat(ps.p1 - ps.p0).normalize_or(Vec3::X);
            g.ball.w = Vec3::new(-dirv.z, 0.0, dirv.x) * -10.0;
            let wl = g.ball.w.length();
            g.ball.rot = (Quat::from_axis_angle(g.ball.w / wl, wl * dt) * g.ball.rot).normalize();
            let to = ps.to;
            if hoop174_shot::on() {
                // shot175: turn to the ball instead of snapping; on the run only as far as the torso goes
                let q = &mut tm.pl[to];
                let mut want_f = face(q.feet, pos);
                if flat(q.vel).length() > 2.4 {
                    let vf = face(Vec3::ZERO, q.vel);
                    want_f = vf + hoop174_shot::turn(want_f, vf).clamp(-1.0, 1.0);
                }
                q.facing += hoop174_shot::turn(want_f, q.facing).clamp(-20.0 * dt, 20.0 * dt);
            } else {
                tm.pl[to].facing = face(tm.pl[to].feet, pos);
            }
            if let Some((j, tj)) = ps.picked
                && ps.t >= tj
            {
                let call = tm.gain(j, true);
                st.note = Some((call, 1.4));
                return;
            }
            if ps.t >= ps.dur {
                tm.holder = Some(to);
                tm.pl[to].catch_t = Some(0.0);
                tm.pl[to].sk.recv(Some(pos - rf)); // shot175
                if hoop174_shot::on() {
                    tm.pl[to].side = 1.0;
                }
                tm.pl[to].phase = 0.6;
                tm.last_pass = Some((ps.from, to, tm.started));
                return;
            }
            tm.pass = Some(ps);
            return;
        }
        if let Some(h) = tm.holder {
            if tm.pl[h].act.is_some_and(|a| !a.released) {
                return;
            }
            if let Some(rt) = tm.pl[h].reb {
                // move175: two hands on the rebound, down to the chest with the landing, then the dribble
                let p = &mut tm.pl[h];
                let want = reb_hands(p.feet, p.facing, rt);
                g.ball.p = g.ball.p.lerp(want, 1.0 - (-22.0 * dt).exp());
                g.ball.v = Vec3::ZERO;
                p.phase = 0.6;
                p.catch_t = Some(0.0);
                return;
            }
            if tm.pl[h].sk.due() {
                // shot175: end of the wind-up = the ball leaves the hands
                let to = tm.pl[h].sk.to;
                tm.pl[h].sk.launch = true;
                self.hoop174_pass(st, g, tm, h, to);
                return;
            }
            let p = &mut tm.pl[h];
            let speed = flat(p.vel).length();
            let period = 0.62 - 0.22 * (speed / 6.0).clamp(0.0, 1.0);
            let before = p.phase;
            p.phase += dt / period;
            if p.sk.holding() {
                p.phase = 0.0; // shot175: held in two hands, the first dribble starts from the hand
            }
            if before < 0.45 && p.phase >= 0.45 && p.catch_t.is_none() {
                play(Snd::Bounce, floor_at(g.ball.p), 0.5);
            }
            let mut side = p.side;
            if let Some(c) = p.cross.as_mut() {
                *c += dt;
                let k = smooth(*c / 0.42);
                side = p.side * (1.0 - 2.0 * k);
                if *c >= 0.42 {
                    p.side = -p.side;
                    p.cross = None;
                    p.phase = 0.45;
                }
            }
            if p.sk.legging() {
                p.phase = 0.0; // shot176
            }
            p.phase = p.phase.rem_euclid(1.0);
            let want = dribble_pos(p.feet, p.facing, side, p.phase, speed);
            g.ball.p = match p.catch_t {
                _ if hoop174_shot::on() => p.sk.ball(p.feet, p.facing, want, g.ball.p), // shot175
                Some(t) => {
                    let k = smooth(t / 0.25);
                    g.ball.p.lerp(want, k.max(0.25))
                }
                None => want,
            };
            g.ball.w = right_of(p.facing) * if p.sk.holding() { 0.001 } else if p.phase < 0.45 { -14.0 } else { 14.0 };
            let wl = g.ball.w.length();
            g.ball.rot = (Quat::from_axis_angle(g.ball.w / wl, wl * dt) * g.ball.rot).normalize();
            g.ball.v = p.vel;
            // AI keeps the ball on the side away from his man
            if tm.ai(h) && tm.pl[h].cross.is_none() && tm.pl[h].phase > 0.9 {
                let d = tm.defender_of(h);
                let rr = right_of(tm.pl[h].facing);
                let ws = if flat(tm.pl[d].feet - tm.pl[h].feet).dot(rr) > 0.0 { -1.0 } else { 1.0 };
                tm.pl[h].side = ws;
            }
            return;
        }
        // ---- loose ball / shot in the air
        if let Some(s) = tm.shot.as_mut()
            && !s.blocked
            && let Some((bt, by)) = s.block
            && s.t >= bt
        {
            s.blocked = true;
            let hand = tm.pl[by].hands[0];
            g.ball.p = g.ball.p.lerp(hand + Vec3::Y * 0.1, 0.6);
            let away = flat(g.ball.p - rimh()).normalize_or(out_dir(H));
            let sd = Vec3::new(-away.z, 0.0, away.x) * if tm.frame % 2 == 0 { 1.2 } else { -1.2 };
            g.ball.v = away * 3.4 + sd + Vec3::Y * 1.2;
            g.ball.w = Vec3::ZERO;
            let team = tm.pl[by].team;
            tm.pl[by].stats[4] += 1;
            tm.last_touch = team;
            let name = tm.pl[by].name.clone();
            tm.ev(4, team, by, 0);
            st.note = Some((if team == 0 { format!("BLOCKED BY {name}") } else { format!("REJECTED BY {name}") }, 1.6));
            if team == 1 {
                tm.bark(by, "observe - PC (insult)", 0.9);
            } else {
                let hype = if by == 1 { 2 } else { 1 };
                tm.bark(hype, "combat - congratulate player", 0.6);
            }
            play(Snd::Board, g.ball.p, 1.0);
            log::info!("team174: BLOCK by {name}");
        }
        let n = ((dt / (1.0 / 240.0)).ceil() as usize).clamp(1, 40);
        let hstep = dt / n as f32;
        let mut hits = tm.shot.as_ref().map(|s| s.hits).unwrap_or_default();
        let h0 = hits;
        let vy0 = g.ball.v.y;
        let mut through = false;
        for _ in 0..n {
            through |= g.ball.step(hstep, &mut hits);
        }
        if hits.rim > h0.rim {
            play(Snd::Rim, g.ball.p, 0.9);
            tm.rim_reset = true;
        }
        if hits.board > h0.board {
            play(Snd::Board, g.ball.p, 0.9);
        }
        if hits.floor > h0.floor || (tm.shot.is_none() && vy0 < -1.0 && g.ball.v.y > 0.3) {
            play(Snd::Bounce, g.ball.p, (-vy0 / 6.0).clamp(0.2, 1.0));
        }
        if through {
            play(Snd::Net, rimh(), 1.0);
        }
        let mut made_now = None;
        if let Some(s) = tm.shot.as_mut() {
            s.hits = hits;
            s.t += dt;
            if through && !s.hits.made && !s.blocked {
                s.hits.made = true;
                made_now = Some(*s);
                g.ball.v *= 0.45;
                st.swish172 = Some((H, 0.0));
            }
            if !s.hits.made && h0.floor == 0 && hits.floor >= 1 && !s.blocked {
                log::info!("team174: MISS {:?} by #{} (rim {} board {}) ball at {:.2?}", s.kind, s.by, s.hits.rim, s.hits.board, g.ball.p.to_array());
                let (team, by) = (s.team, s.by);
                tm.ev(6, team, by, 0);
            }
        }
        if let Some(s) = made_now {
            let tag = GANGS[if s.team == 0 { 0 } else { tm.opp }].tag;
            if s.valid {
                tm.score[s.team as usize] += s.pts;
                let p = &mut tm.pl[s.by];
                p.stats[0] += s.pts;
                p.fg[0] += 1;
                if s.pts == 3 {
                    p.fg[2] += 1;
                }
                if let Some(a) = s.assist {
                    tm.pl[a].stats[2] += 1;
                }
                let kind = if s.kind == Kind::Dunk { 3 } else if s.pts == 3 { 2 } else { 1 };
                tm.ev(kind, s.team, s.by, s.pts);
            }
            tm.pl[s.by].celebrate = 1.6;
            if s.valid {
                if s.team == 1 {
                    let who = s.by;
                    let sit = if s.pts == 3 || s.kind == Kind::Dunk { "observe - PC (insult rank 2)" } else { "combat - congratulate self" };
                    tm.bark(who, sit, 0.8);
                } else {
                    let hype = if s.by == 1 { 2 } else { 1 };
                    tm.bark(hype, "combat - congratulate player", if s.by == 0 { 0.75 } else { 0.4 });
                }
            }
            let call = match s.kind {
                Kind::Dunk => "DUNK!".to_string(),
                Kind::Layup => "LAYUP".to_string(),
                _ if s.pts == 3 => "3 POINTER".to_string(),
                _ if s.hits.rim == 0 && s.hits.board == 0 => "SWISH".to_string(),
                _ => "BUCKET".to_string(),
            };
            let call = if !s.valid { "NO CLEAR - NO POINTS".to_string() } else if let Some(a) = s.assist { format!("{call} - {} ASSIST {}", tag, tm.pl[a].name) } else { format!("{call} - {tag}") };
            st.note = Some((call, 2.2));
            tm.check = Some((1.9, 1 - s.team));
            log::info!("team174: MADE {:?} {} pts by {} (valid {}, assist {:?}) SAINTS {} - {} {}", s.kind, s.pts, tm.pl[s.by].name, s.valid, s.assist.map(|a| tm.pl[a].name.clone()), tm.score[0], tm.score[1], GANGS[tm.opp].tag);
            return;
        }
        if !live || tm.check.is_some() {
            return;
        }
        // out of bounds: the fence or past the centre line (last touch loses it)
        let p = g.ball.p;
        let at_fence = p.x <= FX[0] + BALL_R + 0.01 || p.x >= FX[1] - BALL_R - 0.01 || p.z <= FZ[0] + BALL_R + 0.01 || p.z >= FZ[1] - BALL_R - 0.01;
        if (at_fence && p.y < FLOOR + 2.4) || along(p) > along_max() + 0.6 {
            let team = 1 - tm.last_touch;
            st.note = Some(("OUT OF BOUNDS".into(), 1.4));
            tm.ev(7, tm.last_touch, 0, 0);
            tm.check = Some((1.0, team));
            tm.shot = None;
            log::info!("team174: out of bounds at {:.1?} -> {}", p.to_array(), if team == 0 { "SAINTS" } else { GANGS[tm.opp].tag });
            return;
        }
        // pick-ups
        if tm.shot.is_some_and(|s| s.hits.made || s.t < 0.45) {
            return;
        }
        let mut best: Option<(f32, usize)> = None;
        for i in 0..6 {
            let q = &tm.pl[i];
            if q.act.is_some() || q.stumble > 0.0 {
                continue;
            }
            let reach = q.feet + fwd_of(q.facing) * 0.25;
            let d = flat(p - reach).length();
            if let Some(rt) = q.reb {
                // move175: in the air the hands take it high
                if (REB_T0..REB_T0 + REB_AIR * 0.85).contains(&rt) && (p - reb_hands(q.feet, q.facing, rt.min(0.6))).length() < 0.62 && best.is_none_or(|b| d - 1.0 < b.0) {
                    best = Some((d - 1.0, i));
                }
                continue;
            }
            if d < 0.8 && p.y < FLOOR + 2.0 && best.is_none_or(|b| d < b.0) {
                best = Some((d, i));
            }
        }
        if let Some((_, i)) = best {
            let call = tm.gain(i, false);
            if !call.is_empty() {
                st.note = Some((call, 1.1));
            }
        }
    }

    fn hoop174_anim_tick(&mut self, tm: &mut Team, g: &mut Game, dt: f32) {
        let _ = g;
        tm.pose_dt = dt;
        let h = tm.holder;
        for (i, p) in tm.pl.iter_mut().enumerate() {
            let busy = p.act.is_some() || p.mv.is_some() || p.cross.is_some();
            if let Some(m) = p.mv.as_ref().filter(|m| m.kind == 1) {
                p.sk.step_back(m.t); // shot176
            }
            p.sk.tick(dt, flat(p.vel).length(), h == Some(i), busy); // shot175
        }
    }

    /// Body 0 = the real player: its capsule follows the 3v3 sim (no keys reach the player controller).
    fn hoop174_sync_player(&mut self, tm: &mut Team) {
        let cur = self.player.position();
        let want = tm.pl[0].feet;
        let d = flat(want - cur);
        if d.length() > 1.5 {
            self.player.place(want + Vec3::Y * 0.05, tm.pl[0].facing);
        } else if d.length() > 1e-4 {
            self.player.shove124(d);
        }
        let now = self.player.position();
        if flat(now - want).length() > 0.05 {
            tm.pl[0].feet = clamp_court(floor_at(now));
        }
        self.player.set_facing(tm.pl[0].act.map_or(tm.pl[0].facing, |a| hoop174_shot::act_face(&a))); // shot175
    }

    /// Broadcast camera for the half court (same rig as hoop172: south sideline, leads the ball, keeps the rim in frame).
    fn hoop174_camera(&mut self, g: &mut Game, tm: &Team, dt: f32) {
        if let Some((t, hoop)) = g.cut.as_mut() {
            *t += dt;
            if *t < 1.9 {
                let r = rim(*hoop);
                let o = out_dir(*hoop);
                let ax = flat(rim(0) - rim(1)).normalize_or(Vec3::X);
                let n = Vec3::new(ax.z, 0.0, -ax.x);
                g.cam.pos = r + o * 3.4 + n * 3.0 + Vec3::Y * (FLOOR + 1.0 - r.y);
                g.cam.fov_y_deg = 48.0;
                g.cam.look_at(r - Vec3::Y * 0.9);
                g.cam_look = r;
                self.camera = g.cam;
                return;
            }
            g.cut = None;
            g.snap172 = true;
        }
        let ci = match tm.cam_i {
            Some(9) => tm.pass.map(|p| p.to).or(tm.holder.map(|h| if tm.pl[h].sk.winding() { tm.pl[h].sk.to } else if h == tm.user { tm.pass_to.unwrap_or(h) } else { h })).unwrap_or(tm.user), // shot175 QA
            Some(8) => (0..6).find(|&i| tm.pl[i].reb.is_some()).or(tm.holder).unwrap_or_else(|| (0..6).min_by(|&a, &b| flat(tm.pl[a].feet - g.ball.p).length().total_cmp(&flat(tm.pl[b].feet - g.ball.p).length())).unwrap_or(0)), // move176 QA: the rebounder
            i => i.unwrap_or(tm.user).min(5),
        };
        let uf = tm.pl[ci].feet;
        if let Some([d, yaw, h, lh, rimc]) = g.qa_cam {
            let ang = yaw.to_radians();
            let at = if rimc > 0.5 { rimh() - Vec3::Y * lh } else { uf + Vec3::Y * lh };
            g.cam.pos = Vec3::new(at.x, if rimc > 0.5 { at.y } else { uf.y }, at.z) + Vec3::new(ang.sin(), 0.0, ang.cos()) * d + Vec3::Y * h;
            g.cam.pos.x = g.cam.pos.x.clamp(FX[0] + 0.25, FX[1] - 0.25); // move176: QA cam stays inside the fence
            g.cam.pos.z = g.cam.pos.z.clamp(FZ[0] + 0.25, FZ[1] - 0.25);
            g.cam.fov_y_deg = 40.0;
            g.cam.look_at(at);
            self.camera = g.cam;
            return;
        }
        let c = centre();
        let ax = flat(rim(0) - rim(1)).normalize_or(Vec3::X);
        let n = Vec3::new(ax.z, 0.0, -ax.x);
        let handler = tm.holder.map_or(flat(g.ball.p), |h| flat(tm.pl[h].feet));
        let mut cen = Vec3::ZERO;
        for p in &tm.pl {
            cen += flat(p.feet);
        }
        cen /= tm.pl.len() as f32;
        let lead_w = tm.holder.map_or(Vec3::ZERO, |h| (flat(tm.pl[h].vel) * 0.35).clamp_length_max(1.6));
        g.lead += (lead_w - g.lead) * (1.0 - (-2.0 * dt).exp());
        let focus = handler * 0.38 + flat(g.ball.p) * 0.12 + flat(rimh()) * 0.28 + cen * 0.22 + g.lead;
        let rel = focus - flat(c);
        let along_c = rel.dot(ax);
        let across = rel.dot(n);
        let fence_across = (Vec3::new(c.x, 0.0, FZ[0]) - flat(c)).dot(n);
        let back = (across + 10.0).min(fence_across + 2.8);
        let dh = (back - across).max(2.5);
        let hgt = 4.2 + (10.0 - dh).max(0.0) * 0.45;
        let want = c + ax * along_c + n * (across + dh) + Vec3::Y * hgt;
        let look = c + ax * along_c + n * across + Vec3::Y * 1.0;
        if g.started < 0.05 || g.snap172 {
            g.snap172 = false;
            g.cam.pos = want;
            g.cam_look = look;
        }
        let k = 1.0 - (-2.8 * dt).exp();
        let kl = 1.0 - (-4.5 * dt).exp();
        g.cam.pos += (want - g.cam.pos) * k;
        g.cam_look += (look - g.cam_look) * kl;
        g.cam.fov_y_deg = 42.0;
        g.cam.look_at(g.cam_look);
        self.camera = g.cam;
    }
}

fn act_code(p: &Pl) -> u8 {
    match p.act {
        Some(a) => match a.kind {
            Kind::Jump => 1,
            Kind::Layup => 2,
            Kind::Dunk => 3,
            Kind::Contest => 4,
        },
        None if p.pass_t.is_some() => 5,
        None if p.catch_t.is_some() => 6,
        None if p.screen.is_some_and(|(_, t)| t > 0.0) => 7,
        None if p.celebrate > 0.0 => 8,
        None => 0,
    }
}

fn team_view(gang: usize, score: u32) -> TeamView174 {
    let g = &GANGS[gang];
    TeamView174 { name: g.name.into(), tag: g.tag.into(), gang: gang as u8, prim: g.prim, sec: g.sec, score }
}

impl crate::app::Running {
    fn hoop174_build_view(tm: &Team, g: &Game) -> HoopView174 {
        let players = tm
            .pl
            .iter()
            .enumerate()
            .map(|(i, p)| PlayerView174 {
                team: p.team,
                name: p.name.clone(),
                feet: p.feet,
                facing: p.act.map_or(p.facing, |a| a.facing),
                has_ball: tm.holder == Some(i),
                user: i == tm.user,
                act: act_code(p),
                meter: p.act.filter(|a| matches!(a.kind, Kind::Jump | Kind::Layup) && !a.released).map(|a| (0.85 * a.t / (a.j0 + a.air * 0.5)).min(1.0)),
                stats: p.stats,
                fg: p.fg,
            })
            .collect();
        HoopView174 {
            mode: 3,
            teams: [team_view(0, tm.score[0]), team_view(tm.opp, tm.score[1])],
            target: TARGET,
            clock: tm.clock,
            shot_clock: Some(tm.shot_clock.max(0.0)),
            poss: if tm.holder.is_some() || tm.pass.is_some() { tm.poss } else { 2 },
            hoop: H,
            ball: g.ball.p,
            players,
            user: tm.user,
            pass_to: tm.pass_to,
            event: tm.event.clone(),
            over: tm.over.is_some(),
            check: tm.check.is_some() || tm.live_t < 0.9,
            menu: None,
            frame: tm.frame,
            started: if tm.intro > 0.0 { -tm.intro } else { tm.started },
        }
    }

    /// Fallback HUD (hoop171 scorebug + meter) for the 3v3 until look174's broadcast package draws from HoopView174.
    fn hoop174_hud_view(&self, st: &State, tm: &Team, g: &Game) -> crate::mission::hud::Hoop171View {
        let cam = self.camera;
        let tanh = (cam.fov_y_deg.to_radians() * 0.5).tan().max(1e-3);
        let f = cam.forward();
        let r = cam.right();
        let u = r.cross(f);
        let up = &tm.pl[tm.user];
        let p = up.feet + Vec3::Y * 1.1;
        let d = p - cam.pos;
        let zf = d.dot(f);
        let anchor = (zf > 0.3).then(|| [d.dot(r) / zf / tanh, d.dot(u) / zf / tanh]);
        let meter = match up.act {
            Some(a) if matches!(a.kind, Kind::Jump | Kind::Layup) && !a.released => Some(((0.85 * a.t / (a.j0 + a.air * 0.5)).min(1.0), GREEN.0, GREEN.1, None)),
            _ => g.flash.map(|(c, m, _)| (m, GREEN.0, GREEN.1, Some(c))),
        };
        let call = st.note.as_ref().map(|(t, left)| {
            let c = if t.contains("BRICK") || t.contains("MISS") || t.contains("VIOLATION") || t.contains("OUT OF") { [1.0, 0.45, 0.35, 1.0] } else { [1.0, 0.85, 0.25, 1.0] };
            (t.clone(), c, (*left / 0.4).min(1.0))
        });
        let zone = (tm.holder == Some(tm.user) && up.act.is_none()).then(|| if drim(up.feet) >= r3() { 3 } else { 2 });
        let poss = if tm.holder.is_some() || tm.pass.is_some() { if tm.poss == 0 { 1 } else { 2 } } else { 0 };
        crate::mission::hud::Hoop171View {
            title: format!("SAINTS vs {}   SHOT {:>2}", GANGS[tm.opp].tag, tm.shot_clock.max(0.0).ceil() as u32),
            points: tm.score[0],
            target: TARGET,
            clock: tm.clock,
            makes: up.fg[0],
            shots: up.fg[1],
            threes: up.fg[2],
            call,
            meter,
            anchor,
            zone,
            cpu: Some(tm.score[1]),
            poss,
        }
    }

    /// 1v1 (hoop172) into the same read-only view, so look174 draws both modes from one struct.
    pub(super) fn hoop174_view_1v1(&self, st: &State) {
        if ACTIVE.load(Ordering::Relaxed) {
            return;
        }
        let Some(g) = st.game.as_ref() else { return };
        let Some(v) = g.v1.as_ref() else { return };
        let feet = self.player.position();
        let facing = self.player.body_pose().1;
        let frame = SIDE.with(|s| {
            let mut sd = s.borrow_mut();
            sd.frame += 1;
            sd.frame
        });
        let you_meter = g.act.filter(|a| matches!(a.kind, Kind::Jump | Kind::Layup) && !a.released).and(g.meter);
        let mut cpu_team = team_view(1, v.cpu);
        cpu_team.name = "CPU".into();
        cpu_team.tag = "CPU".into();
        cpu_team.gang = 9;
        cpu_team.prim = [0.75, 0.75, 0.78];
        let act = |a: Option<Act>| a.map_or(0, |a| match a.kind { Kind::Jump => 1, Kind::Layup => 2, Kind::Dunk => 3, Kind::Contest => 4 });
        let view = HoopView174 {
            mode: 1,
            teams: [team_view(0, g.points), cpu_team],
            target: TARGET,
            clock: g.clock,
            shot_clock: None,
            poss: if g.has_ball { 0 } else if v.cpu_ball { 1 } else { 2 },
            hoop: H,
            ball: g.ball.p,
            players: vec![
                PlayerView174 { team: 0, name: "PLAYA".into(), feet, facing, has_ball: g.has_ball, user: true, act: act(g.act), meter: you_meter, stats: [g.points, 0, 0, 0, 0], fg: [g.makes, g.shots, g.threes] },
                PlayerView174 { team: 1, name: "CPU".into(), feet: v.feet, facing: v.facing, has_ball: v.cpu_ball, user: false, act: act(v.act), meter: None, stats: [v.cpu, 0, 0, 0, 0], fg: [v.cpu_makes, v.cpu_shots, 0] },
            ],
            user: 0,
            pass_to: None,
            event: None,
            over: g.over.is_some(),
            check: v.check.is_some(),
            menu: None,
            frame,
            started: g.started,
        };
        SIDE.with(|s| s.borrow_mut().view = Some(view));
    }

    /// The 6 bodies of a 3v3 (from hoop171_pose): locomotion + hoop173 mocap layers + arm IK (ball / pass / catch / contest /
    /// screen / celebrate). Body 0 = the player's own body (override_player_pose), 1..5 = Gfx174.
    pub(super) fn hoop174_pose(&mut self) {
        let mut out0: Option<(Vec<Mat4>, Mat4)> = None;
        let mut outs: Vec<(usize, Vec<Mat4>, Mat4)> = Vec::new();
        let mut ball_xf = None;
        SIDE.with(|s| {
            let mut sd = s.borrow_mut();
            let Some(tm) = sd.team.as_mut() else { return };
            let dt = tm.pose_dt;
            let ball = ST.with(|s| s.borrow().game.as_ref().map(|g| (g.ball.p, g.ball.rot)));
            let Some((b, brot)) = ball else { return };
            let model0 = self.entities.player_model();
            for i in 0..6 {
                let c: &GpuChar = if i == 0 {
                    match self.entities.player_body() {
                        Some(c) => c,
                        None => continue,
                    }
                } else {
                    match self.hoop174.get(&tm.pl[i].preset) {
                        Some(c) => c,
                        None => continue,
                    }
                };
                let rig = &c.ch.rig;
                let holder = tm.holder == Some(i);
                let defence = tm.pl[i].team != tm.poss;
                let receiving = tm.pass.is_some_and(|ps| ps.to == i) || (tm.pass_to == Some(i) && !defence);
                // move174: body role for hoop174_move (1 on-ball D, 2 help D, 3 off-ball O, 4 loose ball / ready, 5 dead ball rest)
                let mv_role: u8 = if tm.check.is_some() || tm.over.is_some() {
                    5
                } else if tm.poss == 2 {
                    4
                } else if m175() && tm.holder.is_none() && tm.pass.is_none() {
                    if defence && tm.shot.is_some() && drim(tm.pl[tm.pl[i].mark].feet) < 5.4 { 6 } else { 4 } // move175: box out
                } else if defence {
                    if tm.holder.is_some_and(|h| tm.pl[i].mark == h) { 1 } else { 2 }
                } else {
                    3
                };
                let p = &mut tm.pl[i];
                let speed = flat(p.vel).length();
                let state = if speed < 0.25 { Locomotion::Idle } else if speed < 2.4 { Locomotion::Walk } else if speed < 4.6 { Locomotion::Run } else { Locomotion::Sprint };
                let guard175 = defence && p.act.is_none() && tm.check.is_none() && tm.over.is_none();
                let legs175 = hoop174_loco::legs175_on(); // move175
                let base = if legs175 { hoop174_loco::base175(i as u8, c, &mut p.anim, p.feet, p.facing, guard175, dt) } else { advance_global(c, &mut p.anim, state, speed, dt) };
                if base.len() != rig.bones.len() {
                    continue;
                }
                p.clock.speed = speed;
                p.clock.guard_t += dt;
                let input = hoop173::BodyIn {
                    act: p.act,
                    dribble: (holder && p.act.is_none()).then_some((p.phase, p.side, p.cross)),
                    spin: p.mv.as_ref().filter(|m| m.kind == 2).map(|m| ((m.t / hoop172::mv_dur(2)).clamp(0.0, 1.0), p.side)),
                    guard: defence && p.act.is_none() && p.celebrate <= 0.0,
                    sk: p.sk, // shot175
                    mv: super::hoop174_move::MvIn { id: i as u8, on: true, feet: p.feet, facing: p.facing, role: mv_role, stumble: p.stumble, celebrate: p.celebrate, rebound: p.reb.unwrap_or(0.0) }, // move174 // move175: rebound
                };
                let mut pose = if hoop173::on173() {
                    let l = hoop173::layers(&mut p.clock, &input);
                    hoop173::apply(rig, &base, &l)
                } else {
                    base.clone()
                };
                let mut lift = p.act.as_ref().map_or(0.0, body_lift);
                if let Some(rt) = p.reb {
                    lift += reb_lift(rt); // move175
                }
                if let Some(m) = p.mv.as_ref() {
                    lift += hoop172::mv_lift(m);
                }
                let facing = p.act.map_or(p.facing, |a| hoop174_shot::act_face(&a)); // shot175
                let feet = p.feet;
                let h175 = match p.act.as_ref() {
                    Some(a) => hoop174_shot::shot_hands(a, feet),
                    None if p.reb.is_some() => None, // hoop176
                    None => p.sk.hands(feet, facing, holder),
                };
                let model = if i == 0 {
                    Mat4::from_translation(Vec3::Y * lift) * model0
                } else {
                    Mat4::from_rotation_translation(Quat::from_rotation_y(facing + std::f32::consts::PI), feet + Vec3::Y * lift)
                };
                if legs175 {
                    // move175: planted feet, before the arm IK
                    let busy = p.act.is_some() || p.mv.is_some() || p.reb.is_some() || p.sk.legging(); // shot176
                    hoop174_loco::legs175(rig, &mut pose, model, &hoop174_loco::LegIn { id: i as u8, feet, facing, lift, busy, guard: guard175, dt });
                }
                hoop174_loco::log175(i as u8, rig, &pose, model, feet, facing, dt, (p.act.is_some() || p.reb.is_some()) as u32 + 2 * holder as u32 + 4 * tm.poss as u32 + 8 * (tm.check.is_some() || tm.live_t < 0.9) as u32);
                let f = fwd_of(facing);
                let r = right_of(facing);
                let up = Vec3::Y;
                let base_y = feet.y + lift;
                let mut targets: Vec<(bool, Vec3, Vec3, f32)> = Vec::new();
                let mut on_ball = false;
                match p.act {
                    None if p.reb.is_some() => {
                        // move175: rebound = both hands up to the ball, then it comes down to the chest
                        let rt = p.reb.unwrap();
                        let c0 = if holder { b } else { reb_hands(feet, facing, rt.min(0.62)) };
                        let w = if holder { 1.0 } else { smooth((rt - 0.1) / 0.14) * (1.0 - smooth((rt - 0.62) / 0.25)) };
                        on_ball = holder;
                        targets.push((true, c0 + r * 0.13 - up * 0.02, r * 0.7 - f * 0.1 - up * 0.4, w));
                        targets.push((false, c0 - r * 0.13 - up * 0.02, -r * 0.7 - f * 0.1 - up * 0.4, w));
                    }
                    Some(a) if a.kind == Kind::Contest => {
                        let top = Vec3::new(feet.x, base_y + 2.3, feet.z) + f * 0.28;
                        targets.push((true, top + r * 0.2, r * 0.6 - f * 0.2, 1.0));
                        targets.push((false, top - r * 0.2, -r * 0.6 - f * 0.2, 1.0));
                    }
                    Some(a) if !a.released => {
                        on_ball = holder;
                        targets.push((true, b - f * 0.09 - up * 0.07 + r * 0.02, f * 0.5 + r * 0.6 - up * 0.3, 1.0));
                        if a.kind == Kind::Jump || a.t < a.j0 {
                            targets.push((false, b - r * 0.13 - up * 0.02, -r * 0.7 + f * 0.2 - up * 0.3, 1.0));
                        }
                    }
                    Some(a) if a.t - a.rel_t < 0.45 => {
                        let top = Vec3::new(feet.x, base_y + 2.15, feet.z) + f * 0.35;
                        targets.push((true, top, r * 0.6 + f * 0.2 - up * 0.3, 1.0));
                    }
                    Some(_) => {}
                    None if holder && p.catch_t.is_some() && !hoop174_shot::on() => {
                        // catch: two hands take the ball in front of the chest
                        on_ball = true;
                        targets.push((true, b + r * 0.12 - f * 0.05, r * 0.7 - up * 0.5, 1.0));
                        targets.push((false, b - r * 0.12 - f * 0.05, -r * 0.7 - up * 0.5, 1.0));
                    }
                    None if holder => {
                        let side = if p.cross.is_some_and(|c| c > 0.21) { -p.side } else { p.side };
                        let top_y = b.y + BALL_R + 0.045;
                        let hy = top_y.clamp(feet.y + 0.74, feet.y + 1.02);
                        on_ball = (top_y - hy).abs() < 0.06;
                        targets.push((side > 0.0, Vec3::new(b.x, hy, b.z) - f * 0.035, r * side * 0.6 - f * 0.4 - up * 0.4, 1.0));
                    }
                    None if p.pass_t.is_some() && !hoop174_shot::on() => {
                        // chest pass: both arms snap out towards the target
                        let (t, tgt) = p.pass_t.unwrap();
                        let k = smooth(t / 0.12) * (1.0 - smooth((t - 0.22) / 0.18));
                        let dir = flat(tgt - feet).normalize_or(f);
                        let hand = Vec3::new(feet.x, base_y + 1.25, feet.z) + dir * (0.25 + 0.4 * k);
                        targets.push((true, hand + right_of(face(feet, tgt)) * 0.12, r * 0.7 - up * 0.5, k));
                        targets.push((false, hand - right_of(face(feet, tgt)) * 0.12, -r * 0.7 - up * 0.5, k));
                    }
                    None if p.celebrate > 0.0 => {
                        // fist up (GUESSED celebration until a mocap clip exists)
                        let k = smooth(p.celebrate / 0.3).min(1.0);
                        targets.push((true, Vec3::new(feet.x, base_y + 2.05, feet.z) + f * 0.1 + r * 0.25, r * 0.7 + f * 0.2, k));
                    }
                    None if p.screen.is_some_and(|(_, t)| t > 0.0) => {
                        // screen: arms crossed low in front, braced
                        let c0 = Vec3::new(feet.x, base_y + 0.95, feet.z) + f * 0.22;
                        targets.push((true, c0 - r * 0.08, r * 0.6 - up * 0.3, 1.0));
                        targets.push((false, c0 + r * 0.08, -r * 0.6 - up * 0.3, 1.0));
                    }
                    None if p.swipe > 0.0 && legs175 => {
                        let s = hoop174_loco::swipe176(hoop174_loco::SWIPE_T - p.swipe, feet, facing, b); // move176
                        hoop174_loco::swipe_body176(rig, &mut pose, s.0, s.3);
                        targets.push(s);
                    }
                    None if p.swipe > 0.0 => {
                        let k = (p.swipe / 0.35).clamp(0.0, 1.0);
                        let reach = Vec3::new(feet.x, feet.y + 0.95, feet.z) + f * (0.45 + 0.3 * (1.0 - k)) + r * 0.15;
                        targets.push((true, reach, r * 0.6 - up * 0.4, 1.0));
                    }
                    None if receiving && !hoop174_shot::on() => {
                        // call for / reach for the ball: hands up and out
                        let hand = Vec3::new(feet.x, base_y + 1.3, feet.z) + f * 0.4;
                        targets.push((true, hand + r * 0.15, r * 0.7 - up * 0.4, 0.8));
                        targets.push((false, hand - r * 0.15, -r * 0.7 - up * 0.4, 0.8));
                    }
                    None => {}
                }
                if legs175
                    && !holder
                    && let Some(h) = hoop174_loco::guard_hands176(i as u8, mv_role == 1 && p.act.is_none() && p.reb.is_none(), feet, facing, b, dt)
                {
                    targets.splice(0..0, h); // move176: active hands under everything else
                }
                if let Some(h) = h175.as_ref() {
                    h.mix(p.act.is_some(), &mut targets, &mut on_ball); // shot175
                }
                let tgt: Vec<(bool, Vec3)> = targets.iter().map(|t| (t.0, t.1)).collect();
                for (right, t, pole, w) in targets {
                    arm_ik(rig, &mut pose, model, right, t, pole, w);
                }
                if let (Some(hr), Some(hl)) = (hoop172::hand_world(rig, &pose, model, true), hoop172::hand_world(rig, &pose, model, false)) {
                    p.hands = [hr, hl];
                    if on_ball && !tgt.is_empty() {
                        let mut dsum = Vec3::ZERO;
                        for (right, t) in &tgt {
                            dsum += if *right { hr } else { hl } - *t;
                        }
                        let delta = (dsum / tgt.len() as f32).clamp_length_max(0.35);
                        ball_xf = Some(Mat4::from_rotation_translation(brot, b + delta));
                        if p.act.is_none() {
                            hoop174_shot::dribble_palm(rig, &mut pose, model, tgt[0].0, b + delta, 1.0); // shot175
                        }
                    }
                    if let Some(h) = h175.as_ref()
                        && let Some(q) = hoop174_shot::finish(rig, &mut pose, model, b, h)
                    {
                        ball_xf = Some(Mat4::from_rotation_translation(brot, q)); // shot175
                    }
                }
                let see = if p.sk.pass.is_some() { feet + f * 6.0 + up * 1.5 } else if holder { rimh() } else { b };
                let ew = if p.celebrate > 0.0 { 0.0 } else if p.mv.as_ref().is_some_and(|m| m.kind == 2) { 0.3 } else { 0.85 };
                hoop174_shot::eyes(rig, &mut pose, model, i, see, ew, dt); // shot176
                if i == 0 {
                    out0 = Some((pose, model));
                } else {
                    outs.push((i - 1, palette_of(c, &pose), model));
                }
            }
        });
        if let Some((pose, model)) = out0 {
            self.entities.override_player_pose(&pose, model);
            self.combat.hide_weapon162();
        }
        self.hoop174.show = [false; 5];
        for (b, pal, xf) in outs {
            self.hoop174.pal[b] = pal;
            self.hoop174.xf[b] = xf;
            self.hoop174.show[b] = true;
        }
        if let Some(m) = ball_xf {
            ST.with(|s| s.borrow_mut().ball_xf = Some(m));
        }
    }

    /// QA verbs (STILWATER_HOOP171_QA, team174 part): team:<gang 1..3>[,auto 0/1] | t3auto:<0/1> | t3force:shoot|pnr|pass|drive|steal |
    /// t3give:<team> | t3score:<home>,<away> | t3user:<i> | t3clock:<s>. false = unknown verb.
    pub(super) fn hoop174_qa(&mut self, game: &mut Option<Game>, verb: &str, arg: &str, nums: &[f32]) -> bool {
        match verb {
            "team" => {
                let opp = nums.first().map_or(1, |x| (*x as usize).clamp(1, 3));
                let p = centre() + Vec3::Y * 0.3;
                self.player.place(p, face(p, rim(0)));
                *game = Some(self.hoop174_start_mode(opp - 1));
                let auto = nums.get(1).is_none_or(|x| *x > 0.5);
                SIDE.with(|s| {
                    if let Some(tm) = s.borrow_mut().team.as_mut() {
                        tm.auto = auto;
                    }
                });
            }
            "t3cam" | "t3fast" | "t3seed" | "t3auto" | "t3force" | "t3give" | "t3score" | "t3user" | "t3clock" => {
                SIDE.with(|s| {
                    let mut sd = s.borrow_mut();
                    let Some(tm) = sd.team.as_mut() else { return };
                    match verb {
                        "t3fast" => tm.fast = nums.first().map_or(1, |x| (*x as u32).clamp(1, 16)),
                        "t3seed" => tm.seed ^= (nums.first().map_or(1.0, |x| *x) as u32).wrapping_mul(0x9e37_79b9),
                        "t3cam" => tm.cam_i = nums.first().map(|x| (*x as usize).min(9)), // shot175: 9 = the receiver of the next pass
                        "t3auto" => tm.auto = nums.first().is_none_or(|x| *x > 0.5),
                        "t3force" => {
                            tm.force = Some(arg.trim().to_string());
                            if let Some(h) = tm.holder {
                                tm.pl[h].plan = Plan::Size;
                                tm.pl[h].plan_t = 10.0;
                            }
                        }
                        "t3give" => tm.check = Some((0.0, nums.first().map_or(0, |x| (*x as u8).min(1)))),
                        "t3score" => {
                            let s = [nums.first().map_or(0, |x| *x as u32), nums.get(1).map_or(0, |x| *x as u32)];
                            // QA jump in score: credit the difference to each side's players in turn so the box score still adds up
                            for team in 0..2 {
                                let mut add = s[team].saturating_sub(tm.score[team]);
                                let mut k = 0;
                                while add > 0 {
                                    let pts = add.min(2);
                                    let i = team * 3 + k % 3;
                                    tm.pl[i].stats[0] += pts;
                                    tm.pl[i].fg[0] += 1;
                                    tm.pl[i].fg[1] += 1;
                                    add -= pts;
                                    k += 1;
                                }
                            }
                            tm.score = s;
                        }
                        "t3user" => tm.user = nums.first().map_or(0, |x| (*x as usize).min(2)),
                        _ => tm.clock = nums.first().copied().unwrap_or(600.0),
                    }
                });
            }
            _ => return false,
        }
        true
    }
}

/// HUD hook (hoop171_hud): the mode menu + the 3v3 scorebug fallback + end screen. true = handled (hoop171 draws nothing).
pub(super) fn hud174(h: &mut crate::mission::hud::MissionHud) -> bool {
    SIDE.with(|s| {
        let sd = s.borrow();
        if let Some(m) = sd.menu.as_ref() {
            h.objective = None;
            h.objective_rich = None;
            h.help = None;
            h.help_rich = None;
            h.help_alpha = None;
            let lines = MENU_ITEMS.iter().enumerate().map(|(i, t)| if i == m.sel { format!(">  {t}  <") } else { t.to_string() }).collect();
            h.end = Some(("PROJECTS COURT".into(), "PICK YOUR GAME".into(), lines, 1.0));
            h.prompt = Some("W / S  pick     E / SPACE  play     BACKSPACE  back".into());
            return true;
        }
        let Some(tm) = sd.team.as_ref() else { return false };
        if super::hoop174_look::look174_hud().is_some() {
            return false; // look174's broadcast package draws the 3v3 from HoopView174
        }
        h.objective = None;
        h.objective_rich = None;
        h.help = None;
        h.help_rich = None;
        h.help_alpha = None;
        if let Some(v) = sd.hud.clone() {
            h.hoop171 = Some(v);
        }
        if tm.over.is_some() {
            let w = if tm.score[0] >= tm.score[1] { 0 } else { tm.opp };
            let head = if tm.score[0] == tm.score[1] { "TIE GAME".to_string() } else { format!("{} WIN", GANGS[w].tag) };
            let mut lines = vec!["PLAYER            PTS  REB  AST  STL  BLK   FG".to_string()];
            for p in &tm.pl {
                lines.push(format!("{:<16} {:>4} {:>4} {:>4} {:>4} {:>4}  {}/{}", p.name, p.stats[0], p.stats[1], p.stats[2], p.stats[3], p.stats[4], p.fg[0], p.fg[1]));
            }
            h.end = Some((head, format!("SAINTS {} - {} {}", tm.score[0], tm.score[1], GANGS[tm.opp].tag), lines, 1.0));
        } else if tm.intro > 0.0 {
            h.end = Some((format!("SAINTS  vs  {}", GANGS[tm.opp].tag), "3 ON 3  -  FIRST TO 21".into(), vec![], 1.0));
        } else if tm.started < 7.0 {
            h.prompt = Some("WASD move  SHIFT sprint  hold SPACE shoot  RMB/R pass  X screen  Q F C moves   DEFENCE: SPACE contest  E steal  RMB switch".into());
        }
        true
    })
}

#[cfg(test)]
mod tests174 {
    use super::*;
    /// A green layup / jumper from the usual spots goes in with the 3v3 timing (carry + release point + aim).
    #[test]
    fn team174_green_shots_go_in() {
        for (kind, d, ang) in [(Kind::Layup, 2.9, 20.0), (Kind::Layup, 2.0, -30.0), (Kind::Jump, 5.0, 0.0), (Kind::Jump, 6.4, 45.0)] {
            let mut tm = Team::new(1, "P".into());
            tm.pl[3].feet = spot(d, ang);
            tm.start_act(3, kind, Some(0.85));
            let mut a = tm.pl[3].act.unwrap();
            let dt = 1.0 / 60.0;
            let r = rimh();
            let mut ball = None;
            for _ in 0..200 {
                a.t += dt;
                let mut feet = tm.pl[3].feet;
                if kind == Kind::Layup {
                    let o = flat(a.from - r).normalize_or(out_dir(H));
                    let end = floor_at(r + o * 1.0);
                    feet = a.from.lerp(end, smooth(a.t / (a.j0 + a.air * 0.55)));
                }
                let m = (0.85 * a.t / (a.j0 + a.air * 0.5)).min(1.0);
                if m >= 0.85 {
                    let p0 = ball_at(&a, feet);
                    ball = Some((p0, aim(p0, kind, meter_err(m), 1.0)));
                    break;
                }
            }
            let (p0, v) = ball.expect("released");
            let mut b = Ball::new(p0);
            b.v = v;
            let mut hits = Hits::default();
            let mut made = false;
            for _ in 0..(240 * 3) {
                made |= b.step(1.0 / 240.0, &mut hits);
            }
            assert!(made, "{kind:?} from {d} m at {ang} deg: p0 {p0:?} ({:.2} m) v {v:?} hits {hits:?}", drim(p0));
        }
    }
}
