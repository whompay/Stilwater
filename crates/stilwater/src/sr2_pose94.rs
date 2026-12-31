// SPDX-License-Identifier: Apache-2.0
//! pose94 (session 94): the player's body while a retail store screen is open (clothing / tattoo / jewelry / weapon / food).
//!
//! USER (incoming_user_s94/user_store_walkpose.png, c93_1): in the clothing store menu the player is frozen mid-WALK
//! (one leg forward, arm swinging). The store branch of sr2_map called the free-roam Sr2Player::update with speed 0,
//! i.e. the locomotion / move67 start-stop / combat layers kept whatever pose they had when E was pressed.
//!
//! RETAIL (VERIFIED data): customization_categories.xtbl gives every category <Male_Animations>/<Female_Animations>
//! = <State> loop + <Animation> action, e.g. Undershirt = 'Cust Stand' + 'Choose Shirt', Pants = 'Cust Legs' +
//! 'Choose Pants', Shoes = 'Cust Shoes' + 'Choose Shoes', Right Wrist = 'Cust Wrist R' + 'Choose Wrist', Hat =
//! 'Cust Hair' + 'Choose HatB', rings = 'Cust Rings' + 'Choose Rings'. The ids resolve in the retail customization
//! skeleton set GML_CUST.xtbl (Cust Legs -> cust_cs_legs, Choose Jacket -> cust_cs_chse_jckt, ...) then GML1.xtbl
//! (Cust Rings -> cust_cs_rings); clips cust_cs_*.anim_pc in anims.vpp_pc.
//! GUESSED: WHEN the exe plays the 'Choose' action (here: on each try-on preview, not restarted while one plays, and
//! once when a category opens), cross-fade 0.3 s, the weapon / food stores' pose ('stand' gml1_bs_sd, no retail data),
//! female = GFL_CUST / GFL1 first then the male set (no female cust clips found in GFL1).
//! Switch: STILWATER_POSE94=0 = old (free-roam update with speed 0 while the store is open).

use glam::{Quat, Vec3};
use sr_anim::sr2_pose::Sr2Clip;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_POSE94").map_or(true, |v| v.trim() != "0"))
}

const FADE: f32 = 0.3;

/// STILWATER_POSE94_CHOOSE=0: no retail 'Choose' one-shots (state loops only)
fn choose_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_POSE94_CHOOSE").map_or(true, |v| v.trim() != "0"))
}

/// skeleton set text -> id (lower) -> clip (lower, no extension); first entry wins (Default group first)
fn skel_map(text: &str, m: &mut HashMap<String, String>) {
    for part in text.split("<ID>").skip(1) {
        let Some((id, rest)) = part.split_once("</ID>") else { continue };
        let Some(f) = rest.split("<Filename>").nth(1).and_then(|r| r.split("</Filename>").next()) else { continue };
        if rest.find("<ID>").is_some_and(|k| k < rest.find("<Filename>").unwrap_or(usize::MAX)) { continue; }
        m.entry(id.trim().to_ascii_lowercase()).or_insert_with(|| f.trim().trim_end_matches(".animx").to_ascii_lowercase());
    }
}

struct Tables { male: HashMap<String, String>, female: HashMap<String, String> }

fn tables() -> &'static Tables {
    static T: OnceLock<Tables> = OnceLock::new();
    T.get_or_init(|| {
        let mut t = Tables { male: HashMap::new(), female: HashMap::new() };
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { return t };
        let rd = |n: &str| inst.read(n).map(|b| String::from_utf8_lossy(&b).to_string());
        for n in ["GML_CUST.xtbl", "GML1.xtbl"] { if let Some(s) = rd(n) { skel_map(&s, &mut t.male); } }
        for n in ["GFL_CUST.xtbl", "GFL1.xtbl"] { if let Some(s) = rd(n) { skel_map(&s, &mut t.female); } }
        log::info!("pose94: skeleton sets male {} ids (GML_CUST+GML1), female {} ids (GFL_CUST+GFL1)", t.male.len(), t.female.len());
        t
    })
}

fn clip_for(id: &str, female: bool) -> Option<String> {
    let t = tables();
    let k = id.trim().to_ascii_lowercase();
    if female && let Some(c) = t.female.get(&k) && c.starts_with("cust") { return Some(c.clone()); }
    t.male.get(&k).cloned()
}

struct Bank { rig_bones: usize, clips: HashMap<String, Sr2Clip> }
static BANK: OnceLock<Bank> = OnceLock::new();
static LOADING: AtomicBool = AtomicBool::new(false);

/// Load the customization clips (every cust_* id of the skeleton sets) + the plain stand once, on a thread.
fn start_load() {
    if LOADING.swap(true, Ordering::Relaxed) { return; }
    let _ = std::thread::Builder::new().name("pose94".into()).spawn(|| {
        let t0 = std::time::Instant::now();
        let t = tables();
        let mut names: Vec<String> = t.male.values().chain(t.female.values()).filter(|c| c.starts_with("cust_cs")).cloned().collect();
        names.push("gml1_bs_sd".into());
        names.sort();
        names.dedup();
        let mut clips = HashMap::new();
        let mut bones = 0;
        if let Some(rig) = crate::sr2_peds::load_rig2()
            && let Some(dir) = sr_formats::sr2_vpp::find_sr2_install()
            && let Ok(v) = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc"))
        {
            bones = rig.bones.len();
            for n in &names {
                match v.find(&format!("{n}.anim_pc")).and_then(|e| v.read(e).ok()).and_then(|d| Sr2Clip::parse(n, &d, &rig).ok()) {
                    Some(c) if c.anim.ticks > 0 => { clips.insert(n.clone(), c); }
                    _ => log::warn!("pose94: clip {n} missing"),
                }
            }
        }
        log::info!("pose94: {} / {} store clips loaded in {:.0} ms", clips.len(), names.len(), t0.elapsed().as_secs_f32() * 1000.0);
        let _ = BANK.set(Bank { rig_bones: bones, clips });
    });
}

#[derive(Default)]
struct St {
    /// wanted (state id, action id, action request counter) from the store screen
    state: String,
    action: String,
    seq: u32,
    /// last action request handled
    seen: u32,
    /// loop clip + time, previous loop fading out
    cur: Option<String>,
    t: f32,
    prev: Option<(String, f32)>,
    fade: f32,
    /// one-shot action clip + time
    shot: Option<(String, f32)>,
    log_t: f32,
}
static ST: Mutex<Option<St>> = Mutex::new(None);
fn with<R>(f: impl FnOnce(&mut St) -> R) -> R { let mut g = ST.lock().unwrap_or_else(|e| e.into_inner()); f(g.get_or_insert_with(St::default)) }

/// Store screen opened: fresh state, clips load.
pub(crate) fn open94(state: &str) {
    if !on() { return; }
    with(|s| { *s = St { state: state.to_string(), ..St::default() }; }); // (called before the store doc loads, so its first category anims are kept)
    start_load();
    log::info!("pose94: store screen open, state '{state}'");
}

/// Retail category anims (State loop, Animation action). `play` = request the action once (category opened / try-on).
pub(crate) fn set94(state: &str, action: &str, play: bool) {
    if !on() { return; }
    with(|s| {
        if s.state != state || s.action != action { log::info!("pose94: category anims state '{state}' action '{action}'"); }
        if !state.is_empty() { s.state = state.to_string(); }
        s.action = action.to_string();
        if play { s.seq = s.seq.wrapping_add(1); }
    });
}

/// Body pose this frame while a store screen is open (None = not loaded -> caller keeps the old update).
pub(crate) fn pose94(rig: &sr_anim::Rig, female: bool, dt: f32) -> Option<Vec<(Quat, Vec3)>> {
    if !on() { return None; }
    start_load();
    let bank = BANK.get()?;
    if bank.rig_bones != rig.bones.len() || bank.clips.is_empty() { return None; }
    let dt = dt.clamp(0.0, 1.0 / 15.0);
    with(|s| {
        let state = if s.state.is_empty() { "Cust Stand".to_string() } else { s.state.clone() };
        let want = clip_for(&state, female).filter(|c| bank.clips.contains_key(c))
            .or_else(|| clip_for("Cust Stand", female).filter(|c| bank.clips.contains_key(c)))
            .unwrap_or_else(|| "gml1_bs_sd".into());
        if s.cur.as_deref() != Some(want.as_str()) {
            if let Some(c) = s.cur.take() { s.prev = Some((c, s.t)); s.fade = 0.0; } else { s.fade = 1.0; }
            log::info!("pose94: store loop {want} (state '{state}')");
            s.cur = Some(want.clone());
            s.t = 0.0;
        }
        // action request: start it unless one is already playing (holding nav scrolls many previews)
        if s.seen != s.seq {
            s.seen = s.seq;
            if s.shot.is_none() && choose_on() && let Some(a) = clip_for(&s.action, female).filter(|c| bank.clips.contains_key(c)) {
                log::info!("pose94: store action {a} ('{}')", s.action);
                s.shot = Some((a, 0.0));
            }
        }
        s.t += dt;
        s.fade = (s.fade + dt / FADE).min(1.0);
        let c = bank.clips.get(s.cur.as_deref()?)?;
        let d = c.duration().max(0.05);
        let mut pose = c.sample_local_trs(rig, s.t.rem_euclid(d));
        if s.fade < 1.0 && let Some((p, pt)) = s.prev.as_ref() && let Some(pc) = bank.clips.get(p) {
            let old = pc.sample_local_trs(rig, pt.rem_euclid(pc.duration().max(0.05)));
            pose = sr_anim::sr2_pose::blend_local(&old, &pose, s.fade);
        }
        if s.fade >= 1.0 { s.prev = None; }
        if let Some((a, at)) = s.shot.as_mut() {
            *at += dt;
            match bank.clips.get(a.as_str()) {
                Some(ac) => {
                    let ad = ac.duration().max(0.05);
                    let w = (*at / FADE).min(1.0).min(((ad - *at) / FADE).clamp(0.0, 1.0));
                    let ap = ac.sample_local_trs(rig, at.min(ad * 0.999));
                    pose = sr_anim::sr2_pose::blend_local(&pose, &ap, w);
                    if *at >= ad { s.shot = None; }
                }
                None => s.shot = None,
            }
        }
        s.log_t += dt;
        if s.log_t >= 2.0 { s.log_t = 0.0; log::info!("pose94: store pose {:?} t {:.2}/{d:.2} action {:?}", s.cur, s.t.rem_euclid(d), s.shot.as_ref().map(|x| &x.0)); }
        Some(pose)
    })
}
