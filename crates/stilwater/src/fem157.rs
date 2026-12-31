// SPDX-License-Identifier: Apache-2.0
//! fem157: SR2 FEMALE PLAYER in the SR1 game (USER s157: "the female characters from saints row 2 with a
//! female gender option, and then the body type so the player can create breasts").
//!
//! What it does
//! * SR1 creator BODY page (also the plastic surgeon, which reuses the creator pages) gets a `Gender`
//!   row (Male / Female). Male = the old SR1 `pc_body` player, nothing changes. Female = the retail SR2
//!   player body (`cmBod_human` + SR2 female preset face / hair / default outfit, `sr2_player::build_body`)
//!   drawn instead of the SR1 body.
//! * Female BODY sliders (saved as normal creator sliders `slider.sr2 ...`, so saves, randomize, mouse drag
//!   and the surgeon all work): Body Shape (retail SR2 'body gender', 0 = full female .. 100 = neutral),
//!   Body Fat ('body fat'), Muscles ('body muscle'), Chest (NOT RETAIL, see below).
//! * Chest: SR2 has no breast slider (that is SR3's 'Sex Appeal'; VERIFIED: player_creation.xtbl Morph_Info
//!   list has none). Here = the retail 'body gender female' morph delta again, only on the chest: vertices in
//!   a height band of the body whose female delta points forwards. 50 = no change, 0 = flatter, 100 = about
//!   3x the retail female bust. Applied to the body AND every worn item (each item has its own morph bank
//!   with the same target), so tops follow. Band = GUESSED (STILWATER_FEM157_BAND="centre,halfwidth" as
//!   fractions of the body height, default 0.73,0.10).
//! * Animation: the player keeps the SR1 rig / clips / combat / vehicles exactly as before; every frame the
//!   final SR1 pose is retargeted onto the SR2 rig (sr2_peds::retarget, the same path the SR2 crowd and
//!   traffic drivers use).
//!
//! GUESSED / not done: the SR1 HEAD / EYES / HAIR / SKIN pages do not change the SR2 female head (it uses the
//! SR2 preset of the same race); SR1 store clothes are not put on the SR2 body (SR2 default female outfit);
//! cutscenes draw whatever the normal player draw path draws.
//!
//! Switch: STILWATER_FEM157=0 = old (no Gender row, always the SR1 body). Needs the SR2 install (sr2_wear::enabled).
//! QA: STILWATER_FEM157_QA="slider.sr2 gender=1;slider.sr2 chest=0.9" = that look on top of the current one.

use crate::creator::{CreatorCatalog, MorphDefinition, PlayerLook, Race, SliderKind};
use crate::sr2_player::Sr2Look;
use glam::Mat4;
use std::cell::Cell;
use std::sync::mpsc::{Receiver, Sender, channel};

pub(crate) const GENDER: &str = "sr2 gender";
pub(crate) const SHAPE: &str = "sr2 body shape";
pub(crate) const FAT: &str = "sr2 body fat";
pub(crate) const MUSCLE: &str = "sr2 muscles";
pub(crate) const CHEST: &str = "sr2 chest";

/// Retail SR2 default female figure (pcr01 PCR01_DEFAULT_FEMALE_FIGURE "slender"; player_regional_presets
/// female_slender = body gender .05, body fat .3, body muscle .18, VERIFIED retail bytes s60 dump).
const SLENDER: (f32, f32, f32) = (0.05, 0.30, 0.18);
/// Chest slider at 0 / 100 = this many extra 'body gender female' deltas (negative = flatter). GUESSED.
const CHEST_RANGE: f32 = 2.0; // 15700 LOOKED: 1.2 (max 6.5 cm) was subtle

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FEM157").map_or(true, |v| v.trim() != "0"))
}

/// The Gender row exists (switch on + SR2 install present).
pub(crate) fn available() -> bool {
    on() && crate::sr2_wear::enabled()
}

pub(crate) fn is_female(look: &PlayerLook) -> bool {
    available() && look.get(GENDER).unwrap_or(0.0) >= 0.5
}

/// BODY page: SR2 sliders only for the female body, SR1 sliders only for the male one.
pub(crate) fn show_slider(name: &str, female: bool) -> bool {
    name.to_ascii_lowercase().starts_with("sr2 ") == female
}

/// Catalog: the female sliders appended to the SR1 'Body' morph set (no SR1 morph keys -> no effect on pc_body).
pub(crate) fn add_sliders(c: &mut CreatorCatalog) {
    male159(c); // body159: male BODY page Muscles / Body Fat / Chest
    if !available() { return; }
    let Some(set) = c.sets.iter().position(|s| s.name.eq_ignore_ascii_case("Body")) else {
        log::warn!("fem157: SR1 creator has no 'Body' set, no female sliders");
        return;
    };
    let rows = [
        (GENDER, "Gender", 0.0, SliderKind::Hidden),
        (SHAPE, "Body Shape", SLENDER.0 * 2.0, SliderKind::Basic),
        (FAT, "Body Fat", SLENDER.1, SliderKind::Basic),
        (MUSCLE, "Muscles", SLENDER.2, SliderKind::Basic),
        (CHEST, "Chest", 0.5, SliderKind::Basic),
    ];
    for (name, display, initial, kind) in rows {
        if c.morphs.iter().any(|m| m.name.eq_ignore_ascii_case(name)) { continue; }
        c.sets[set].morphs.push(c.morphs.len());
        c.morphs.push(MorphDefinition { name: name.into(), display: display.into(), category: "Body".into(), initial, kind, keys: Vec::new() });
    }
    log::info!("fem157: female sliders added to the creator BODY page");
}

/// body159 male Chest slider (no SR1 morph key: drives sr_character CHEST159 through chest159_weights).
pub(crate) const CHEST159: &str = "body159 chest";
/// body159: Chest 0 / 100 = this many extra SR1 'muscle' deltas on the chest (negative = flatter). GUESSED.
const CHEST159_RANGE: f32 = 2.0;

/// body159 (#288): the SR1 male body has retail Muscle + Fat (player_creation.xtbl Body set, VERIFIED; pc_body morph = muscle,
/// fat only) -> same labels as the female page (Muscles / Body Fat, GUESSED wording) + a male Chest slider (NOT retail).
fn male159(c: &mut CreatorCatalog) {
    if !body159_on() { return; }
    let Some(set) = c.sets.iter().position(|s| s.name.eq_ignore_ascii_case("Body")) else { return };
    for &m in &c.sets[set].morphs.clone() {
        let d = match c.morphs[m].name.to_ascii_lowercase().as_str() { "fat" => "Body Fat", "muscle" => "Muscles", _ => continue };
        c.morphs[m].display = d.into();
    }
    if c.morphs.iter().any(|m| m.name.eq_ignore_ascii_case(CHEST159)) { return; }
    c.sets[set].morphs.push(c.morphs.len());
    c.morphs.push(MorphDefinition { name: CHEST159.into(), display: "Chest".into(), category: "Body".into(), initial: 0.5, kind: SliderKind::Basic, keys: Vec::new() });
}

/// body159: the male Chest slider as an sr_character pseudo morph weight (none at 50 = the old mesh).
pub(crate) fn chest159_weights(look: &PlayerLook, w: &mut Vec<(u32, f32)>) {
    if !body159_on() || is_female(look) { return; }
    let v = look.get(CHEST159).unwrap_or(0.5).clamp(0.0, 1.0);
    let amt = (v - 0.5) * 2.0 * CHEST159_RANGE;
    if amt.abs() > 1e-3 { w.push((sr_character::assemble::morph_hash(sr_character::assemble::CHEST159), amt)); }
}

/// Female BODY page camera: (target drop below the head in m, distance factor). GUESSED framing head..hips;
/// STILWATER_FEM157_CAM="drop,zoom".
pub(crate) fn body_cam() -> (f32, f32) {
    std::env::var("STILWATER_FEM157_CAM").ok().and_then(|s| {
        let mut it = s.split(',').filter_map(|x| x.trim().parse::<f32>().ok());
        Some((it.next()?, it.next()?))
    }).unwrap_or((0.34, 1.9)) // 15701 LOOKED: 0.45/1.7 cut the head off
}

/// sr2 sliders of a look (kept when a SR1 preset is applied).
pub(crate) fn keep(sliders: &std::collections::BTreeMap<String, f32>) -> Vec<(String, f32)> {
    sliders.iter().filter(|(k, _)| k.to_ascii_lowercase().starts_with("sr2 ")).map(|(k, v)| (k.clone(), *v)).collect()
}

/// The SR2 look that replaces the SR1 body, None = SR1 male body.
pub(crate) fn sr2_look_of(look: &PlayerLook) -> Option<Sr2Look> {
    let mut look = look.clone();
    if let Some(qa) = std::env::var("STILWATER_FEM157_QA").ok().filter(|s| !s.trim().is_empty()) {
        // inline k=v;k=v, or a look file (like --creator-look)
        let text = if qa.contains('=') { qa } else { std::fs::read_to_string(qa.trim()).unwrap_or_default() };
        let _ = look.apply_text(&text, None);
    }
    if !is_female(&look) { return None; }
    let race = match look.race() { Race::White => "white", Race::Black => "black", Race::Hispanic => "hispanic", Race::Asian => "asian" };
    let g = |n: &str, d: f32| look.get(n).unwrap_or(d).clamp(0.0, 1.0);
    let sliders = vec![
        ("body gender".to_string(), g(SHAPE, SLENDER.0 * 2.0) * 0.5),
        ("body fat".to_string(), g(FAT, SLENDER.1)),
        ("body muscle".to_string(), g(MUSCLE, SLENDER.2)),
        (CHEST.to_string(), g(CHEST, 0.5)),
    ];
    let mut l = Sr2Look { preset: format!("female_{race}"), sliders, ..Default::default() };
    crate::head158::apply(&look, &mut l); // head158: SR1 HEAD / EYES / HAIR / SKIN pages -> her face, hair, skin, eyes
    l.clothes.extend(crate::wear158::sr1_entries(&look)); // wear158: SR1 store / wardrobe clothes (mapped to SR2 items on the loader thread)
    Some(l)
}

fn chest_amount_of(l: &Sr2Look) -> f32 {
    let v = l.sliders.iter().find(|(k, _)| k == CHEST).map_or(0.5, |x| x.1);
    (v - 0.5) * 2.0 * CHEST_RANGE
}

// ---------------------------------------------------------------- chest morph (loader thread)

thread_local! {
    static CHEST_AMT: Cell<f32> = const { Cell::new(0.0) };
    /// (band centre y, band half width, front sign of z) measured on cmbod_human of the current build.
    static BAND: Cell<Option<(f32, f32, f32)>> = const { Cell::new(None) };
}

fn band_fracs() -> (f32, f32) {
    std::env::var("STILWATER_FEM157_BAND").ok().and_then(|s| {
        let mut it = s.split(',').filter_map(|x| x.trim().parse::<f32>().ok());
        Some((it.next()?, it.next()?))
    }).unwrap_or((0.73, 0.10))
}

fn band(y: f32, yc: f32, hw: f32) -> f32 {
    let t = (1.0 - (y - yc).abs() / hw.max(1e-4)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A fem157 build with a chest change runs on this thread (cheap check before chest_mesh).
pub(crate) fn chest_active() -> bool {
    CHEST_AMT.with(|c| c.get()).abs() >= 1e-3
}

/// Called by sr2_wear::build_mesh after the normal morphs (pos / nrm = morphed, base = bind positions).
/// Does nothing unless a fem157 build set a chest amount on this thread.
pub(crate) fn chest_mesh(mname: &str, mo: &sr_formats::sr2_morph::Sr2Morph, base: &[[f32; 3]], pos: &mut [[f32; 3]], nrm: &mut [[f32; 3]]) {
    let amt = CHEST_AMT.with(|c| c.get());
    if amt.abs() < 1e-3 || base.len() != pos.len() || nrm.len() != pos.len() { return; }
    let n = pos.len();
    let mut dp = vec![[0.0f32; 3]; n];
    let mut dn = vec![[0.0f32; 3]; n];
    if mo.apply(sr_formats::sr2_charmesh::sr2_name_crc("body gender female"), 1.0, &mut dp, Some(&mut dn)) == 0 { return; }
    let len = |d: [f32; 3]| (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    if mname.eq_ignore_ascii_case("cmbod_human") {
        let (lo, hi) = base.iter().fold((f32::MAX, f32::MIN), |a, p| (a.0.min(p[1]), a.1.max(p[1])));
        let h = (hi - lo).max(0.1);
        let (fc, fw) = band_fracs();
        let (yc, hw) = (lo + fc * h, fw * h);
        let s: f32 = (0..n).map(|i| band(base[i][1], yc, hw) * dp[i][2] * len(dp[i])).sum();
        let sign = if s >= 0.0 { 1.0 } else { -1.0 };
        BAND.with(|b| b.set(Some((yc, hw, sign))));
        log::info!("fem157 chest: body y {lo:.3}..{hi:.3} band {yc:.3} +- {hw:.3}, front z sign {sign}, amount {amt:.2}");
    }
    let Some((yc, hw, sign)) = BAND.with(|b| b.get()) else { return };
    let mut moved = 0;
    let mut maxd = 0.0f32;
    for i in 0..n {
        let d = dp[i];
        let l = len(d);
        if l < 1e-5 { continue; }
        let fwd = (d[2] * sign / l).clamp(0.0, 1.0);
        let m = band(base[i][1], yc, hw) * fwd * fwd;
        if m < 1e-3 { continue; }
        for k in 0..3 {
            pos[i][k] += amt * m * d[k];
            nrm[i][k] += amt * m * dn[i][k];
        }
        maxd = maxd.max(amt.abs() * m * l);
        moved += 1;
    }
    log::info!("fem157 chest: {mname}: {moved} of {n} vertices moved, max {maxd:.3}");
}

// ---------------------------------------------------------------- the drawn body

enum Msg {
    Rig(Box<sr_anim::Rig>),
    Idle159(Option<Box<sr_anim::sr2_pose::Sr2Clip>>), // body159: retail SR2 female stand clip
    Body(Option<Box<crate::sr2_peds::CpuBody>>, Sr2Look),
}

/// The SR2 female body of the SR1 player (owned by entities::Entities).
#[derive(Default)]
pub(crate) struct Fem157 {
    rx: Option<Receiver<Msg>>,
    tx: Option<Sender<Sr2Look>>,
    rig2: Option<Box<sr_anim::Rig>>,
    body: Option<crate::sr2_peds::GpuBody>,
    want: Option<Sr2Look>,
    /// (SR1 rig bone count, SR2 bone -> SR1 bone)
    map: Option<(usize, Vec<Option<usize>>)>,
    pals: Vec<Vec<Mat4>>,
    live: bool,
    pending: bool,
    logged: bool,
    qa_checked: bool,
    arms158: Vec<Arm158>, // arm158: SR2 arm chains (left, right)
    res158: [glam::Vec3; 2], // arm158: drawn SR2 hand - SR1 hand (rig space) after the arm IK, (left, right)
    pals_cs158: Vec<Vec<Mat4>>, // arm158: cutscene player palette
    res_cs158: [glam::Vec3; 2], // arm158: res158 of the cutscene pose
    log_t158: f32, // arm158: STILWATER_ARM158_LOG throttle
    idle159: Option<Box<sr_anim::sr2_pose::Sr2Clip>>, // body159: retail PFL1 'stand' clip on the SR2 rig
    idle_t159: f32, // body159: stand clip time (s)
    idle_w159: f32, // body159: stand blend weight 0..1
    ground_w159: f32, // body159: foot/ground correction weight 0..1 (0 in a vehicle)
    busy159: bool, // body159: a pose override (combat, bike, grab, death...) happened this frame
    held159: Cell<bool>, // body159: grip158 was asked this frame (an item is in her hand)
    held_prev159: bool, // body159: held159 of the previous frame
    feet159: Option<[(usize, usize); 2]>, // body159: (SR1 foot, SR2 foot) L, R
    log_t159: f32, // body159: STILWATER_BODY159_LOG throttle
    last_e159: f32, // body159: last foot/ground shift (m), for the log
    corr159: Vec<glam::Quat>, // body159: per SR2 bone arm bind correction
    hand170: Cell<[bool; 2]>, // vis170 HOLDIK170: grip158 asked for this hand (L, R) since the last gameplay skin
    hand_prev170: [bool; 2], // vis170 HOLDIK170: hand170 of the previous skin
    hold_w170: [f32; 2], // vis170 HOLDIK170: per arm item-hold IK weight 0..1 (ramped)
}

impl Fem157 {
    /// New look (None = SR1 male body). Rebuilds on the loader thread; the old body stays drawn meanwhile.
    pub(crate) fn set(&mut self, look: Option<Sr2Look>) {
        if self.want == look { return; }
        self.want = look.clone();
        let Some(l) = look else {
            self.pending = false;
            self.live = false;
            log::info!("fem157: SR1 male body");
            return;
        };
        if self.rx.is_none() {
            let (tx, rx) = channel();
            let (tl, rl) = channel::<Sr2Look>();
            self.rx = Some(rx);
            self.tx = Some(tl);
            let _ = std::thread::Builder::new().name("fem157".into()).spawn(move || {
                let Some(rig) = crate::sr2_peds::load_rig2() else { log::warn!("fem157: no SR2 rig"); return };
                let idle159 = if body159_on() { load_idle159(&rig) } else { None }; // body159
                if tx.send(Msg::Rig(Box::new(rig))).is_err() { return; }
                if tx.send(Msg::Idle159(idle159.map(Box::new))).is_err() { return; } // body159
                while let Ok(mut l) = rl.recv() {
                    while let Ok(n) = rl.try_recv() { l = n; } // newest look only
                    let t0 = std::time::Instant::now();
                    CHEST_AMT.with(|c| c.set(chest_amount_of(&l)));
                    BAND.with(|b| b.set(None));
                    let b = crate::sr2_player::build_body(&crate::wear158::resolve(&l)).map(Box::new); // wear158: SR1 clothes -> SR2 female items
                    CHEST_AMT.with(|c| c.set(0.0));
                    log::info!("fem157: built {} {:?} in {:.0} ms ({})", l.preset, l.sliders, t0.elapsed().as_secs_f32() * 1000.0, if b.is_some() { "ok" } else { "FAILED" });
                    if tx.send(Msg::Body(b, l)).is_err() { return; }
                }
            });
        }
        if let Some(t) = &self.tx { let _ = t.send(l); self.pending = true; }
    }

    /// A requested body is still being built.
    pub(crate) fn pending(&self) -> bool {
        self.pending && self.want.is_some()
    }

    /// Take finished bodies (upload on the main thread).
    pub(crate) fn receive(&mut self, renderer: &mut sr_render::Renderer) {
        if !self.qa_checked {
            // QA (bots, --mission): STILWATER_FEM157_QA also works when no creator look is ever loaded
            self.qa_checked = true;
            if self.want.is_none() && std::env::var("STILWATER_FEM157_QA").is_ok_and(|s| !s.trim().is_empty()) {
                self.set(sr2_look_of(&PlayerLook::default()));
            }
        }
        let Some(rx) = self.rx.as_ref() else { return };
        while let Ok(m) = rx.try_recv() {
            match m {
                Msg::Rig(r) => { self.rig2 = Some(r); self.map = None; }
                Msg::Idle159(c) => { self.idle159 = c; } // body159
                Msg::Body(b, l) => {
                    if self.want.as_ref() == Some(&l) { self.pending = false; }
                    if let Some(g) = b.and_then(|b| crate::sr2_peds::upload_body(renderer, *b)) {
                        self.pals = g.lods[0].iter().map(|p| vec![Mat4::IDENTITY; p.slots.len()]).collect();
                        log::info!("fem157: female player body uploaded ({} parts)", self.pals.len());
                        self.body = Some(g);
                    }
                }
            }
        }
    }

    /// Pose the SR2 body from this frame's final SR1 mesh palette (call after every pose override).
    pub(crate) fn pose(&mut self, rig1: &sr_anim::Rig, pal1: &[Mat4]) {
        self.live = false;
        let Some(skin) = self.skin158(rig1, pal1, true) else { return }; // arm158: retarget (+ arm IK) shared with the cutscene body
        let Some(body) = self.body.as_ref() else { return };
        for (p, pal) in body.lods[0].iter().zip(self.pals.iter_mut()) {
            pal.clear();
            pal.extend(p.slots.iter().map(|&b| skin.get(b as usize).copied().unwrap_or(Mat4::IDENTITY)));
        }
        self.live = true;
        if !self.logged { self.logged = true; log::info!("fem157: drawing the SR2 female body on the SR1 player"); }
    }

    /// Instances of the female body; false = draw the SR1 body.
    pub(crate) fn push<'a>(&'a self, transform: Mat4, out: &mut Vec<sr_render::EntityInstance<'a>>) -> bool {
        if !self.live { return false; }
        let Some(body) = self.body.as_ref() else { return false };
        for (p, pal) in body.lods[0].iter().zip(&self.pals) {
            out.push(sr_render::EntityInstance { model: &p.model, transform, palette: Some(pal), paint: [1.0; 3] });
        }
        true
    }
}

// ---------------------------------------------------------------- arm158: hands on the SR1 grip + cutscene body

/// arm158 (USER s158 "whether guns sit slightly off in her hands" + cutscenes): STILWATER_ARM158 (default ON, =0 = fem157:
/// plain retarget, her SR2 hands end where her SR2 arm bones put them while the weapon / cutscene items sit at the SR1 hand;
/// cutscenes drew the SR1 male body for the player actor).
/// ON: after the retarget both SR2 arms get a 2-bone IK (UpperArmTwist1 -> ForeTwist -> Hand, the chain bike55 RIDERIK55 /
/// finish86d use on the SR2 rig) so the SR2 hand = the SR1 hand (position + rotation): every SR1 grip (weapons, rifle
/// support hand, melee, thrown, steering wheel, cutscene items) lands in her hand. Out of reach (straight arm, her arms are
/// shorter) the arm stays straight and the held weapon moves by the left-over (res158, one frame old: GUESSED fine).
pub(crate) fn arm158_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ARM158").map_or(true, |v| v.trim() != "0"))
}

/// arm158: SR1 arm angle from straight down (deg) where the arm IK starts / is full. GUESSED (30, 55).
fn ang158() -> (f32, f32) {
    static A: std::sync::OnceLock<(f32, f32)> = std::sync::OnceLock::new();
    *A.get_or_init(|| std::env::var("STILWATER_ARM158_ANG").ok().and_then(|s| {
        let v: Vec<f32> = s.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        (v.len() == 2).then(|| (v[0], v[1]))
    }).unwrap_or((30.0, 55.0)))
}

/// vis170 #294 (female gun ~15 cm off her hand, WRIST169 did not change it): STILWATER_HOLDIK170 (default ON, =0 = c169_1): the arm that
/// holds an item gets the full arm IK onto the SR1 grip even when it hangs (main169 17001 LOOKED: ARM158_ANG=0,5 puts the glock in her
/// fist stand/walk/run), ramped in/out over ~8 frames (GUESSED). The empty arm keeps the 30/55 deg rule (no elbow flare).
pub(crate) fn holdik170_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_HOLDIK170").map_or(true, |v| v.trim() != "0"))
}

/// main169 #294 (female gun ~15 cm off her hand in the lowered stand): STILWATER_WRIST169 (default ON, =0 = c168_1): with a hanging
/// arm (no arm IK) her right/left hand takes the SR1 hand rotation while she holds an item, so the item (moved onto her hand by res158)
/// sits in her grip like in the male hand. Elbow/shoulder unchanged (full IK on a hanging arm flared the elbow, 14310).
pub(crate) fn wrist169_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_WRIST169").map_or(true, |v| v.trim() != "0"))
}

fn arm158_log() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ARM158_LOG").is_ok_and(|v| v.trim() == "1"))
}

/// One arm: SR2 shoulder / elbow / hand bones, the SR1 bones of the same names, SR2 subtrees (bone itself included).
pub(crate) struct Arm158 {
    a: usize,
    b: usize,
    c: usize,
    a1: usize,
    b1: usize,
    c1: usize,
    sub_a: Vec<usize>,
    sub_b: Vec<usize>,
    sub_c: Vec<usize>,
}

fn subtree158(rig: &sr_anim::Rig, root: usize) -> Vec<usize> {
    (0..rig.bones.len())
        .filter(|&i| {
            let mut k = Some(i);
            for _ in 0..rig.bones.len() {
                match k {
                    Some(x) if x == root => return true,
                    Some(x) => k = rig.bones.get(x).and_then(|b| b.parent),
                    None => return false,
                }
            }
            false
        })
        .collect()
}

fn arms158(rig1: &sr_anim::Rig, rig2: &sr_anim::Rig) -> Vec<Arm158> {
    let mut out = Vec::new();
    for p in ["L-", "R-"] {
        let f = |r: &sr_anim::Rig, n: &str| r.find(&format!("{p}{n}"));
        let (Some(a), Some(b), Some(c), Some(a1), Some(b1), Some(c1)) =
            (f(rig2, "UpperArmTwist1"), f(rig2, "ForeTwist"), f(rig2, "Hand"), f(rig1, "UpperArmTwist1"), f(rig1, "ForeTwist"), f(rig1, "Hand"))
        else {
            log::warn!("arm158: {p} arm chain not found on both rigs, no arm IK");
            return Vec::new();
        };
        out.push(Arm158 { a, b, c, a1, b1, c1, sub_a: subtree158(rig2, a), sub_b: subtree158(rig2, b), sub_c: subtree158(rig2, c) });
    }
    log::info!("arm158: arm chains {:?}", out.iter().map(|x| (x.a, x.b, x.c, x.sub_a.len(), x.sub_b.len(), x.sub_c.len())).collect::<Vec<_>>());
    out
}

/// sr2_peds::retarget (same maths, rig-space rot / pos kept) + the arm IK. `res` = drawn hand - SR1 hand per arm.
/// Returns (skin, old hand offsets before the IK) for the log.
#[allow(clippy::too_many_arguments)]
fn retarget158(rig1: &sr_anim::Rig, pal1: &[Mat4], rig2: &sr_anim::Rig, map: &[Option<usize>], mirror2: bool, arms: &[Arm158], ik: bool, res: &mut [glam::Vec3; 2], b159: Option<&mut B159>, wrist: bool, hold170: [f32; 2]) -> (Vec<Mat4>, [glam::Vec3; 2]) { // main169: + wrist, vis170: + hold170
    use glam::{Quat, Vec3};
    let s = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
    let g1: Vec<(Quat, Vec3)> = pal1
        .iter()
        .zip(&rig1.bones)
        .map(|(p, b)| {
            let g = s * *p * s * Mat4::from_translation(-b.inv_bind_translation);
            let (_, r, t) = g.to_scale_rotation_translation();
            (r, t)
        })
        .collect();
    let n = rig2.bones.len();
    let mut rot = vec![Quat::IDENTITY; n];
    let mut pos = vec![Vec3::ZERO; n];
    let mut done = vec![false; n];
    let corr159: Vec<Quat> = b159.as_ref().map(|b| b.corr.clone()).unwrap_or_default(); // body159: arm bind correction
    for _ in 0..4 {
        let mut all = true;
        for i in 0..n {
            if done[i] { continue; }
            let b = &rig2.bones[i];
            let m = map.get(i).copied().flatten().and_then(|j| g1.get(j).copied()).map(|(r, t)| (corr159.get(i).map_or(r, |c| r * *c), t)); // body159
            match b.parent {
                None => {
                    let (r, t) = m.unwrap_or((Quat::IDENTITY, -b.inv_bind_translation));
                    rot[i] = r;
                    pos[i] = t;
                    done[i] = true;
                }
                Some(p) if p < n && done[p] => {
                    let root_child = rig2.bones[p].parent.is_none();
                    rot[i] = m.map_or(rot[p], |x| x.0);
                    pos[i] = match m {
                        Some((_, t)) if root_child => t,
                        _ => pos[p] + rot[p] * b.local_offset,
                    };
                    done[i] = true;
                }
                Some(p) if p >= n => { done[i] = true; }
                _ => all = false,
            }
        }
        if all { break; }
    }
    if let Some(b) = b159 { body159_apply(rig1, &g1, rig2, &mut rot, &mut pos, b); } // body159: feet on the ground + female stand
    let mut before = [Vec3::ZERO; 2];
    for (k, arm) in arms.iter().enumerate().take(2) {
        let (Some(&(hr, t)), Some(&(_, p1a)), Some(&(_, p1b))) = (g1.get(arm.c1), g1.get(arm.a1), g1.get(arm.b1)) else { continue };
        before[k] = pos[arm.c] - t;
        res[k] = before[k];
        if !ik { continue; }
        let (pa, pb, pc) = (pos[arm.a], pos[arm.b], pos[arm.c]);
        // 14310 LOOKED: full IK on a hanging arm (SR2 hand 10 cm lower / 11 cm ahead of the SR1 hand) flares the elbow out.
        // Weight by the SR1 arm's angle from straight down: hanging (< 30 deg) = her own arm, the item follows her hand
        // (res); raised (aim, wheel, > 55 deg) = full IK onto the SR1 grip. GUESSED angles, STILWATER_ARM158_ANG="lo,hi".
        let w = if crate::grab36::pose159() { 1.0 } else { // grab159 #291: grab / human-shield clip = hands on the SR1 grab contact (a hanging SR1 arm in a grab clip still grips the hostage)
            let d = (t - p1a).normalize_or_zero();
            let ang = (-d.y).clamp(-1.0, 1.0).acos().to_degrees();
            let (lo, hi) = ang158();
            let x = ((ang - lo) / (hi - lo).max(1.0)).clamp(0.0, 1.0);
            x * x * (3.0 - 2.0 * x)
        };
        let w = w.max(hold170.get(k).copied().unwrap_or(0.0)); // vis170 HOLDIK170: the arm holding an item = full IK
        if w < 1e-3 {
            if wrist { // main169 #294 WRIST169: hanging arm = her own arm, but while an item is held her hand takes the SR1 hand rotation
                // (the item follows her hand only by the translation res158, so a wrist rotated differently put the grip ~15 cm off her fingers)
                let qh = (hr * rot[arm.c].inverse()).normalize();
                let ph = pos[arm.c];
                turn(&mut rot, &mut pos, &arm.sub_c, qh, ph);
            }
            continue;
        }
        let t = pc + (t - pc) * w;
        let (la, lb) = ((pb - pa).length(), (pc - pb).length());
        if la < 1e-3 || lb < 1e-3 { continue; }
        let d = (t - pa).length().clamp((la - lb).abs() + 1e-3, la + lb - 1e-3);
        let (u, v) = ((pa - pb) / la, (pc - pb) / lb);
        let cur = u.dot(v).clamp(-1.0, 1.0).acos();
        let want = ((la * la + lb * lb - d * d) / (2.0 * la * lb)).clamp(-1.0, 1.0).acos();
        let mut axis = u.cross(v);
        if axis.length() < 1e-4 {
            axis = (p1a - p1b).cross(t - p1b); // straight SR2 arm: bend the way the SR1 arm bends
        }
        fn turn(rot: &mut [Quat], pos: &mut [Vec3], sub: &[usize], q: Quat, pivot: Vec3) {
            for &i in sub {
                rot[i] = (q * rot[i]).normalize();
                pos[i] = pivot + q * (pos[i] - pivot);
            }
        }
        if axis.length() > 1e-6 { turn(&mut rot, &mut pos, &arm.sub_b, Quat::from_axis_angle(axis.normalize(), want - cur), pb); }
        let pc2 = pos[arm.c];
        let (from, to) = ((pc2 - pa).normalize_or_zero(), (t - pa).normalize_or_zero());
        if from.length() > 0.5 && to.length() > 0.5 { turn(&mut rot, &mut pos, &arm.sub_a, Quat::from_rotation_arc(from, to), pa); }
        let qh = (hr * rot[arm.c].inverse()).normalize();
        let ph = pos[arm.c];
        turn(&mut rot, &mut pos, &arm.sub_c, qh, ph);
        res[k] = pos[arm.c] - g1[arm.c1].1;
    }
    let skin = (0..n)
        .map(|i| {
            let k = Mat4::from_rotation_translation(rot[i], pos[i]) * Mat4::from_translation(rig2.bones[i].inv_bind_translation);
            if mirror2 { s * k * s } else { k }
        })
        .collect();
    (skin, before)
}

impl Fem157 {
    /// SR2 skin palette of an SR1 palette (None = no female body). `gameplay` = the player (keeps res158 + log).
    fn skin158(&mut self, rig1: &sr_anim::Rig, pal1: &[Mat4], gameplay: bool) -> Option<Vec<Mat4>> {
        if self.want.is_none() || pal1.len() != rig1.bones.len() || pal1.is_empty() || self.body.is_none() { return None; }
        let rig2 = self.rig2.as_deref()?;
        if self.map.as_ref().is_none_or(|m| m.0 != rig1.bones.len()) {
            let m = crate::sr2_peds::bone_map(rig2, rig1);
            log::info!("fem157: SR1 rig {} bones -> SR2 {} bones, {} matched", rig1.bones.len(), rig2.bones.len(), m.iter().filter(|x| x.is_some()).count());
            self.map = Some((rig1.bones.len(), m));
            self.arms158 = arms158(rig1, rig2);
            self.feet159 = feet159(rig1, rig2, &m159_of(&self.map)); // body159
            self.corr159 = corr159(rig1, rig2, &m159_of(&self.map)); // body159
        }
        let (_, map) = self.map.as_ref()?;
        if !arm158_on() && !arm158_log() && !body159_on() { // body159: its feet / idle live in retarget158
            return Some(crate::sr2_peds::retarget(rig1, pal1, rig2, map, crate::sr2_peds::mirror()));
        }
        let mut res = [glam::Vec3::ZERO; 2];
        let mut b159 = B159::default(); // body159
        if body159_on() {
            b159.feet = self.feet159;
            b159.corr = self.corr159.clone();
            b159.ground = if gameplay { self.ground_w159 } else { 1.0 };
            if gameplay && self.idle_w159 > 1e-3 && let Some(c) = self.idle159.as_deref() {
                let g = sr_anim::sr2_pose::global_from_local(rig2, &c.sample_local_trs(rig2, self.idle_t159));
                b159.idle = g.iter().map(|m| { let (_, r, t) = m.to_scale_rotation_translation(); (r, t) }).collect();
                b159.idle_w = self.idle_w159;
            }
        }
        let wrist = gameplay && arm158_on() && wrist169_on() && (self.held159.get() || self.held_prev159); // main169 #294
        let mut hold170 = [0.0f32; 2]; // vis170 HOLDIK170
        if gameplay {
            let h = self.hand170.replace([false; 2]);
            for k in 0..2 {
                let on = holdik170_on() && !crate::grab36::pose159() && (h[k] || self.hand_prev170[k]);
                let w = self.hold_w170[k] + if on { 0.125 } else { -0.125 }; // GUESSED ~8 frames in / out
                self.hold_w170[k] = w.clamp(0.0, 1.0);
            }
            self.hand_prev170 = h;
            hold170 = self.hold_w170;
        }
        let (skin, before) = retarget158(rig1, pal1, rig2, map, crate::sr2_peds::mirror(), &self.arms158, arm158_on(), &mut res, body159_on().then_some(&mut b159), wrist, hold170);
        if gameplay && body159_on() { // body159
            self.last_e159 = b159.out_e;
            if body159_log() {
                self.log_t159 += 1.0;
                if self.log_t159 >= 20.0 {
                    self.log_t159 = 0.0;
                    let h = b159.out_h;
                    log::info!("body159 feet: shift {:+.3} m (ground w {:.2}) | foot above rest SR1 L {:+.3} R {:+.3}, SR2 before L {:+.3} R {:+.3} | idle w {:.2} t {:.2}",
                        b159.out_e, b159.ground, h[0], h[2], h[1], h[3], self.idle_w159, self.idle_t159);
                }
            }
        }
        if !gameplay { self.res_cs158 = res; }
        if gameplay {
            self.res158 = if arm158_on() { res } else { [glam::Vec3::ZERO; 2] };
            if arm158_log() {
                self.log_t158 += 1.0;
                if self.log_t158 >= 30.0 {
                    self.log_t158 = 0.0;
                    log::info!("arm158 grip: SR2 hand - SR1 hand before IK: L {:.3} m {:.3?} R {:.3} m {:.3?} | after IK (on {}): L {:.3} R {:.3}",
                        before[0].length(), before[0], before[1].length(), before[1], arm158_on(), res[0].length(), res[1].length());
                }
            }
            if crate::grab36::pose159() && std::env::var("STILWATER_GRAB159_LOG").is_ok_and(|v| v.trim() == "1") { // grab159 diag
                self.log_t158 += 1.0;
                if self.log_t158 >= 10.0 {
                    self.log_t158 = 0.0;
                    log::info!("grab159 hands: SR2 hand - SR1 hand before IK L {:.3} R {:.3} | after IK L {:.3} {:.3?} R {:.3} {:.3?}", before[0].length(), before[1].length(), res[0].length(), res[0], res[1].length(), res[1]);
                }
            }
        }
        Some(skin)
    }

    /// body159: per frame context from entities::update (before any pose override): `idle` = the player stands still on
    /// the ground (or the creator preview), `ground` = feet on the ground (not seated in a vehicle).
    pub(crate) fn ctx159(&mut self, idle: bool, ground: bool, dt: f32) {
        if !body159_on() { return; }
        let held = self.held159.replace(false);
        let armed = held || self.held_prev159;
        self.held_prev159 = held;
        let want = idle && !self.busy159 && !armed && self.idle159.is_some() && idle159_on();
        self.busy159 = false;
        let w = self.idle_w159;
        self.idle_w159 = if want { (w + dt / 0.35).min(1.0) } else { (w - dt / 0.2).max(0.0) }; // GUESSED blend times
        if let Some(c) = self.idle159.as_deref() {
            if self.idle_w159 > 0.0 { self.idle_t159 = (self.idle_t159 + dt).rem_euclid(c.duration().max(1e-3)); } else { self.idle_t159 = 0.0; }
        }
        let g = if ground { 1.0 } else { 0.0 };
        self.ground_w159 += (g - self.ground_w159).clamp(-dt / 0.3, dt / 0.3);
        if body159_log() && self.log_t159 == 0.0 { log::info!("body159 ctx: idle {idle} busy/armed {} want {want} w {:.2} ground {:.2}", armed, self.idle_w159, self.ground_w159); }
    }

    /// body159: a pose override (combat / bike / grab / death / car) replaced this frame's pose -> no stand blend.
    pub(crate) fn busy159(&mut self) { self.busy159 = true; }

    /// arm158: world offset that moves an item held at the SR1 hand onto her drawn hand (zero for the male / switch off).
    pub(crate) fn grip158(&self, left: bool, model: Mat4) -> glam::Vec3 {
        self.held159.set(true); // body159: an item is in her hand -> no stand blend
        { let mut h = self.hand170.get(); h[if left { 0 } else { 1 }] = true; self.hand170.set(h); } // vis170 HOLDIK170
        if !self.live || !arm158_on() { return glam::Vec3::ZERO; }
        let r = self.res158[if left { 0 } else { 1 }];
        if !r.is_finite() || r.length() > 0.5 { return glam::Vec3::ZERO; }
        let flip = crate::sr2_peds::mirror() && !{ static N: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *N.get_or_init(|| std::env::var("STILWATER_GRIP169_NOFLIP").is_ok_and(|v| v.trim() == "1")) }; // main169 QA (#294 sign test)
        let r = if flip { glam::Vec3::new(-r.x, r.y, r.z) } else { r };
        model.transform_vector3(r)
    }

    /// arm158: rig-space offset (mirrored like the skin) from the SR1 hand to her drawn hand in the cutscene pose.
    pub(crate) fn grip_cs158(&self, left: bool) -> glam::Vec3 {
        let r = self.res_cs158[if left { 0 } else { 1 }];
        if !r.is_finite() || r.length() > 0.5 { return glam::Vec3::ZERO; }
        if crate::sr2_peds::mirror() { glam::Vec3::new(-r.x, r.y, r.z) } else { r }
    }

    /// arm158: the cutscene player actor (SR1 palette `pal1` of the player rig) as her body; false = draw the SR1 body.
    pub(crate) fn pose_cs(&mut self, rig1: &sr_anim::Rig, pal1: &[Mat4]) -> bool {
        if !arm158_on() { return false; }
        let Some(skin) = self.skin158(rig1, pal1, false) else { return false };
        let Some(body) = self.body.as_ref() else { return false };
        self.pals_cs158.resize(body.lods[0].len(), Vec::new());
        for (p, pal) in body.lods[0].iter().zip(self.pals_cs158.iter_mut()) {
            pal.clear();
            pal.extend(p.slots.iter().map(|&b| skin.get(b as usize).copied().unwrap_or(Mat4::IDENTITY)));
        }
        true
    }

    /// arm158: instances of the cutscene pose (after pose_cs returned true this frame).
    pub(crate) fn push_cs<'a>(&'a self, transform: Mat4, out: &mut Vec<sr_render::EntityInstance<'a>>) {
        let Some(body) = self.body.as_ref() else { return };
        for (p, pal) in body.lods[0].iter().zip(&self.pals_cs158) {
            out.push(sr_render::EntityInstance { model: &p.model, transform, palette: Some(pal), paint: [1.0; 3] });
        }
    }
}

// ---------------------------------------------------------------- body159: feet on the ground + female stand idle

/// body159 (USER s158 #289 'idle stance looks almost spooky', #290 'feet sink into the ground'): STILWATER_BODY159 (default ON,
/// =0 = arm158/c158_1 behaviour).
/// #290: the retarget put her SR2 pelvis at the SR1 pelvis position, but her SR2 legs have other lengths, so her feet ended
///   below (or above) the SR1 feet. ON: every frame the whole SR2 pose moves up/down so that her planted foot is as high above
///   its SR2 rest height as the SR1 foot is above its SR1 rest height (planted = the lower SR1 foot, soft-min 3 cm GUESSED).
///   Follows the SR1 feet on stairs / slopes; off (faded over 0.3 s) while seated in a vehicle. Cutscenes: on.
/// #289: when she stands still unarmed (and in the creator preview) her body plays the retail SR2 female stand clip
///   natively on the SR2 rig (PFL1.xtbl State 'stand' -> Animation/Filename, the same lookup the SR2 clerks use, VERIFIED
///   table), blended in over 0.35 s / out over 0.2 s (GUESSED). Walking, combat, vehicles, cutscenes keep the SR1 retarget.
///   STILWATER_BODY159_IDLE=<clip> overrides the clip, STILWATER_BODY159_IDLE=0 = no stand clip (feet fix only).
/// QA: STILWATER_BODY159_LOG=1 (bind heights once, foot shift + idle weight every 20 poses).
pub(crate) fn body159_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BODY159").map_or(true, |v| v.trim() != "0"))
}

fn idle159_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BODY159_IDLE").map_or(true, |v| v.trim() != "0"))
}

fn body159_log() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BODY159_LOG").is_ok_and(|v| v.trim() == "1"))
}

/// body159: per-call data for retarget158.
#[derive(Default)]
struct B159 {
    feet: Option<[(usize, usize); 2]>,
    ground: f32,
    idle: Vec<(glam::Quat, glam::Vec3)>,
    idle_w: f32,
    out_e: f32,
    out_h: [f32; 4],
    corr: Vec<glam::Quat>,
}

/// body159 (#289): STILWATER_BODY159_ARM = 2 (default: clavicles + arms + hands), 1 (arms + hands), 0 (off).
fn arm159() -> u8 {
    static V: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_BODY159_ARM").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(2))
}

/// body159 (#289): per SR2 bone, the rotation that turns its SR2 bind segment onto the SR1 bind segment of the same bones
/// (identity elsewhere). The plain retarget copies SR1 global rotations, i.e. 'turn from the bind pose': her SR2 bind arms
/// hang 5-8 deg further out and her forearms point ~15 deg more forward than the SR1 ones (VERIFIED bind log 14351), so every
/// SR1 pose left her arms splayed out from the body. With this the SR2 arm segments point where the SR1 ones point.
fn corr159(rig1: &sr_anim::Rig, rig2: &sr_anim::Rig, map: &[Option<usize>]) -> Vec<glam::Quat> {
    let mut c = vec![glam::Quat::IDENTITY; rig2.bones.len()];
    let lvl = arm159();
    if lvl == 0 { return c; }
    let bind = |r: &sr_anim::Rig, i: usize| -r.bones[i].inv_bind_translation;
    for p in ["L-", "R-"] {
        let mut segs: Vec<(&[&str], &str, &str)> = vec![(&["UpperArmTwist1", "UpperArmTwist2"], "UpperArmTwist1", "ForeTwist"), (&["ForeTwist", "ForeTwist1"], "ForeTwist", "Hand"), (&["Hand"], "Hand", "Finger1")];
        if lvl >= 2 { segs.insert(0, (&["Clavicle"], "Clavicle", "UpperArmTwist1")); }
        for (bones, a, b) in segs {
            let f = |r: &sr_anim::Rig, n: &str| r.find(&format!("{p}{n}"));
            let (Some(a2), Some(b2), Some(a1), Some(b1)) = (f(rig2, a), f(rig2, b), f(rig1, a), f(rig1, b)) else { continue };
            let (d2, d1) = ((bind(rig2, b2) - bind(rig2, a2)).normalize_or_zero(), (bind(rig1, b1) - bind(rig1, a1)).normalize_or_zero());
            if d2.length() < 0.5 || d1.length() < 0.5 { continue; }
            let q = glam::Quat::from_rotation_arc(d2, d1);
            for n in bones {
                if let Some(i) = f(rig2, n) && map.get(i).copied().flatten().is_some() { c[i] = q; }
            }
            if body159_log() { log::info!("body159 arm {p}{a}->{b}: bind turn {:.1} deg", d2.dot(d1).clamp(-1.0, 1.0).acos().to_degrees()); }
        }
    }
    c
}

fn m159_of(m: &Option<(usize, Vec<Option<usize>>)>) -> Vec<Option<usize>> {
    m.as_ref().map(|x| x.1.clone()).unwrap_or_default()
}

/// body159: (SR1 foot, SR2 foot) for L / R + the bind (rest) heights of the matched bones in the log.
fn feet159(rig1: &sr_anim::Rig, rig2: &sr_anim::Rig, map: &[Option<usize>]) -> Option<[(usize, usize); 2]> {
    if body159_log() {
        for (i2, m) in map.iter().enumerate() {
            let Some(i1) = *m else { continue };
            let (b1, b2) = (-rig1.bones[i1].inv_bind_translation, -rig2.bones[i2].inv_bind_translation);
            log::info!("body159 bind {:<18} SR1 {:+.3} {:+.3} {:+.3} | SR2 {:+.3} {:+.3} {:+.3}", rig2.bones[i2].name, b1.x, b1.y, b1.z, b2.x, b2.y, b2.z);
        }
    }
    let f = |n: &str| Some((rig1.find(n)?, rig2.find(n)?));
    let out = f("L-Foot").zip(f("R-Foot")).map(|(l, r)| [l, r]);
    if out.is_none() { log::warn!("body159: L-Foot / R-Foot not on both rigs, no foot fix"); }
    out
}

/// body159: retail SR2 female stand clip (PFL1 'stand'), on the SR2 rig.
fn load_idle159(rig: &sr_anim::Rig) -> Option<sr_anim::sr2_pose::Sr2Clip> {
    let inst = sr_formats::sr2_tables::Sr2Install::find_default()?;
    let over = std::env::var("STILWATER_BODY159_IDLE").ok().filter(|v| !v.trim().is_empty() && v.trim() != "1").map(|v| v.trim().to_ascii_lowercase());
    let name = over.unwrap_or_else(|| {
        for set in ["PFL1", "PFL_Life", "GFL1"] {
            let Some(b) = inst.read(&format!("{set}.xtbl")) else { continue };
            let Ok(x) = sr_formats::sr2_tables::parse_xml(&b) else { continue };
            let mut hit: Option<String> = None;
            x.walk(&mut |e, _| {
                if hit.is_none() && e.name.eq_ignore_ascii_case("State") && let (Some(id), Some(f)) = (e.str("ID"), e.str("Animation/Filename")) && id.eq_ignore_ascii_case("stand") { hit = Some(f.to_ascii_lowercase().replace(".animx", "")); }
            });
            if let Some(h) = hit { log::info!("body159: retail {set}.xtbl State 'stand' = {h}"); return h; }
        }
        log::warn!("body159: no PFL1 'stand' state found, trying pfl1_bs_sd");
        "pfl1_bs_sd".into()
    });
    let v = sr_formats::sr2_vpp::Sr2Vpp::open(sr_formats::sr2_vpp::find_sr2_install()?.join("anims.vpp_pc")).ok()?;
    let e = v.find(&format!("{name}.anim_pc"));
    let Some(e) = e else { log::warn!("body159: {name}.anim_pc not in anims.vpp_pc"); return None };
    let d = v.read(e).ok()?;
    let c = sr_anim::sr2_pose::Sr2Clip::parse(&name, &d, rig).ok().filter(|c| c.anim.ticks > 0)?;
    log::info!("body159: female stand clip {name} ({:.2} s, {} tracks)", c.duration(), c.mapped);
    Some(c)
}

/// body159: feet onto the SR1 foot heights, then the stand clip blended in (SR2 rig space, before the arm IK).
fn body159_apply(rig1: &sr_anim::Rig, g1: &[(glam::Quat, glam::Vec3)], rig2: &sr_anim::Rig, rot: &mut [glam::Quat], pos: &mut [glam::Vec3], b: &mut B159) {
    if let Some(feet) = b.feet && b.ground > 1e-3 {
        let mut h = [(0.0f32, 0.0f32); 2];
        let mut ok = true;
        for (k, &(f1, f2)) in feet.iter().enumerate() {
            let (Some(a), Some(r1), Some(p2), Some(r2)) = (g1.get(f1), rig1.bones.get(f1), pos.get(f2), rig2.bones.get(f2)) else { ok = false; break };
            h[k] = (a.1.y + r1.inv_bind_translation.y, p2.y + r2.inv_bind_translation.y); // height above the rest (bind) height
        }
        if ok {
            let m = h[0].0.min(h[1].0);
            let (mut sw, mut se) = (0.0f32, 0.0f32);
            for &(h1, h2) in &h {
                let w = (-(h1 - m) / 0.03).exp(); // planted foot = the lower SR1 foot (soft-min, GUESSED 3 cm)
                sw += w;
                se += w * (h1 - h2);
            }
            let e = se / sw.max(1e-6) * b.ground;
            if e.is_finite() && e.abs() < 0.5 {
                for p in pos.iter_mut() { p.y += e; }
                b.out_e = e;
            }
            b.out_h = [h[0].0, h[0].1, h[1].0, h[1].1];
        }
    }
    if b.idle_w > 1e-3 && b.idle.len() == rot.len() {
        let w = b.idle_w.clamp(0.0, 1.0);
        for i in 0..rot.len() {
            rot[i] = rot[i].slerp(b.idle[i].0, w).normalize();
            pos[i] = pos[i].lerp(b.idle[i].1, w);
        }
    }
}

/// arm158 QA only (STILWATER_ARM158_QA_CAM="x,y,z" = camera offset in the player's model space from the SR1 right hand,
/// e.g. "-0.6,0.15,0.5"): render camera looking at the right hand (VQA_CAM124). `global` = SR1 rig-space pose.
pub(crate) fn qa_cam158(rig1: &sr_anim::Rig, global: &[Mat4], model: Mat4) {
    static OFF: std::sync::OnceLock<Option<glam::Vec3>> = std::sync::OnceLock::new();
    let Some(off) = *OFF.get_or_init(|| {
        let v: Vec<f32> = std::env::var("STILWATER_ARM158_QA_CAM").ok()?.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        (v.len() == 3).then(|| glam::Vec3::new(v[0], v[1], v[2]))
    }) else { return };
    let Some(h) = rig1.find("R-Hand").and_then(|i| global.get(i)) else { return };
    let hp = h.w_axis.truncate();
    let local = glam::Vec3::new(-hp.x, hp.y, hp.z);
    let off = glam::Vec3::new(off.x * if local.x < 0.0 { -1.0 } else { 1.0 }, off.y, off.z); // +x = outside of the hand
    let tgt = model.transform_point3(local);
    let cam = model.transform_point3(local + off);
    let l = tgt - cam;
    if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() {
        *c = Some((cam, (-l.x).atan2(-l.z).to_degrees(), (l.y / l.length().max(1e-3)).asin().to_degrees()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fem157_band_and_chest_amount() {
        assert!((band(1.0, 1.0, 0.1) - 1.0).abs() < 1e-6);
        assert_eq!(band(1.2, 1.0, 0.1), 0.0);
        let l = |v: f32| Sr2Look { sliders: vec![(CHEST.into(), v)], ..Default::default() };
        assert!(chest_amount_of(&l(0.5)).abs() < 1e-6);
        assert!((chest_amount_of(&l(1.0)) - CHEST_RANGE).abs() < 1e-6);
        assert!((chest_amount_of(&l(0.0)) + CHEST_RANGE).abs() < 1e-6);
    }

    #[test]
    fn fem157_show_slider() {
        assert!(show_slider("sr2 chest", true));
        assert!(!show_slider("sr2 chest", false));
        assert!(show_slider("muscle", false));
        assert!(!show_slider("muscle", true));
    }
}
