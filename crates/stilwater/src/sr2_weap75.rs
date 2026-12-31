// SPDX-License-Identifier: Apache-2.0
//! gun75 (session 75): SR2 player WEAPON INVENTORY on top of combat70's sr2_gun70 (aim / fire / reload / hit).
//! STILWATER_WEAP75=1 (default OFF until a verified user-path run; =0 old: one gun at a time from scripts only).
//! RETAIL DATA (read at runtime from the install, dumps _engine_scratch/s75/gun75/):
//! - weapons.xtbl: every firearm (Weapon_Class pistol / smg / shotgun / rifle / minigun), Inv_Slot, Ammo, Magazine_Size,
//!   NPC_Damage max/min, Refire_Delay, Trigger_Type, spreads, Shots_Per_Round + Fire_Cone_Angle (shotgun pellets), pickup_info
//!   min/max_ammo_given, sounds, Animation_Group (sr2_gun70::from_xtbl_rec).
//! - ammo.xtbl: Max_in_Reserve per ammo type (Bullet Pistol 250, SMG 1000, Rifle 500, Shotgun 100 ...); reserve is shared by
//!   every weapon of the same ammo type.
//! - GML1.xtbl (skeleton set GML1): per Animation_Group the states/actions 'stand ready', 'stand fire', 'reload', 'run fire*' /
//!   'run ready*', 'stand' -> clip names (anim_set75). Missing states fall back along a GUESSED parent chain
//!   (Revolver/SMG/Mac10/DualPistol -> Pistol, SawedOff/Spas12 -> Shot Gun -> AK, Sniper/Minigun -> AK).
//! GUESSED (marked): PC keys 1 = fists, 2 pistol, 3 smg, 4 shotgun, 5 rifle (Inv_Slot order), mouse wheel cycles;
//!   one weapon per slot (a pickup of another weapon in an occupied slot swaps it only when the slot's weapon is empty);
//!   walk-over pickup radius 1.3 m of weapons dropped by dead NPCs (combat71 DROP71) cs_pistol = glock,
//!   cs_shotgun = pump_action_shotgun (= sr2_police66 cop weapons); the weapon list HUD (retail = radial weapon wheel).
//! QA: STILWATER_WEAP75_GIVE=glock,tec9,pump_action_shotgun,ak47 (loadout at the first SR2 walk frame, full reserve).
use glam::Vec3;
use std::cell::RefCell;
use std::collections::HashMap;
use winit::keyboard::KeyCode;
use crate::sr2_gun70::Stats;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::sr2_gun70::on() && env84("STILWATER_WEAP75"))
}
/// wheel84: the user ran the exe WITHOUT the PLAY_S83.bat env (his log: 'cars78: on 0', no gun75 table) -> the inventory and
/// the weapon wheel never existed for him. With STILWATER_WHEEL84 (default ON) an UNSET switch = ON; '1' = on, '0' = off.
/// STILWATER_WHEEL84=0 = old rule (on only when the env var is exactly '1').
fn env84(name: &str) -> bool {
    match std::env::var(name) { Ok(v) => v.trim() == "1" || (crate::sr2_wheel82::on84() && v.trim() != "0"), Err(_) => crate::sr2_wheel82::on84() }
}

/// wheel85: STILWATER_WHEEL85 (default ON; =0 old = the mission gun stays forever). Our SR2 mission host never runs <mission>_cleanup
/// (sr2_audio67 VERIFIED), so the tss01 boat gun AR200_ss03 (retail inv_weapon_add_temporary(LOCAL_PLAYER, "AR200_ss03", 1, true, true),
/// unlimited reserve) stayed in the hand + radial after MISSION COMPLETE (user report s85, his log: '5:ui_hud_inv_w_ar200* 52/100 inf').
/// Retail tss01_cleanup (tss01.lua:1058-1079, runs on success AND failure): inv_weapon_remove_temporary(LOCAL_PLAYER, "AR200_ss03") and
/// inv_item_remove_in_slot smg / rifle / launcher / thrown (melee, pistol, shotgun are kept), inv_weapon_enable_or_disable_all_slots(true).
/// Here: once per mission end -> drop every temporary (unlimited) gun (any mission: retail temp weapons are mission-scoped) and, for tss01,
/// the smg/rifle/launcher/thrown slots + their reserve ammo. A checkpoint retry builds a new mission whose start gives the AR200 again.
pub(crate) fn on85() -> bool { static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *ON.get_or_init(|| std::env::var("STILWATER_WHEEL85").map_or(true, |v| v.trim() != "0")) }
thread_local! { static END85: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
/// wheel85: the running mission has ended and its cleanup inventory step ran (mission threads must not hand the gun back).
pub(crate) fn ended85() -> bool { on85() && END85.with(|e| e.get()) }
const TSS01_DROP85: [&str; 4] = ["smg", "rifle", "launcher", "thrown"];
/// sr2_map::update every frame: (mission name, ended) of the running mission.
pub(crate) fn mission_end85(m: Option<(String, Option<bool>)>) {
    if !on85() { return; }
    let Some((name, Some(ok))) = m else { END85.with(|e| e.set(false)); return };
    if END85.with(|e| e.replace(true)) { return; }
    let tss01 = name.eq_ignore_ascii_case("tss01");
    let drop_slot = |slot: &str| tss01 && TSS01_DROP85.iter().any(|d| d.eq_ignore_ascii_case(slot));
    let mut gone: Vec<String> = Vec::new();
    let mut ammo: Vec<String> = Vec::new();
    if let Some((gun, _, _, _, _, _, slot)) = crate::sr2_gun70::hud77_state() {
        let temp = crate::sr2_gun70::peek75().is_some_and(|p| p.2.is_none());
        if temp || drop_slot(&slot) {
            if let Some((_, _, _, at)) = crate::sr2_gun70::peek75() { ammo.push(at.to_ascii_lowercase()); }
            crate::sr2_gun70::remove(); gone.push(format!("{gun} (hand{})", if temp { ", temporary" } else { "" }));
        }
    } else { crate::sr2_gun70::remove(); } // a temporary gun still loading (give thread) never arrives
    INV.with(|i| {
        let mut inv = i.borrow_mut();
        let inv = &mut *inv;
        let drop: Vec<String> = inv.slots.iter().filter(|(s, h)| h.inf || drop_slot(s)).map(|(s, _)| s.clone()).collect();
        for s in drop {
            if let Some(h) = inv.slots.remove(&s) { ammo.push(h.st.ammo_type.to_ascii_lowercase()); gone.push(format!("{} (slot {s}{})", h.st.name, if h.inf { ", temporary" } else { "" })); }
            if inv.cur.as_deref() == Some(s.as_str()) { inv.cur = None; }
        }
        if crate::sr2_gun70::peek75().is_none() { inv.cur = None; }
        if tss01 { for a in ammo.iter() { if !inv.slots.values().any(|h| h.st.ammo_type.eq_ignore_ascii_case(a)) { inv.reserve.remove(a); } } }
        inv.show = 2.0;
    });
    log::info!("wheel85: mission {name} ended (success {ok}) -> retail cleanup inventory: removed {gone:?}; rows {:?}", rows82().iter().map(|r| format!("{}:{} {}/{}{}", r.slot, r.icon, r.ammo, r.max, if r.inf { " inf" } else { "" })).collect::<Vec<_>>());
}

/// retail Inv_Slot values of the player firearms, in key order 2.. (key 1 = fists).
const SLOTS: [&str; 4] = ["pistol", "smg", "shotgun", "rifle"];

struct Table { stats: HashMap<String, Stats>, sets: HashMap<String, [String; 8]>, icons: HashMap<String, String>, disp: HashMap<String, String> } // wheel82: disp = items_inventory DisplayName // gun77: icons = items_inventory.xtbl Name -> Bitmap
static TABLE: std::sync::OnceLock<Table> = std::sync::OnceLock::new();
static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn load_table() {
    if STARTED.swap(true, std::sync::atomic::Ordering::SeqCst) { return; }
    let _ = std::thread::Builder::new().name("weap75".into()).spawn(|| {
        let mut t = Table { stats: HashMap::new(), sets: HashMap::new(), icons: HashMap::new(), disp: HashMap::new() };
        if let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() {
            if let Ok(x) = inst.xtbl("weapons") {
                let ammo = inst.xtbl("ammo").ok();
                for r in x.records() {
                    let (Some(n), Some(c)) = (r.get("Name"), r.get("Weapon_Class")) else { continue };
                    if !matches!(c.to_ascii_lowercase().as_str(), "pistol" | "smg" | "shotgun" | "rifle" | "minigun") { continue; }
                    if let Some(s) = crate::sr2_gun70::from_xtbl_rec(&x, ammo.as_ref(), n) { t.stats.insert(n.to_ascii_lowercase(), s); }
                }
            }
            if let Ok(g) = inst.xtbl("GML1") { t.sets = anim_sets(&g); }
            if let Ok(x) = inst.xtbl("items_inventory") { for r in x.records() { if let (Some(n), Some(b)) = (r.get("Name"), r.get("Bitmap")) { t.icons.insert(n.trim().to_ascii_lowercase(), b.trim().to_string()); } if let (Some(n), Some(d)) = (r.get("Name"), r.get("DisplayName")) { t.disp.insert(n.trim().to_ascii_lowercase(), d.trim().to_string()); } } } // gun77 // wheel82: + DisplayName
            log::info!("wheel82: items_inventory {} icons (ar200_ss03 -> {:?})", t.icons.len(), t.icons.get("ar200_ss03"));
        }
        log::info!("gun75: weapons table {} firearms, {} GML1 anim groups", t.stats.len(), t.sets.len());
        for s in t.stats.values() { log::info!("gun75: retail {} slot {} class {} group {} mag {} pellets {} cone {} ammo '{}' reserve max {} pickup {:?}", s.name, s.slot, s.class, s.group75(), s.mag75(), s.pellets, s.cone, s.ammo_type, s.max_reserve, s.pick); }
        let _ = TABLE.set(t);
    });
}

/// GML1.xtbl -> per group (lowercase) the 8 clip names sr2_gun70 uses: stand ready, stand fire, reload, run fwd/back/left/right, stand.
fn anim_sets(x: &sr_formats::sr2_tables::Xtbl) -> HashMap<String, [String; 8]> {
    let mut groups: HashMap<String, HashMap<String, String>> = HashMap::new();
    for set in x.records() {
        let Some(gs) = set.child("Groups") else { continue };
        for g in gs.children_named("Group") {
            let Some(name) = g.get("group") else { continue };
            let m = groups.entry(name.to_ascii_lowercase()).or_default();
            for (sec, item) in [("States", "State"), ("Actions", "Action")] {
                let Some(s) = g.child(sec) else { continue };
                for st in s.children_named(item) {
                    let (Some(id), Some(f)) = (st.get("ID"), st.get("Animation/Filename")) else { continue };
                    let clip = f.trim().trim_end_matches(".animx").trim_end_matches(".ANIMX").to_ascii_lowercase();
                    m.entry(id.trim().to_ascii_lowercase()).or_insert(clip);
                }
            }
        }
    }
    let parents = |g: &str| -> Vec<&'static str> {
        match g {
            "revolver" | "smg" | "dualpistol" => vec!["pistol"],
            "mac10" => vec!["smg", "pistol"],
            "sawedoff" | "spas12" => vec!["shot gun", "ak"],
            "shot gun" | "sniper" | "minigun" => vec!["ak"],
            _ => vec![],
        }
    };
    let want: [&[&str]; 8] = [&["stand ready"], &["stand fire"], &["reload"], &["run ready", "walk ready", "run fire", "walk fire"],
        &["run ready back", "walk ready back", "run fire back", "walk fire back"], &["run ready left", "walk ready left", "run fire left", "walk fire left"],
        &["run ready right", "walk ready right", "run fire right", "walk fire right"], &["stand"]];
    let mut out = HashMap::new();
    for g in groups.keys() {
        let mut chain = vec![g.as_str()];
        chain.extend(parents(g));
        let mut set: [String; 8] = Default::default();
        let mut ok = true;
        for (i, ids) in want.iter().enumerate() {
            // id priority first (looping 'ready' states before one-shot 'fire' actions), then the group chain
            let f = ids.iter().find_map(|id| chain.iter().find_map(|c| groups.get(*c).and_then(|m| m.get(*id)).cloned()));
            match f { Some(f) => set[i] = f, None => ok = false }
        }
        if ok { out.insert(g.clone(), set); }
    }
    out
}

/// sr2_gun70 pose / reload: the retail clip set of an Animation_Group (None = table not loaded / WEAP75 off).
pub(crate) fn anim_set75(group: &str) -> Option<[String; 8]> {
    if !on() { return None; }
    TABLE.get().and_then(|t| t.sets.get(&group.to_ascii_lowercase()).cloned())
}

struct Held { st: Stats, ammo: u32, inf: bool } // wheel82: inf = temporary (script) gun, unlimited reserve kept when stowed
#[derive(Default)]
struct Inv {
    slots: HashMap<String, Held>,
    reserve: HashMap<String, u32>, // ammo type (lowercase) -> rounds
    cur: Option<String>,           // slot in hand (None = fists)
    keys: std::collections::HashSet<KeyCode>,
    wheel: f32,
    qa: bool,
    pending: Vec<(String, bool)>, // (weapon, full ammo) waiting for the table
    show: f32,
    msg: String,
    pick_cd: f32,
}
thread_local! { static INV: RefCell<Inv> = RefCell::new(Inv::default()); }

/// sr2_map::wheel: mouse wheel steps in SR2 walk mode (+ = next slot).
pub(crate) fn wheel75(steps: f32) { if on() { INV.with(|i| i.borrow_mut().wheel += steps); } }

/// give a weapon into its retail slot (full = magazine + max reserve, else magazine + a pickup's worth). Table must be loaded.
fn add(inv: &mut Inv, t: &Table, name: &str, full: bool) -> bool {
    let Some(st) = t.stats.get(&name.to_ascii_lowercase()).cloned() else { log::warn!("gun75: {name} is no player firearm in weapons.xtbl"); return false };
    let at = st.ammo_type.to_ascii_lowercase();
    let r = inv.reserve.entry(at.clone()).or_insert(0);
    let extra = if full { st.max_reserve } else { st.pick.1.max(st.pick.0) };
    *r = (*r + extra).min(st.max_reserve);
    let slot = st.slot.clone();
    log::info!("gun75: inventory + {} (slot {slot}, mag {}, reserve '{}' {})", st.name, st.mag75(), st.ammo_type, *r);
    inv.msg = format!("{}", st.name);
    inv.show = 2.5;
    let mag = st.mag75();
    inv.slots.insert(slot, Held { st, ammo: mag, inf: false });
    true
}

/// store the gun in hand back into its slot (ammo + shared reserve).
fn stow(inv: &mut Inv) {
    if let Some((st, ammo, reserve)) = crate::sr2_gun70::holster75() {
        if let Some(r) = reserve { inv.reserve.insert(st.ammo_type.to_ascii_lowercase(), r); }
        let slot = st.slot.clone();
        inv.slots.insert(slot, Held { st, ammo, inf: reserve.is_none() }); // wheel82
    }
    inv.cur = None;
}

fn select(inv: &mut Inv, slot: Option<&str>) {
    let same = inv.cur.as_deref() == slot;
    if same && slot.is_some() { return; }
    stow(inv);
    inv.show = 2.0;
    let Some(slot) = slot else { log::info!("gun75: switch -> fists"); return };
    let Some(h) = inv.slots.get(slot) else { return };
    let r = inv.reserve.get(&h.st.ammo_type.to_ascii_lowercase()).copied().unwrap_or(0);
    log::info!("gun75: switch -> {} (slot {slot}, ammo {} reserve {r})", h.st.name, h.ammo);
    crate::sr2_gun70::draw75(h.st.clone(), h.ammo, if h.inf && crate::sr2_wheel82::on() { None } else { Some(r) }); // wheel82: a stowed temporary gun keeps unlimited reserve
    crate::sr2_sfx61::cue61("WEAPON_SWITCH", None); // GUESSED cue name (silently ignored when not in the bank)
    inv.cur = Some(slot.to_string());
}

/// sr2_gun70::frame70 (SR2 walk frame): switch keys, QA loadout, walk-over pickups.
pub(crate) fn frame75(keys: &std::collections::HashSet<KeyCode>, feet: Vec3, dt: f32) {
    if !on() { return; }
    load_table();
    let Some(t) = TABLE.get() else { return };
    restore_pending89(t); // state89: a loaded save's inventory
    INV.with(|i| {
        let mut inv = i.borrow_mut();
        let inv = &mut *inv;
        inv.show = (inv.show - dt).max(0.);
        inv.pick_cd = (inv.pick_cd - dt).max(0.);
        if !inv.qa {
            inv.qa = true;
            if let Ok(g) = std::env::var("STILWATER_WEAP75_GIVE") {
                for n in g.split(',').map(str::trim).filter(|n| !n.is_empty()) { inv.pending.push((n.to_string(), true)); }
            }
        }
        // a script / story gun (give_player_gun69) in hand that the inventory does not know -> adopt it into its slot
        if let Some((name, _, res, at)) = crate::sr2_gun70::peek75() {
            if let Some(r) = res { inv.reserve.insert(at.to_ascii_lowercase(), r); } // the hand's reserve is the live one
            let slot = t.stats.get(&name.to_ascii_lowercase()).map(|s| s.slot.clone());
            if let Some(slot) = slot && inv.cur.as_deref() != Some(slot.as_str()) { inv.cur = Some(slot); }
        } else if inv.cur.is_some() {
            inv.cur = None; // removed by a script
        }
        let pend = std::mem::take(&mut inv.pending);
        let mut first: Option<String> = None;
        for (n, full) in pend { if add(inv, t, &n, full) && first.is_none() { first = t.stats.get(&n.to_ascii_lowercase()).map(|s| s.slot.clone()); } }
        if let Some(s) = first && inv.cur.is_none() { select(inv, Some(&s)); }
        // keys (edges): 1 = fists, 2.. = SLOTS (GUESSED PC binding; Q stays the SR2 secondary attack), mouse wheel = next / previous
        let edge = |k: KeyCode, inv: &Inv| keys.contains(&k) && !inv.keys.contains(&k);
        let mut want: Option<Option<String>> = None;
        if edge(KeyCode::Digit1, inv) { want = Some(None); }
        if crate::sr2_wheel82::on83() {
            // wheel83: retail PC binds PCACTION_WEAPON_1..8 = keys 1..8 = radial slots 0..7 (pause_menu.lua)
            for (n, k) in [KeyCode::Digit2, KeyCode::Digit3, KeyCode::Digit4, KeyCode::Digit5, KeyCode::Digit6, KeyCode::Digit7, KeyCode::Digit8].into_iter().enumerate() {
                if edge(k, inv) && let Some(s) = inv.slots.keys().find(|s| radial82(s) == n as i32 + 1).cloned() { want = Some(Some(s)); }
            }
        } else {
        for (n, k) in [KeyCode::Digit2, KeyCode::Digit3, KeyCode::Digit4, KeyCode::Digit5].into_iter().enumerate() {
            if edge(k, inv) && inv.slots.contains_key(SLOTS[n]) { want = Some(Some(SLOTS[n].to_string())); }
        }
        }
        let mut step = 0i32;
        if inv.wheel.abs() >= 1. { step = if inv.wheel > 0. { 1 } else { -1 }; inv.wheel = 0.; }
        if step != 0 {
            // ring: fists + owned slots in SLOTS order
            let mut ring: Vec<Option<String>> = vec![None];
            for s in SLOTS { if inv.slots.contains_key(s) { ring.push(Some(s.to_string())); } }
            let at = ring.iter().position(|r| *r == inv.cur).unwrap_or(0) as i32;
            let n = ring.len() as i32;
            want = Some(ring[((at + step).rem_euclid(n)) as usize].clone());
        }
        inv.keys = keys.clone();
        if let Some(w) = want && !crate::sr2_hud59::modal67() { select(inv, w.as_deref()); }
        // walk-over pickups of weapons dropped by dead NPCs
        if inv.pick_cd <= 0. {
            for (who, item, pos) in crate::sr2_gun70::drops75() {
                let d = Vec3::new(pos.x - feet.x, 0., pos.z - feet.z).length();
                if d > 1.3 || (pos.y - feet.y).abs() > 1.5 { continue; }
                let weapon = match item.to_ascii_lowercase().as_str() { "cs_pistol" => "glock", "cs_shotgun" => "pump_action_shotgun", _ => continue };
                let Some(st) = t.stats.get(weapon) else { continue };
                let at = st.ammo_type.to_ascii_lowercase();
                let have = inv.slots.get(&st.slot).map(|h| h.st.name.eq_ignore_ascii_case(&st.name));
                let full = inv.reserve.get(&at).copied().unwrap_or(0) >= st.max_reserve;
                if have == Some(true) && full { continue; }
                // GUESSED ammo given: uniform in pickup_info [min, max] by the holder name hash
                let h = sr_formats::sr2_charmesh::sr2_name_crc(&who);
                let n = st.pick.0 + if st.pick.1 > st.pick.0 { h % (st.pick.1 - st.pick.0 + 1) } else { 0 };
                let other = inv.slots.get(&st.slot).filter(|h| !h.st.name.eq_ignore_ascii_case(&st.name)).map(|h| (h.ammo > 0, h.st.ammo_type.eq_ignore_ascii_case(&st.ammo_type)));
                // slot holds another loaded weapon of a different ammo type: leave it lying (retail = hold to swap, not ported)
                if other.is_some_and(|(loaded, same_ammo)| loaded && !same_ammo) { continue; }
                crate::sr2_gun70::take_drop75(&who);
                inv.pick_cd = 0.3;
                let r = inv.reserve.entry(at.clone()).or_insert(0);
                *r = (*r + n).min(st.max_reserve);
                let mut r = *r;
                if have == Some(true) || other.is_some_and(|(loaded, _)| loaded) {
                    // same weapon (or another loaded weapon of the same ammo type in the slot): ammo only
                    if crate::sr2_gun70::add_reserve75(&st.ammo_type, n, st.max_reserve) && let Some((_, _, Some(rr), _)) = crate::sr2_gun70::peek75() { r = rr; inv.reserve.insert(at.clone(), rr); }
                    log::info!("gun75: PICKUP ammo {n} '{}' from {who} ({item}) -> reserve {r}", st.ammo_type);
                    inv.msg = format!("+{n} {}", st.ammo_type);
                    inv.show = 2.0;
                } else {
                    let mag = st.mag75();
                    let st = st.clone();
                    log::info!("gun75: PICKUP weapon {} from {who} ({item}) mag {mag} reserve {r}", st.name);
                    inv.msg = st.name.clone();
                    inv.show = 2.5;
                    let slot = st.slot.clone();
                    if inv.cur.as_deref() == Some(slot.as_str()) { let _ = crate::sr2_gun70::holster75(); inv.cur = None; }
                    inv.slots.insert(slot.clone(), Held { st, ammo: mag, inf: false });
                    if inv.cur.is_none() { select(inv, Some(&slot)); }
                }
                break;
            }
        }
    });
}

/// sr2_gun70::draw70: weapon list (retail = radial weapon wheel, GUESSED list layout) for 2 s after a switch / pickup.
pub(crate) fn hud75(out: &mut Vec<sr_ui::UiQuad>, font: &sr_ui::FontAtlas, sw: f32, sh: f32) {
    if !on() { return; }
    INV.with(|i| {
        let inv = i.borrow();
        if inv.show <= 0. { return; }
        let a = inv.show.min(0.5) * 2.;
        let size = (sh * 0.022).max(11.);
        let mut y = sh * 0.20;
        let x = sw * 0.97;
        let cur_ammo = crate::sr2_gun70::peek75();
        let line = |out: &mut Vec<sr_ui::UiQuad>, s: &str, y: f32, sel: bool| {
            let c = if sel { [1., 0.85, 0.25, 0.95 * a] } else { [1., 1., 1., 0.7 * a] };
            sr_ui::text(out, font, s, x, y, size, c, sr_ui::Align::Right);
        };
        line(out, "1  FISTS", y, inv.cur.is_none());
        y += size * 1.3;
        for (k, s) in SLOTS.iter().enumerate() {
            let Some(h) = inv.slots.get(*s) else { continue };
            let sel = inv.cur.as_deref() == Some(*s);
            let (ammo, res) = match (&cur_ammo, sel) {
                (Some((_, a, r, _)), true) => (*a, r.unwrap_or(0)),
                _ => (h.ammo, inv.reserve.get(&h.st.ammo_type.to_ascii_lowercase()).copied().unwrap_or(0)),
            };
            line(out, &format!("{}  {}  {} | {}", k + 2, h.st.name.to_ascii_uppercase(), ammo, res), y, sel);
            y += size * 1.3;
        }
        if !inv.msg.is_empty() { line(out, &format!("+ {}", inv.msg), y + size * 0.3, false); }
    });
}

/// gun76 (session 76): STILWATER_MUZZ76 (=1 opt-in until verified; =0 old) - muzzle flash / tracers start at the retail
/// weapon item mesh's muzzle_flash tag (items_3d.xtbl Mesh/Filename -> p_*.smesh_pc in meshes.vpp_pc), retail Muzzle_Effect /
/// Tracer_Effect bitmaps, Tracer_Frequency. Independent of WEAP75 (script guns use it too).
pub(crate) fn muzz76_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::sr2_gun70::on() && env84("STILWATER_MUZZ76")) // wheel84: unset = ON (was env '1' only)
}
static MUZ76: std::sync::OnceLock<HashMap<String, Vec3>> = std::sync::OnceLock::new();
static MUZ76_STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// gun76: retail muzzle position (item frame) of a weapons.xtbl weapon (items_3d Name = weapon Name). Loads off-thread on first call.
pub(crate) fn muzzle76(weapon: &str) -> Option<Vec3> {
    if !muzz76_on() { return None; }
    if !MUZ76_STARTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        let _ = std::thread::Builder::new().name("muzz76".into()).spawn(|| {
            let mut m = HashMap::new();
            if let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() && let Ok(x) = inst.xtbl("items_3d") {
                for r in x.records() {
                    let (Some(n), Some(f)) = (r.get("Name"), r.get("Mesh/Filename")) else { continue };
                    let sm = f.trim().to_ascii_lowercase().replace(".smeshx", ".smesh_pc");
                    let Some(d) = crate::sr2_assets::mesh_file(&sm) else { continue };
                    if let Some((p, _)) = smesh_tag76(&d, "muzzle_flash") { m.insert(n.to_ascii_lowercase(), p); }
                }
            }
            log::info!("gun76: {} retail muzzle_flash tags (glock {:?}, tec9 {:?}, pump {:?}, ak47 {:?})", m.len(), m.get("glock"), m.get("tec9"), m.get("pump_action_shotgun"), m.get("ak47"));
            let _ = MUZ76.set(m);
        });
    }
    MUZ76.get()?.get(&weapon.to_ascii_lowercase()).copied()
}

/// gun76: a retail smesh_pc tag (64-byte name field; +0x44 position xyz, +0x50 rotation xyzw, VERIFIED by hand on
/// p_beretta.smesh_pc: weapon_handle = identity at 0, muzzle_flash (0.026, 0.098, 0.204), shell_eject, handle_left).
/// Item frame = origin at the grip, barrel +Z (combat72). None = no such tag.
pub(crate) fn smesh_tag76(d: &[u8], tag: &str) -> Option<(Vec3, glam::Quat)> {
    let mut pat = tag.as_bytes().to_vec();
    pat.push(0);
    let mut from = 0;
    while let Some(k) = d[from..].windows(pat.len()).position(|w| w.eq_ignore_ascii_case(&pat)) {
        let p = from + k;
        from = p + 1;
        if p > 0 && (d[p - 1].is_ascii_alphanumeric() || d[p - 1] == b'_') { continue; } // part of a longer name
        let f = |o: usize| d.get(p + o..p + o + 4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let (Some(x), Some(y), Some(z)) = (f(0x44), f(0x48), f(0x4c)) else { return None };
        let v = Vec3::new(x, y, z);
        let q = glam::Quat::from_xyzw(f(0x50)?, f(0x54)?, f(0x58)?, f(0x5c)?);
        if v.is_finite() && v.length() < 3.0 { return Some((v, q)); }
    }
    None
}

/// gun77 (session 77): STILWATER_HUD77 (=1 opt-in until verified; =0 old list + text) - the held gun drives the retail hud.lua
/// item sr2_local_player_weapons (hud_player_weapon_change): weapon icon (items_inventory.xtbl Bitmap), ammo text, dim while
/// reloading, retail reticule by weapon Name / Category (hud_reticules.lua), spread. Replaces hud75's list + draw70's text/reticle.
pub(crate) fn hud77_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::sr2_gun70::on() && std::env::var("STILWATER_HUD77").map_or(true, |v| v.trim() != "0")) // coord77: default ON (gun77 9583 verified; debug ammo text overlapped the retail ring, user 1920 shots)
}
/// gun77: sr2_hud59 Hud59::frame -> values for sr2_local_player_weapons (element order hud.lua hud_player_weapon_change:
/// bmp, ammo, reserve, ready, dual, ammoless, infinite, cont_fire, no_mag, zoomed, name, category, highlight, spread, slot, y).
/// y = the doc's 'reticules' anchor y (hud_reticule_change_position moves the reticule there; 0 would put it at the top).
pub(crate) fn hud_item77(reticule_y: f64) -> Option<Vec<crate::sr2_vint::DV>> {
    use crate::sr2_vint::DV;
    if !hud77_on() { return None; }
    let Some((name, cat, ammo, res, reloading, heat, slot)) = crate::sr2_gun70::hud77_state() else {
        return Some(vec![DV::S("ui_hud_inv_w_fist".into()), DV::N(-1.0), DV::N(0.0), DV::B(true), DV::B(false), DV::B(true), DV::B(true), DV::B(false), DV::B(true), DV::B(false), DV::S(String::new()), DV::S("WPNCAT_MELEE".into()), DV::S("none".into()), DV::N(0.0), DV::N(0.0), DV::N(reticule_y)]);
    };
    let icon = if crate::sr2_wheel82::on() { icon82(&name) } else { TABLE.get().and_then(|t| t.icons.get(&name.to_ascii_lowercase()).cloned()).unwrap_or_else(|| "ui_hud_inv_w_fist".into()) }; // wheel82: never the fist for a gun
    // GUESSED radial slot numbers (retail radial menu 0..7): 0 melee, 1 pistol, 2 smg, 3 shotgun, 4 rifle, 5 launcher/special
    let sn = if crate::sr2_wheel82::on() { radial82(&slot) as f64 } else { match slot.to_ascii_lowercase().as_str() { "pistol" => 1., "smg" => 2., "shotgun" => 3., "rifle" => 4., _ => 5. } };
    crate::sr2_wheel82::log_hud82(&name, &icon, ammo, res);
    Some(vec![DV::S(icon), DV::N(ammo as f64), DV::N(res.unwrap_or(0) as f64), DV::B(!reloading), DV::B(false), DV::B(false), DV::B(res.is_none()), DV::B(false), DV::B(false), DV::B(false),
        DV::S(name), DV::S(cat), DV::S("none".into()), DV::N(heat as f64), DV::N(sn), DV::N(reticule_y)])
}

#[cfg(test)]
mod gun75_probe {
    /// test-only: dump the retail tables the weapon port needs to _engine_scratch/s75/gun75/.
    #[test]
    #[ignore]
    fn gun75_dump() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("gun75: no SR2 install"); return };
        let out = format!("{}/../../../_engine_scratch/s75/gun75", env!("CARGO_MANIFEST_DIR"));
        let _ = std::fs::create_dir_all(&out);
        for f in ["GML1.xtbl", "items_3d.xtbl", "ammo.xtbl", "weapon_class.xtbl", "weapon_categories.xtbl", "store_weapons.xtbl", "crib_weapons.xtbl", "weapon_store.xtbl", "poc_weapons.xtbl", "effects.xtbl", "weapons.xtbl", "weapons_mp_overrides.xtbl", "foley.xtbl"] {
            let d = inst.read(f);
            println!("gun75 file {f}: {:?}", d.as_ref().map(|d| d.len()));
            if let Some(d) = d { let _ = std::fs::write(format!("{out}/{f}"), &d); }
        }
        // member list of every vpp (names only) for weapon meshes / effects / sounds
        let mut names = String::new();
        for v in &inst.vpps {
            let vn = v.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            for e in &v.entries { names.push_str(&format!("{vn} {} {}\n", e.name, e.size)); }
        }
        let _ = std::fs::write(format!("{out}/members.txt"), names);
        println!("gun75 dump done");
    }

    /// gun76 test-only: weapon meshes (cs_* + retail p_* items), muzzle tags, effect files, HUD weapon icon names -> _engine_scratch/s76/gun76/.
    #[test]
    #[ignore]
    fn gun76_dump() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("gun76: no SR2 install"); return };
        let out = format!("{}/../../../_engine_scratch/s76/gun76", env!("CARGO_MANIFEST_DIR"));
        let _ = std::fs::create_dir_all(&out);
        let mut files: Vec<String> = Vec::new();
        for c in ["cs_t3k", "cs_gal43", "cs_skr9", "cs_12gauge", "cs_revolver", "cs_mcmanus", "cs_ar50", "cs_minigun", "cs_pistol", "cs_shotgun", "cs_ak47", "cs_ar200"] { files.push(format!("{c}.cmesh_pc")); files.push(format!("{c}.g_cmesh_pc")); }
        if let Ok(x) = inst.xtbl("items_3d") {
            for r in x.records() {
                let (Some(n), Some(f)) = (r.get("Name"), r.get("Mesh/Filename")) else { continue };
                let sm = f.trim().to_ascii_lowercase().replace(".smeshx", ".smesh_pc");
                if let Some(d) = inst.read(&sm) {
                    let t = super::smesh_tag76(&d, "muzzle_flash");
                    let h = super::smesh_tag76(&d, "weapon_handle");
                    println!("gun76 item {n} mesh {sm} muzzle {t:?} handle {h:?}");
                    if t.is_some() { files.push(sm.clone()); files.push(sm.replace(".smesh_pc", ".g_smesh_pc")); }
                }
            }
        }
        for e in ["muzz_handgun", "muzz_handgun_nl", "muzz_lg", "muzz_m16", "muzz_mac", "muzz_md", "muzz_minigun", "muzz_nosmoke", "gun_tracer", "sniper_tracer"] { files.push(format!("{e}.effect_pc")); files.push(format!("{e}.g_effect_pc")); files.push(format!("{e}.peg_pc")); }
        for f in &files {
            if let Some(d) = inst.read(f) { let _ = std::fs::write(format!("{out}/{f}"), &d); } else { println!("gun76 file {f} MISSING"); }
        }
        // HUD weapon icons: every peg bitmap named ui_hud_inv_*
        for v in &inst.vpps {
            for e in &v.entries {
                let l = e.name.to_ascii_lowercase();
                if !l.ends_with(".peg_pc") || l.ends_with(".g_peg_pc") { continue; }
                let Some(d) = inst.read(&e.name) else { continue };
                let Ok(pg) = sr_formats::sr2_peg::parse(&d) else { continue };
                for b in &pg.entries { let bl = b.name.to_ascii_lowercase(); if bl.starts_with("ui_hud_inv") || bl.contains("muzz") || bl.contains("tracer") { println!("gun76 peg {} bitmap {}", e.name, b.name); } }
            }
        }
        for f in ["bitmap_sheets.xtbl", "items_inventory.xtbl", "hud.lua", "hud_reticules.lua"] {
            if let Some(d) = inst.read(f) {
                let _ = std::fs::write(format!("{out}/{f}"), &d);
                let t = String::from_utf8_lossy(&d).to_ascii_lowercase();
                let mut names: Vec<&str> = t.match_indices("ui_hud_inv_w").map(|(i, _)| { let e = t[i..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(0); &t[i..i + e] }).collect();
                names.sort(); names.dedup();
                println!("gun76 {f}: {names:?}");
            }
        }
        println!("gun76 dump done");
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// wheel82 (session 82): inventory side of the SR2 weapon wheel (sr2_wheel82.rs drives the retail hud.lua radial menu).

/// wheel82: retail radial slot of a weapons.xtbl Inv_Slot (hud.lua hud_inventory_process: 0 = up, then clockwise 1..7).
/// The category per slot is GUESSED (the slot -> category table is exe side): 0 melee, 1 pistol, 2 smg, 3 shotgun,
/// 4 rifle, 5 launcher (special), 6 thrown, 7 other.
pub(crate) fn radial82(slot: &str) -> i32 {
    // wheel83 VERIFIED: weapons.xtbl Inv_Slot Selection choices in order unarmed, melee, pistol, smg, shotgun, rifle, launcher,
    // thrown (, vehicle) = radial 0..7; retail tutorial.lua radial icons 0 fist 1 nitestick 2 beretta 3 tek9 4 shotgun 5 m32 6 rpg 7 grenade.
    if crate::sr2_wheel82::on83() { return match slot.to_ascii_lowercase().as_str() { "unarmed" | "" => 0, "melee" => 1, "pistol" => 2, "smg" => 3, "shotgun" => 4, "rifle" | "minigun" => 5, "launcher" => 6, "thrown" => 7, _ => -1 }; }
    match slot.to_ascii_lowercase().as_str() { "melee" | "unarmed" | "" => 0, "pistol" => 1, "smg" => 2, "shotgun" => 3, "rifle" | "minigun" => 4, "launcher" => 5, "thrown" => 6, _ => 7 }
}

/// wheel82: retail HUD icon (items_inventory.xtbl Bitmap) of a weapon; a variant name (AR200_ss03 -> AR200) falls back to
/// its base weapon's icon; never the fist for a gun (ui_hud_inv_w_ar200 for an unknown rifle is GUESSED).
pub(crate) fn icon82(name: &str) -> String {
    load_table();
    let l = name.trim().to_ascii_lowercase();
    if let Some(t) = TABLE.get() {
        if let Some(i) = t.icons.get(&l) { return i.clone(); }
        let mut b = l.as_str();
        while let Some(k) = b.rfind('_') { b = &b[..k]; if let Some(i) = t.icons.get(b) { return i.clone(); } }
    }
    // table not loaded yet / unknown: retail icon names follow ui_hud_inv_w_<weapon> (ar200, ak47, gal43, skr9 ...)
    let base = l.split('_').next().unwrap_or("").replace(['-', ' '], "");
    if base.is_empty() || base == "unarmed" { "ui_hud_inv_w_fist".into() } else { format!("ui_hud_inv_w_{base}") }
}

/// wheel82: one radial slot row (retail sr2_local_player_inventory: slot_num, availability, item_name_crc, bmp_name,
/// ammo_cur, ammo_max, dual_wield, ammo_infinite, is_current_wpn).
pub(crate) struct Row82 { pub slot: i32, pub icon: String, pub display: String, pub ammo: u32, pub max: u32, pub inf: bool, pub cur: bool }

/// wheel82: the player's weapons by radial slot (hand gun + stowed guns; slot 0 = fists, always there).
pub(crate) fn rows82() -> Vec<Row82> {
    load_table();
    let t = TABLE.get();
    let disp = |n: &str| t.and_then(|t| t.disp.get(&n.to_ascii_lowercase()).cloned()).unwrap_or_else(|| n.to_string());
    let mut out = vec![Row82 { slot: 0, icon: "ui_hud_inv_w_fist".into(), display: String::new(), ammo: 0, max: 0, inf: false, cur: true }];
    let hand = crate::sr2_gun70::hud77_state();
    if let Some((name, _, ammo, res, _, _, slot)) = &hand {
        out[0].cur = false;
        let st = t.and_then(|t| t.stats.get(&name.to_ascii_lowercase()));
        let mag = st.map_or(*ammo, |s| s.mag75()).max(1);
        let (a, m) = match res { None => (*ammo, mag), Some(r) => (*ammo + *r, mag + st.map_or(*r, |s| s.max_reserve)) };
        out.push(Row82 { slot: radial82(slot), icon: icon82(name), display: disp(name), ammo: a, max: m.max(1), inf: res.is_none(), cur: true });
    }
    INV.with(|i| {
        let inv = i.borrow();
        for (slot, h) in &inv.slots {
            let r = radial82(slot);
            if out.iter().any(|o| o.slot == r) { continue; }
            let res = inv.reserve.get(&h.st.ammo_type.to_ascii_lowercase()).copied().unwrap_or(0);
            let (a, m) = if h.inf { (h.ammo, h.st.mag75()) } else { (h.ammo + res, h.st.mag75() + h.st.max_reserve) };
            out.push(Row82 { slot: r, icon: icon82(&h.st.name), display: disp(&h.st.name), ammo: a, max: m.max(1), inf: h.inf, cur: false });
        }
    });
    out
}

/// wheel82: equip the weapon of a radial slot (retail use_radial_menu_item). 0 = fists. False = empty slot / already held.
pub(crate) fn equip82(radial: i32) -> bool {
    if !on() { return false; }
    INV.with(|i| {
        let mut inv = i.borrow_mut();
        let inv = &mut *inv;
        if radial == 0 {
            if crate::sr2_gun70::peek75().is_none() { return false; }
            log::info!("wheel82: equip radial 0 -> fists");
            select(inv, None);
            return true;
        }
        if let Some((_, _, _, _, _, _, slot)) = crate::sr2_gun70::hud77_state() && radial82(&slot) == radial { return false; }
        let Some(slot) = inv.slots.keys().find(|s| radial82(s) == radial).cloned() else { return false };
        log::info!("wheel82: equip radial {radial} -> slot {slot}");
        inv.cur = None; // the hand gun (if any) is stowed by select
        select(inv, Some(&slot));
        true
    })
}

// shop87: retail weapon store (sr2_shop87) -> inventory. Firearms only (melee / thrown are not player weapons in gun75 yet).
/// shop87: weapons.xtbl firearm known to the inventory: (ammo type, max reserve, slot).
pub(crate) fn firearm87(name: &str) -> Option<(String, u32, String)> {
    if !on() { return None; }
    load_table();
    TABLE.get()?.stats.get(&name.to_ascii_lowercase()).map(|s| (s.ammo_type.clone(), s.max_reserve, s.slot.clone()))
}
/// shop87: (rounds = magazine + reserve, max reserve, in hand) when the player owns this weapon.
pub(crate) fn owned87(name: &str) -> Option<(u32, u32, bool)> {
    let (at, max, slot) = firearm87(name)?;
    if let Some((n, ammo, res, _)) = crate::sr2_gun70::peek75() && n.eq_ignore_ascii_case(name) { return Some((ammo + res.unwrap_or(max), max, true)); }
    INV.with(|i| {
        let inv = i.borrow();
        let h = inv.slots.get(&slot).filter(|h| h.st.name.eq_ignore_ascii_case(name))?;
        Some((h.ammo + inv.reserve.get(&at.to_ascii_lowercase()).copied().unwrap_or(0), max, false))
    })
}
/// shop87: buy a firearm -> its slot (magazine + a pickup's worth of reserve, GUESSED) and draw it (retail weapon_store_set_equipped).
pub(crate) fn give87(name: &str) -> bool {
    if !on() { return false; }
    load_table();
    let Some(t) = TABLE.get() else { return false };
    INV.with(|i| {
        let mut inv = i.borrow_mut();
        let inv = &mut *inv;
        let Some(slot) = t.stats.get(&name.to_ascii_lowercase()).map(|s| s.slot.clone()) else { return false };
        if inv.cur.as_deref() == Some(slot.as_str()) { stow(inv); }
        let ok = add(inv, t, name, false);
        if ok { select(inv, Some(&slot)); }
        ok
    })
}
/// trainer184: every firearm of the player table: (slot, name, score, slow heavy weapon). Empty while the table loads.
pub(crate) fn list184() -> Vec<(String, String, f32, bool)> {
    if !on() { return Vec::new(); }
    load_table();
    TABLE.get().map(|t| t.stats.values().map(|s| (s.slot.clone(), s.name.clone(), s.score184(), s.class.eq_ignore_ascii_case("minigun"))).collect()).unwrap_or_default()
}
/// trainer184: string key of a weapon's shown name (items_inventory.xtbl DisplayName).
pub(crate) fn disp184(name: &str) -> Option<String> { TABLE.get()?.disp.get(&name.to_ascii_lowercase()).cloned() }
/// trainer184: like give87, with a full magazine and the full retail reserve.
pub(crate) fn give184(name: &str) -> bool {
    if !on() { return false; }
    let Some(t) = TABLE.get() else { return false };
    INV.with(|i| {
        let mut inv = i.borrow_mut();
        let inv = &mut *inv;
        let Some(slot) = t.stats.get(&name.to_ascii_lowercase()).map(|s| s.slot.clone()) else { return false };
        stow(inv); // the gun in the hand goes back to its slot with its ammo first (ammo reserves are shared per type)
        let ok = add(inv, t, name, true);
        if ok { select(inv, Some(&slot)); }
        ok
    })
}
/// shop87: buy ammo (rounds of the weapon's ammo type, capped at the retail max reserve). True = added.
pub(crate) fn ammo87(name: &str, n: u32) -> bool {
    let Some((at, max, _)) = firearm87(name) else { return false };
    if crate::sr2_gun70::add_reserve75(&at, n, max) && let Some((_, _, Some(r), _)) = crate::sr2_gun70::peek75() { INV.with(|i| { i.borrow_mut().reserve.insert(at.to_ascii_lowercase(), r); }); return true; }
    INV.with(|i| { let mut inv = i.borrow_mut(); let r = inv.reserve.entry(at.to_ascii_lowercase()).or_insert(0); *r = (*r + n).min(max); });
    true
}

// ------------------------------------------------------------------------------------------------
// state89: the player's weapon inventory belongs to the game being played, not to the process.
// Before: INV (thread-local) survived NEW GAME / LOAD / quit to menu -> guns bought in one save showed up in every other save
// and in a new game. Retail SR2 saves keep the player's weapons (GUESSED text format: lines inside the SR2 save's look block,
// written by sr2_state89::snapshot_text89). Temporary (mission / unlimited) guns are never saved (retail: mission-scoped).

thread_local! { static RESTORE89: RefCell<Option<(Vec<(String, u32, bool)>, Vec<(String, u32)>)>> = const { RefCell::new(None) }; }

/// state89: empty inventory, nothing in the hand (new game / quit to main menu / before a save's inventory is applied).
pub(crate) fn reset89() {
    let n = INV.with(|i| { let mut inv = i.borrow_mut(); let n = inv.slots.len(); let qa = inv.qa; *inv = Inv::default(); inv.qa = qa; n });
    crate::sr2_gun70::remove();
    RESTORE89.with(|r| *r.borrow_mut() = None);
    log::info!("state89: weapon inventory cleared ({n} slots)");
}

/// state89: the inventory as save text ('weap89v=1' marker, 'weap89=name,magazine,in_hand', 'ammo89=type,rounds').
pub(crate) fn snapshot89() -> String {
    let mut out = String::from("weap89v=1\n");
    let hand = crate::sr2_gun70::peek75();
    let mut reserve: Vec<(String, u32)> = INV.with(|i| i.borrow().reserve.iter().map(|(k, v)| (k.clone(), *v)).collect());
    if let Some((n, ammo, Some(r), at)) = hand.as_ref() {
        out.push_str(&format!("weap89={n},{ammo},1\n"));
        let at = at.to_ascii_lowercase();
        if let Some(x) = reserve.iter_mut().find(|x| x.0 == at) { x.1 = *r; } else { reserve.push((at, *r)); }
    }
    INV.with(|i| {
        let inv = i.borrow();
        for h in inv.slots.values() {
            if h.inf || hand.as_ref().is_some_and(|x| x.0.eq_ignore_ascii_case(&h.st.name)) { continue; }
            out.push_str(&format!("weap89={},{},0\n", h.st.name, h.ammo));
        }
    });
    reserve.sort();
    for (at, r) in reserve { if r > 0 { out.push_str(&format!("ammo89={at},{r}\n")); } }
    out
}

/// state89: apply a save's inventory text. False = the save has no inventory block (older save) -> inventory left as it is.
/// The weapon table loads on a thread: the restore waits in RESTORE89 until frame75 has the table.
pub(crate) fn restore89(text: &str) -> bool {
    if !text.lines().any(|l| l.trim() == "weap89v=1") { return false; }
    reset89();
    let mut guns = Vec::new();
    let mut ammo = Vec::new();
    for l in text.lines() {
        if let Some(v) = l.trim().strip_prefix("weap89=") {
            let f: Vec<&str> = v.split(',').map(str::trim).collect();
            if f.len() >= 2 && !f[0].is_empty() { guns.push((f[0].to_string(), f[1].parse().unwrap_or(0), f.get(2).is_some_and(|x| *x == "1"))); }
        } else if let Some(v) = l.trim().strip_prefix("ammo89=") && let Some((a, r)) = v.split_once(',') && let Ok(r) = r.trim().parse() {
            ammo.push((a.trim().to_ascii_lowercase(), r));
        }
    }
    log::info!("state89: save inventory {guns:?} ammo {ammo:?} (applied when the weapon table is loaded)");
    RESTORE89.with(|r| *r.borrow_mut() = Some((guns, ammo)));
    true
}

/// state89 (frame75, table loaded): apply a pending save inventory.
fn restore_pending89(t: &Table) {
    let Some((guns, ammo)) = RESTORE89.with(|r| r.borrow_mut().take()) else { return };
    INV.with(|i| {
        let mut inv = i.borrow_mut();
        let inv = &mut *inv;
        let mut hand = None;
        for (n, mag, held) in &guns {
            let Some(st) = t.stats.get(&n.to_ascii_lowercase()).cloned() else { log::warn!("state89: saved weapon {n} not in weapons.xtbl"); continue };
            let slot = st.slot.clone();
            let ammo = (*mag).min(st.mag75());
            if *held { hand = Some(slot.clone()); }
            inv.slots.insert(slot, Held { st, ammo, inf: false });
        }
        for (a, r) in &ammo { inv.reserve.insert(a.clone(), *r); }
        if let Some(slot) = hand && let Some(h) = inv.slots.get(&slot) {
            let r = inv.reserve.get(&h.st.ammo_type.to_ascii_lowercase()).copied().unwrap_or(0);
            crate::sr2_gun70::draw75(h.st.clone(), h.ammo, Some(r));
            inv.cur = Some(slot);
        }
        inv.show = 0.0;
        log::info!("state89: save inventory applied: slots {:?} reserve {:?} hand {:?}", inv.slots.iter().map(|(s, h)| format!("{s}:{} {}", h.st.name, h.ammo)).collect::<Vec<_>>(), inv.reserve, inv.cur);
    });
}
