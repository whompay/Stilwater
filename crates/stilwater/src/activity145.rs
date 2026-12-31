// SPDX-License-Identifier: Apache-2.0
//! act145 (#254): SR1 activities - tables, generated missions, scoring, progress. The running part (start marker,
//! prompt, judge, HUD) is act145_app.rs. See docs/agent_notes/act145.md.
//!
//! An activity level is turned into a RETAIL-FORMAT mission (id `act145`, like mission_creator.rs cm144): a small Lua
//! file with retail natives only + a `.cts` with retail navpoints + a few string lines. The normal story-mission
//! runtime plays it (cutscene, waypoint, markers, spawned target / car, MISSION COMPLETED screen, reward).
//! The story mission that was armed before is put aside untouched and put back when the activity is over.
//!
//! VERIFIED (retail tables in the packfiles): the instances, start / delivery navpoints, hit list (name, character,
//! variant, weapon, district, cash, respect), chop shop list (car type, district, cash, respect), insurance fraud levels
//! (goal, duration, cash, respect, number of areas), scoring areas (centre, radius 100), fraud_globals multipliers,
//! all ACT_* texts, the intro cutscenes and the final unlockables.
//! GUESSED: the spot where each target / car stands (retail spawns them as traffic / peds in the district; we use a
//! retail navpoint of that district, see HIT_NAV / CHOP_NAV), one target at a time in list order, the weapon is handed
//! to the player, the fraud money formula (how the retail multipliers are combined).
use glam::Vec3;
use std::collections::BTreeMap;
use std::sync::Mutex;

pub const ID: &str = "act145";

/// STILWATER_ACT145=0 = no activities (old).
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ACT145").map_or(true, |v| v.trim() != "0"))
}
/// Chop Shop + Insurance Fraud: act149 played both start -> reward / fail in the game (jobs scene12 14104-14105):
/// default ON now (+ their map / radar icons). STILWATER_ACTMORE149=0 = old (off unless STILWATER_ACTMORE145=1).
pub fn more() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ACTMORE145").is_ok_and(|v| v.trim() == "1") || std::env::var("STILWATER_ACTMORE149").map_or(true, |v| v.trim() != "0"))
}
/// act149 (#254): Mayhem (retail Vandalism, *_vandal01). STILWATER_MAYHEM149=0 = old (no Mayhem).
pub fn mayhem149_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on() && std::env::var("STILWATER_MAYHEM149").map_or(true, |v| v.trim() != "0"))
}
/// act149: GUESSED value of one knocked / broken street object = the most common retail level_objects.xtbl
/// Vandalism_value (300 in 181 of its 252 rows, VERIFIED); the knock counter does not say which object it was.
pub const PROP_VALUE: i64 = 300;
static VVALUES: Mutex<Vec<(String, i64)>> = Mutex::new(Vec::new());
static OVALUES: Mutex<Vec<(String, i64)>> = Mutex::new(Vec::new());
/// play150 MAYVAL150 (#254): Mayhem money of a destroyed street object = its retail level_objects.xtbl Vandalism_value (mailbox
/// $1000, dumpster $2000, hydrant $2500 ...; VERIFIED table, 250 rows). STILWATER_MAYVAL150=0 = old flat $300.
pub fn object_value150(row: &str) -> i64 {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if row.is_empty() || !*ON.get_or_init(|| std::env::var("STILWATER_MAYVAL150").map_or(true, |v| v.trim() != "0")) { return PROP_VALUE; }
    OVALUES.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(n, _)| n.eq_ignore_ascii_case(row.trim())).map_or(PROP_VALUE, |x| x.1)
}
/// act149: retail vehicles.xtbl Vandalism_value (VERIFIED) of a traffic car resource (sr2_ prefix / trailing variant
/// digits stripped); unknown cars: the same family (car_4dr_ ...) average, else 5000 (GUESSED).
pub fn vandal_value(res: &str) -> i64 { value_of(&VVALUES, res) }
fn value_of(list: &Mutex<Vec<(String, i64)>>, res: &str) -> i64 {
    let v = list.lock().unwrap_or_else(|e| e.into_inner());
    let r = res.trim().to_ascii_lowercase();
    let r = r.strip_prefix("sr2_").unwrap_or(&r);
    if let Some(x) = v.iter().find(|(n, _)| n == r) { return x.1; }
    let stem = r.trim_end_matches(|c: char| c.is_ascii_digit());
    let same: Vec<i64> = v.iter().filter(|(n, _)| n.trim_end_matches(|c: char| c.is_ascii_digit()) == stem).map(|x| x.1).collect();
    if !same.is_empty() { return same.iter().sum::<i64>() / same.len() as i64; }
    let fam: String = stem.split('_').take(2).collect::<Vec<_>>().join("_");
    let same: Vec<i64> = v.iter().filter(|(n, _)| n.starts_with(&fam)).map(|x| x.1).collect();
    if !same.is_empty() { return same.iter().sum::<i64>() / same.len() as i64; }
    5000
}
/// Mayhem weapon groups of a level (retail <Weapons> flags) -> weapons handed over (GUESSED pick of each group).
const VANDAL_WEAPONS: [(&str, &str); 6] = [("Shotgun", "pump_action_shotgun"), ("SMG", "tec9"), ("Pistol", "beretta"), ("Rifle", "ak47"), ("RPG", "rpg_launcher"), ("Thrown", "molotov")];
const VANDAL_IDS: [&str; 3] = ["lc_vandal01", "vk_vandal01", "wr_vandal01"];

pub fn parse_vandal_levels(x: &str) -> Vec<Level> {
    body(x).split("<Level>").skip(1).map(|b| {
        let b = &b[..b.find("</Level>").unwrap_or(b.len())];
        let w = tag_block(b, "Weapons");
        Level {
            goal: num(b, "Destruction_goal") as i64, duration: num(b, "Duration"), cash: num(b, "Cash_Award") as i64, respect: num(b, "Props_Award") as i64,
            mods: VANDAL_WEAPONS.iter().filter(|(g, _)| tag(w, g) == Some("true")).map(|(_, n)| (*n).to_owned()).collect(), spots: 1, ..Default::default()
        }
    }).collect()
}
fn tag_block<'a>(b: &'a str, t: &str) -> &'a str {
    let (o, c) = (format!("<{t}>"), format!("</{t}>"));
    match (b.find(&o), b.find(&c)) { (Some(s), Some(e)) if e > s => &b[s..e], _ => "" }
}

static CS149: Mutex<Vec<(String, Vec3)>> = Mutex::new(Vec::new());
/// act149: game-space start navpoint of the activity whose intro cutscene is `stem` (cutscene/def.rs slate fallback).
/// STILWATER_CSANCHOR149=0 = old (slate left at the world origin).
pub fn cs_anchor149(stem: &str) -> Option<Vec3> {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("STILWATER_CSANCHOR149").map_or(true, |v| v.trim() != "0")) { return None; }
    let s = stem.to_ascii_lowercase();
    CS149.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(c, _)| *c == s).map(|x| x.1)
}

/// Respect per full bar = the price of one story mission (mission_global.lua MISSION_REQUIRED_PROPS = 2000, VERIFIED).
pub const RESPECT_BAR: i32 = 2000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind { Hitman, Chop, Fraud, Mayhem, Race, Hijack, Drug }

impl Kind {
    /// retail `ACT_<kind>_START` = "start Hitman".
    pub fn start_tag(self) -> &'static str { match self { Kind::Hitman => "ACT_HITMAN_START", Kind::Chop => "ACT_CHOP_SHOP_START", Kind::Fraud => "ACT_FRAUD_START", Kind::Mayhem => "ACT_VANDALISM_START", Kind::Race => "ACT_RACING_START", Kind::Hijack => "ACT_HIJACKING_START", Kind::Drug => "ACT_TRAFFICKING_START" } }
    pub fn name(self) -> &'static str { match self { Kind::Hitman => "Hitman", Kind::Chop => "Chop Shop", Kind::Fraud => "Insurance Fraud", Kind::Mayhem => "Mayhem", Kind::Race => "Racing", Kind::Hijack => "Hijacking", Kind::Drug => "Drug Trafficking" } }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place { pub pos: Vec3, pub yaw: f32 }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Level {
    /// Hitman: target name; Chop Shop: car display name.
    pub name: String,
    /// Hitman: character type; Chop Shop: vehicle type.
    pub ty: String,
    pub variant: String,
    pub weapon: String,
    /// Chop Shop: retail modification the shop asks for (shown nowhere as a requirement yet: our garages cannot fit it).
    pub mods: Vec<String>,
    pub district: String,
    pub cash: i64,
    pub respect: i64,
    /// Hitman / Chop Shop: where the target / car stands (GUESSED pick of a retail navpoint).
    pub at: Place,
    /// Fraud.
    pub goal: i64,
    pub duration: f32,
    pub spots: usize,
    /// act176: Racing.
    pub race: Option<std::sync::Arc<crate::race176::Race>>,
    /// act176: Hijacking.
    pub hijack: Option<std::sync::Arc<crate::hijack176::Hijack>>,
    /// act178: Drug Trafficking.
    pub drug: Option<std::sync::Arc<crate::traffick178::Drug>>,
}

#[derive(Clone, Debug)]
pub struct Activity {
    pub id: String,
    pub kind: Kind,
    /// Resolved display name, e.g. "Chinatown Hitman".
    pub title: String,
    pub start: Place,
    pub delivery: Vec3,
    pub cutscene: String,
    pub unlocks: Vec<String>,
    pub levels: Vec<Level>,
    /// Fraud scoring areas: centre, radius.
    pub areas: Vec<(Vec3, f32)>,
    /// Fraud: where a failed run puts the player (retail Warp_Location).
    pub warp: Option<Place>,
}

/// GUESSED: level -> (cts file, navpoint) where the target stands; every navpoint is retail and lies in the target's
/// retail Display_District (checked offline with the retail hood polygons). Targets without a district (Jackie the
/// paramedic, Bill the FBI man, John the SWAT man) stand in their contact's part of town.
const HIT_NAV: [(&str, [(&str, &str); 8]); 3] = [
    ("lc_hitman01", [("lc_hitman01", "lc_hitman01_$n_L6_mark_0000"), ("lc_hitman01", "lc_hitman01_$n_L2_mark_0000"), ("lc_hitman01", "lc_hitman01_$n_L5_mark_0000"), ("lc_hitman01", "lc_hitman01_$n_L3_mark_0000"),
        ("lc_hitman01", "lc_hitman01_$n_L6_mark_0002"), ("lc_hitman01", "lc_hitman01_$n_L6_mark_0001"), ("lc_hitman01", "lc_hitman01_$n_L7_mark_0000"), ("lc_hitman01", "lc_hitman01_$n_L8_mark_0000")]),
    ("vk_hitman01", [("vk_hitman01", "vk_hitman01_$n_L2_mark_0000"), ("vk_drug01", "vk_drug01_$L3_buyer1"), ("vk_drug01", "vk_drug01_$L2_buyer2"), ("vk_hitman01", "vk_hitman01_$n_L6_mark_0000"),
        ("vk_hitman01", "vk_hitman01_$n_L7_mark_0000"), ("vk_hitman01", "vk_hitman01_$n_L1_mark_0000"), ("vk_hitman01", "vk_hitman01_$n_L8_mark_0000"), ("vk_drug01", "vk_drug01_$L2_buyer3")]),
    ("wr_hitman01", [("wr_hitman01", "wr_hitman01_$n_l1_t001"), ("wr_drug01", "wr_drug01_$L6_buyer1"), ("wr_hitman01", "wr_hitman01_L7_mark000"), ("wr_drug01", "wr_drug01_$L1_buyer1"),
        ("wr_hitman01", "wr_hitman01_$n_l4_t000"), ("wr_hitman01", "wr_hitman01_L8_mark000"), ("wr_drug01", "wr_drug01_$L6_buyer2"), ("wr_hitman01", "wr_hitman01_$n_l2_t001")]),
];
/// GUESSED: level -> retail parking lot spot (parking.cts) in the car's retail Display_District.
const CHOP_NAV: [(&str, [&str; 8]); 3] = [
    ("lc_chop01", ["parking_c$parking215", "parking_c$parking194", "parking_c$parking188", "parking_c$parking189", "parking_c$parking255", "parking_c$parking258", "parking_c$parking194", "parking_c$parking214"]),
    ("vk_chop01", ["parking_a$parking085", "parking_a$parking042", "parking_$parking004", "parking_a$parking082", "parking_a$parking061", "parking_a$parking000", "parking_$parking002", "parking_a$parking062"]),
    ("wr_chop01", ["parking_c$parking084", "parking_c$parking215", "parking_c$parking113", "parking_a$parking082", "parking_c$parking117", "parking_b$parking027", "parking_c$parking109", "parking_c$parking110"]),
];
const FRAUD_IDS: [&str; 3] = ["lc_fraud01", "vk_fraud01", "wr_fraud01"];

/// "$15,000".
pub fn money(v: i64) -> String {
    let d = v.abs().to_string();
    let mut s = String::new();
    for (i, c) in d.chars().enumerate() { if i > 0 && (d.len() - i) % 3 == 0 { s.push(','); } s.push(c); }
    format!("{}${s}", if v < 0 { "-" } else { "" })
}

// ---------------------------------------------------------------- tables

fn tag<'a>(b: &'a str, t: &str) -> Option<&'a str> {
    let o = format!("<{t}>");
    let s = b.find(&o)? + o.len();
    let e = b[s..].find("</")? + s;
    Some(b[s..e].trim())
}
fn num(b: &str, t: &str) -> f32 { tag(b, t).and_then(|v| v.parse().ok()).unwrap_or(0.0) }
fn txt(b: &str, t: &str) -> String { tag(b, t).unwrap_or("").to_owned() }
/// The data part of an xtbl (without the TableDescription, which repeats every element name).
fn body(x: &str) -> &str { &x[..x.find("<TableDescription>").unwrap_or(x.len())] }

pub fn parse_hit_list(x: &str) -> Vec<Level> {
    body(x).split("<Target>").skip(1).map(|b| Level {
        name: txt(b, "Target_name"), ty: txt(b, "Target_char_info"), variant: txt(b, "Target_variant"), weapon: txt(b, "Target_weapon"),
        district: txt(b, "Display_District"), cash: num(b, "Target_cash") as i64, respect: num(b, "Target_respect") as i64, ..Default::default()
    }).collect()
}

pub fn parse_chop_list(x: &str) -> Vec<Level> {
    body(x).split("<Vehicle>").skip(1).map(|b| {
        let b = &b[..b.find("</Vehicle>").unwrap_or(b.len())];
        let name = txt(b, "DebugText");
        Level {
            name: name.split(" with ").next().unwrap_or("").trim().to_owned(), ty: txt(b, "Type"),
            mods: ["DisplayText1", "DisplayText2"].iter().filter_map(|t| tag(b, t)).filter(|v| !v.is_empty()).map(str::to_owned).collect(),
            district: txt(b, "Display_District"), cash: num(b, "Cash") as i64, respect: num(b, "Respect") as i64, ..Default::default()
        }
    }).collect()
}

pub fn parse_fraud_levels(x: &str) -> Vec<Level> {
    body(x).split("<Level>").skip(1).map(|b| Level {
        goal: num(b, "Goal") as i64, duration: num(b, "Duration"), cash: num(b, "Cash_Award") as i64, respect: num(b, "Props_Award") as i64,
        spots: num(b, "Max_Spots").max(1.0) as usize, ..Default::default()
    }).collect()
}

fn unlocks(x: &str) -> Vec<String> {
    let b = body(x);
    b.match_indices("<Unlockable").filter_map(|(i, _)| { let r = &b[i..]; let s = r.find('>')? + 1; let e = r[s..].find('<')? + s; let v = r[s..e].trim(); (!v.is_empty()).then(|| v.to_owned()) }).collect()
}

/// retail Display_District -> US_Strings DISTRICT_* (the retail map names).
pub fn district_tag(d: &str) -> String {
    match d.trim().to_ascii_lowercase().as_str() {
        "docks and warehouses" => "DISTRICT_DOCKS_AND_WAREHOUSES".into(),
        "freeway" => "CHOP_SHOP_DISPLAY_DISTRICT_FREEWAY".into(),
        "" => "CHOP_SHOP_DISPLAY_DISTRICT_UNKNOWN".into(),
        o => format!("DISTRICT_{}", o.to_ascii_uppercase().replace(' ', "_")),
    }
}

/// Read every activity this engine can play from the packfiles.
pub fn load(read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Vec<Activity> {
    use crate::mission::defs::{MissionDefs, Strings};
    let strings = read("US_Strings.txt").map(|b| Strings::parse(&b)).unwrap_or_default();
    let mut navs = MissionDefs::default();
    for f in ["parking", "lc_hitman01", "vk_hitman01", "wr_hitman01", "lc_chop01", "vk_chop01", "wr_chop01", "lc_fraud01", "vk_fraud01", "wr_fraud01", "vk_drug01", "wr_drug01", "lc_vandal01", "vk_vandal01", "wr_vandal01"] {
        match read(&format!("{f}.cts")).map(|b| navs.add_cts(&b)) { Some(Ok(())) => {} e => log::warn!("act145: {f}.cts: {e:?}") }
    }
    let at = |n: &str| navs.nav(n).map(|v| Place { pos: v.pos, yaw: v.engine_yaw() });
    let name = |d: &str| strings.resolve(&district_tag(d));
    let mut out = Vec::new();
    for (id, list) in HIT_NAV {
        let Some(x) = read(&format!("{id}.xtbl")).map(|b| String::from_utf8_lossy(&b).into_owned()) else { continue };
        let Some(start) = at(&format!("{id}_$activate")) else { log::warn!("act145: {id}: no start navpoint"); continue };
        let mut levels = parse_hit_list(&x);
        for (l, (_, nav)) in levels.iter_mut().zip(list) {
            match at(nav) { Some(p) => l.at = p, None => log::warn!("act145: {id}: no navpoint {nav}") }
            l.district = if l.district.is_empty() { String::new() } else { name(&l.district) };
        }
        out.push(Activity { id: id.into(), kind: Kind::Hitman, title: strings.resolve(&txt(body(&x), "DisplayName")), start, delivery: start.pos, cutscene: txt(body(&x), "Cutscene"), unlocks: unlocks(&x), levels, areas: vec![], warp: None });
    }
    for (id, list) in CHOP_NAV {
        let Some(x) = read(&format!("{id}.xtbl")).map(|b| String::from_utf8_lossy(&b).into_owned()) else { continue };
        let (Some(start), Some(del)) = (at(&format!("{id}_start")), at(&format!("{id}_delivery"))) else { log::warn!("act145: {id}: no start / delivery navpoint"); continue };
        let mut levels = parse_chop_list(&x);
        for (l, nav) in levels.iter_mut().zip(list) {
            match at(nav) { Some(p) => l.at = p, None => log::warn!("act145: {id}: no navpoint {nav}") }
            l.district = if l.district.is_empty() { String::new() } else { name(&l.district) };
            for m in &mut l.mods { *m = strings.resolve(m); }
        }
        out.push(Activity { id: id.into(), kind: Kind::Chop, title: strings.resolve(&txt(body(&x), "DisplayName")), start, delivery: del.pos, cutscene: txt(body(&x), "Cutscene"), unlocks: unlocks(&x), levels, areas: vec![], warp: None });
    }
    for id in FRAUD_IDS {
        let Some(x) = read(&format!("{id}.xtbl")).map(|b| String::from_utf8_lossy(&b).into_owned()) else { continue };
        let b = body(&x);
        let Some(start) = at(&txt(b, "Start_Location")) else { log::warn!("act145: {id}: no start navpoint"); continue };
        let areas = b.split("<Spot>").skip(1).filter_map(|s| Some((at(&txt(s, "Bonus_Center"))?.pos, num(s, "Bonus_Radius").max(10.0)))).collect();
        out.push(Activity { id: id.into(), kind: Kind::Fraud, title: "Insurance Fraud".into(), start, delivery: start.pos, cutscene: txt(b, "Cutscene"), unlocks: unlocks(&x), levels: parse_fraud_levels(&x), areas, warp: at(&txt(b, "Warp_Location")) });
    }
    if let Some(x) = read("level_objects.xtbl").map(|b| String::from_utf8_lossy(&b).into_owned()) { // play150 MAYVAL150
        crate::mission::mover185::level_objects(&x); // mover185: hit points + action sounds of moving objects
        let v: Vec<(String, i64)> = body(&x).split("<Vandalism_value>").collect::<Vec<_>>().windows(2).filter_map(|w| {
            let name = w[0].rsplit("<Name>").next()?.split("</Name>").next()?.trim().to_owned();
            Some((name, w[1].split('<').next()?.trim().parse::<f32>().ok()? as i64))
        }).collect();
        log::info!("play150: {} level object Vandalism_value rows", v.len());
        *OVALUES.lock().unwrap_or_else(|e| e.into_inner()) = v;
    }
    if let Some(x) = read("vehicles.xtbl").map(|b| String::from_utf8_lossy(&b).into_owned()) { // play150 FRAUD150
        let v: Vec<(String, i64)> = body(&x).split("<Vehicle>").skip(1).filter_map(|b| Some((tag(b, "Name")?.to_ascii_lowercase(), tag(b, "Value")?.trim().parse::<f32>().ok()? as i64))).collect();
        log::info!("play150: {} vehicle Value rows", v.len());
        *CVALUES.lock().unwrap_or_else(|e| e.into_inner()) = v;
    }
    if mayhem149_on() {
        if let Some(x) = read("vehicles.xtbl").map(|b| String::from_utf8_lossy(&b).into_owned()) {
            let v: Vec<(String, i64)> = body(&x).split("<Vehicle>").skip(1).filter_map(|b| Some((tag(b, "Name")?.to_ascii_lowercase(), tag(b, "Vandalism_value")?.parse::<f32>().ok()? as i64))).collect();
            log::info!("act149: {} vehicle Vandalism_value rows", v.len());
            *VVALUES.lock().unwrap_or_else(|e| e.into_inner()) = v;
        }
        for id in VANDAL_IDS {
            let Some(x) = read(&format!("{id}.xtbl")).map(|b| String::from_utf8_lossy(&b).into_owned()) else { continue };
            let b = body(&x);
            let Some(start) = at(&txt(b, "Start_Location")) else { log::warn!("act149: {id}: no start navpoint"); continue };
            let title = strings.resolve("MAP_ICON_MAYHEM");
            out.push(Activity { id: id.into(), kind: Kind::Mayhem, title: if title.is_empty() { "Mayhem".into() } else { title }, start, delivery: start.pos, cutscene: txt(b, "Cutscene"), unlocks: unlocks(&x), levels: parse_vandal_levels(&x), areas: vec![], warp: at(&txt(b, "Warp_Location")) });
        }
    }
    if crate::race176::on() { // act176: Racing
        for id in crate::race176::IDS {
            let (Some(x), Some(c)) = (read(&format!("{id}.xtbl")).map(|b| String::from_utf8_lossy(&b).into_owned()), read(&format!("{id}.cts")).map(|b| String::from_utf8_lossy(&b).into_owned())) else { continue };
            let mut rn = MissionDefs::default();
            if let Err(e) = rn.add_cts(c.as_bytes()) { log::warn!("race176: {id}.cts: {e:?}"); continue; }
            let nav = |n: &str| rn.nav(n).map(|v| Place { pos: v.pos, yaw: v.engine_yaw() });
            let b = body(&x);
            let Some(start) = nav(&txt(b, "Start_Location")) else { log::warn!("race176: {id}: no start navpoint"); continue };
            let mut levels = Vec::new();
            for l in b.split("<Level>").skip(1) {
                let l = &l[..l.find("</Level>").unwrap_or(l.len())];
                let Some(mut r) = crate::race176::parse(&c, &txt(l, "Name"), &nav) else { log::warn!("race176: {id}: no race {}", txt(l, "Name")); continue };
                r.foes = l.split("<OppElement>").skip(1).map(|o| crate::race176::Opponent { ty: txt(o, "Opponent"), name: txt(o, "DisplayName"), car: txt(o, "Vehicle"), skill: num(o, "Skill") }).collect();
                let head = l.split("<Opponents>").next().unwrap_or(l);
                levels.push(Level { name: txt(head, "DisplayName"), cash: num(l, "Cash_Award") as i64, respect: num(l, "Props_Award") as i64, at: r.start.at, goal: 1, duration: 1.0, race: Some(std::sync::Arc::new(r)), ..Default::default() });
            }
            let title = strings.resolve("MAP_ICON_RACING");
            out.push(Activity { id: id.into(), kind: Kind::Race, title: if title.is_empty() { "Racing".into() } else { title }, start, delivery: start.pos, cutscene: txt(b, "Cutscene"), unlocks: unlocks(&x), levels, areas: vec![], warp: None });
        }
    }
    if crate::hijack176::on() { // act176: Hijacking
        let names = read("vehicles.xtbl").map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let car = |ty: &str| body(&names).split("<Vehicle>").skip(1).find(|v| tag(v, "Name").is_some_and(|n| n.eq_ignore_ascii_case(ty))).and_then(|v| tag(v, "Display_Name")).filter(|n| !n.is_empty()).unwrap_or("car").to_owned();
        for id in crate::hijack176::IDS {
            let (Some(x), Some(c)) = (read(&format!("{id}.xtbl")).map(|b| String::from_utf8_lossy(&b).into_owned()), read(&format!("{id}.cts")).map(|b| String::from_utf8_lossy(&b).into_owned())) else { continue };
            let mut rn = MissionDefs::default();
            if let Err(e) = rn.add_cts(c.as_bytes()) { log::warn!("hijack176: {id}.cts: {e:?}"); continue; }
            let nav = |n: &str| rn.nav(n).map(|v| Place { pos: v.pos, yaw: v.engine_yaw() });
            let b = body(&x);
            let (Some(start), Some(back)) = (nav(&txt(b, "Start_Location")), nav(&txt(b, "Return_Location"))) else { log::warn!("hijack176: {id}: no start / return navpoint"); continue };
            let mut levels = crate::hijack176::levels(&x, &c, &nav);
            for l in &mut levels { l.name = strings.resolve(&car(&l.ty)); }
            let title = strings.resolve("MAP_ICON_HIJACKING");
            out.push(Activity { id: id.into(), kind: Kind::Hijack, title: if title.is_empty() { "Hijacking".into() } else { title }, start, delivery: back.pos, cutscene: txt(b, "Cutscene"), unlocks: unlocks(&x), levels, areas: vec![], warp: nav(&txt(b, "Warp_Location")) });
        }
    }
    if crate::respect178::on() { // act178
        let text = |n: &str| read(n).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        crate::respect178::load(&text("props.xtbl"), &text("customization_respect_levels.xtbl"));
    }
    if crate::traffick178::on() { // act178: Drug Trafficking
        let text = |n: &str| read(n).map(|b| String::from_utf8_lossy(&b).into_owned());
        let spawn = text("notoriety_spawn.xtbl").unwrap_or_default();
        for id in crate::traffick178::IDS {
            let (Some(x), Some(c)) = (text(&format!("{id}.xtbl")), text(&format!("{id}.cts"))) else { continue };
            let mut rn = MissionDefs::default();
            if let Err(e) = rn.add_cts(c.as_bytes()) { log::warn!("traffick178: {id}.cts: {e:?}"); continue; }
            let nav = |n: &str| rn.nav(n).map(|v| Place { pos: v.pos, yaw: v.engine_yaw() });
            let b = body(&x);
            let Some(start) = nav(&txt(b, "Start_Location")) else { log::warn!("traffick178: {id}: no start navpoint"); continue };
            let title = strings.resolve("MAP_ICON_DRUG_TRAFFICKING");
            out.push(Activity { id: id.into(), kind: Kind::Drug, title: if title.is_empty() { "Drug Trafficking".into() } else { title }, start, delivery: start.pos, cutscene: txt(b, "Cutscene"), unlocks: unlocks(&x), levels: crate::traffick178::levels(id, &x, &c, &spawn, &nav), areas: vec![], warp: None });
        }
    }
    *CS149.lock().unwrap_or_else(|e| e.into_inner()) = out.iter().filter(|a| !a.cutscene.is_empty()).map(|a| (a.cutscene.to_ascii_lowercase(), crate::mission::defs::engine_to_game(a.start.pos))).collect();
    for a in &out { log::info!("act145: {} {:?} at {:.1?}, {} levels, {} areas, unlocks {:?}", a.id, a.title, a.start.pos, a.levels.len(), a.areas.len(), a.unlocks); }
    out
}

// ---------------------------------------------------------------- generated mission

#[derive(Clone, Debug)]
pub struct Run { pub act: Activity, pub level: usize, pub cutscene: bool, pub last: bool }

impl Run {
    pub fn lv(&self) -> &Level { &self.act.levels[self.level] }

    pub fn objective(&self) -> String {
        let l = self.lv();
        let place = if l.district.is_empty() { String::new() } else { format!(" Last seen: {}.", l.district) };
        match self.act.kind {
            Kind::Hitman => format!("Kill <red>{}</red> with the {}.{place}", l.name, crate::combat::weapon_display125(&l.weapon)),
            Kind::Chop => format!("Steal a <green>{}</green> and bring it back.{place}", l.name),
            Kind::Fraud => format!("Earn {} before time runs out.", money(l.goal)), // ACT_FRAUD_GOAL
            Kind::Mayhem => format!("Do at least {} in property damage before the time runs out.", money(l.goal)), // ACT_VANDAL_START_2_MSG
            Kind::Race => "Take a car and go to the indicated start location.".into(), // ACT_RACING_GO_TO_START_MSG
            Kind::Hijack => "Reach the <green>target</green> before time runs out.".into(), // ACT_HIJACK_SEEKING_MSG
            Kind::Drug => "Protect the dealer while they make their deliveries.".into(), // ACT_TRAFFIC_PROTECT_M
        }
    }

    /// The level's .cts: retail navpoint positions, the target / the car.
    pub fn cts(&self) -> String {
        let nav = |n: &str, p: Place| {
            let g = crate::mission::defs::engine_to_game(p.pos);
            format!("$Navpoint:\t\"{ID}_{n}\"\r\n$Type:\t\"ground\"\r\n$Pos:\t<{:.3} {:.3} {:.3}>\r\n$Orient:\t[{:.4}]\r\n\r\n", g.x, g.y, g.z, -p.yaw)
        };
        let l = self.lv();
        let mut s = String::from("#Navpoints\r\n");
        // `act145_start_nav` is where a failed run puts the player back: only fraud has a retail warp point.
        if let Some(w) = self.act.warp.filter(|_| matches!(self.act.kind, Kind::Fraud | Kind::Mayhem | Kind::Hijack)) { s += &nav("start_nav", w); }
        s += &nav("goal_nav", Place { pos: self.act.delivery, yaw: 0.0 });
        if matches!(self.act.kind, Kind::Hitman | Kind::Chop | Kind::Race | Kind::Hijack | Kind::Drug) { s += &nav("target_nav", l.at); }
        for (i, a) in self.act.areas.iter().enumerate() { s += &nav(&format!("area{i}"), Place { pos: a.0, yaw: 0.0 }); }
        match self.act.kind {
            Kind::Hitman => {
                let ty = if l.variant.is_empty() { l.ty.clone() } else { format!("{}#{}", l.ty, l.variant) }; // the hit list's own look (retail variant "hitmanvar")
                s += &format!("#Humans\r\n$Human:\t\"{ID}_target\"\r\n$Char type:\t\"{}\"\r\n$Start nav:\t\"{ID}_target_nav\"\r\n+Group:\t\"{ID}_group\"\r\n\r\n#Groups\r\n$Group:\t\"{ID}_group\"\r\n\r\n", ty);
            }
            Kind::Chop => s += &format!("#Vehicles\r\n$Vehicle:\t\"{ID}_car\"\r\n$Vehicle type:\t\"{}\"\r\n$Start nav:\t\"{ID}_target_nav\"\r\n$Group:\t\"{ID}_group\"\r\n\r\n#Groups\r\n$Group:\t\"{ID}_group\"\r\n\r\n", l.ty),
            Kind::Fraud | Kind::Mayhem => {}
            Kind::Hijack => if let Some(h) = &l.hijack { s += &crate::hijack176::cts(ID, h); }, // act176
            Kind::Drug => if let Some(d) = &l.drug { s += &crate::traffick178::cts(ID, d, &nav); }, // act178
            Kind::Race => if let Some(r) = &l.race { // act176: every line of the unrolled race, the grid, the opponents
                for (i, p) in r.unrolled().iter().enumerate() { s += &nav(&format!("line{i}"), p.at); }
                let (mut v, mut h) = (String::from("#Vehicles\r\n"), String::from("#Humans\r\n"));
                for (i, o) in r.foes.iter().enumerate() {
                    let g = r.grid(i);
                    s += &nav(&format!("op{i}_nav"), g);
                    s += &nav(&format!("dr{i}_nav"), Place { pos: g.pos + Vec3::new(g.yaw.cos(), 0.0, -g.yaw.sin()) * 2.0, yaw: g.yaw });
                    v += &format!("$Vehicle:\t\"{ID}_op{i}\"\r\n$Vehicle type:\t\"{}\"\r\n$Start nav:\t\"{ID}_op{i}_nav\"\r\n$Group:\t\"{ID}_group\"\r\n\r\n", o.car);
                    h += &format!("$Human:\t\"{ID}_dr{i}\"\r\n$Char type:\t\"{}\"\r\n$Start nav:\t\"{ID}_dr{i}_nav\"\r\n+Team:\t\"Civilian\"\r\n+Group:\t\"{ID}_group\"\r\n\r\n", o.ty);
                }
                s += &v; s += &h;
                s += &format!("#Groups\r\n$Group:\t\"{ID}_group\"\r\n\r\n");
            },
        }
        s + "#End\r\n"
    }

    /// The level's script: retail natives / ug_lib wrappers only. act145_app.rs calls act145_win / act145_deliver.
    pub fn lua(&self) -> String {
        let l = self.lv();
        let mut s = format!("-- act145 generated: {} level {}\r\n", self.act.id, self.level + 1);
        s += &format!("function {ID}_init()\r\n\tmission_add(\"{ID}\", \"{ID}_unlock\", \"{ID}_cleanup\", \"{ID}_start_nav\", \"{ID}_start\", LC_MISSION_START_ICON, {}, {}, 0, \"{ID}_success\")\r\nend\r\n", l.cash, l.respect);
        s += &format!("function {ID}_unlock()\r\nend\r\nfunction {ID}_success()\r\n");
        if self.last { for u in &self.act.unlocks { s += &format!("\tunlockable_unlock(\"{u}\")\r\n"); } }
        s += &format!("end\r\nfunction {ID}_cleanup()\r\n\tobjective_text_clear()\r\n\tmission_waypoint_remove()\r\nend\r\n");
        s += &format!("function {ID}_win()\r\n\tobjective_text_clear()\r\n\tmission_end_success(\"{ID}\")\r\nend\r\n");
        s += &format!("function {ID}_start()\r\n");
        if self.cutscene && !self.act.cutscene.is_empty() { s += &format!("\tcutscene_play(\"{}\")\r\n", self.act.cutscene); }
        // walk up to the spot first: far chunks have no ground yet (retail $Stream Distance does the same)
        let approach = format!("\tmission_waypoint_add(\"{ID}_target_nav\")\r\n\tminimap_icon_add_navpoint(\"{ID}_target_nav\", MINIMAP_ICON_LOCATION)\r\n\tobjective_text(\"{ID}_obj\")\r\n\twhile (get_dist_char_to_nav(\"#PLAYER#\", \"{ID}_target_nav\") > 110) do\r\n\t\tdelay(0.5)\r\n\tend\r\n\tgroup_create(\"{ID}_group\", true)\r\n\tminimap_icon_remove_navpoint(\"{ID}_target_nav\")\r\n");
        match self.act.kind {
            Kind::Hitman => {
                s += &approach;
                s += &format!("\tmission_waypoint_remove()\r\n\tadd_marker_npc(\"{ID}_target\", MINIMAP_ICON_KILL, INGAME_EFFECT_KILL)\r\n\ton_death(\"{ID}_dead\", \"{ID}_target\")\r\nend\r\n");
                // act145_app.rs judges the kill first (wrong weapon = failure), then this ends the level.
                s += &format!("function {ID}_dead()\r\n\tmission_waypoint_remove()\r\n\tobjective_text(\"{ID}_killed\")\r\n\tdelay(2.5)\r\n\tmission_end_success(\"{ID}\")\r\nend\r\n");
            }
            Kind::Chop => {
                s += &approach;
                s += &format!("\tmission_waypoint_remove()\r\n\tadd_marker_vehicle(\"{ID}_car\", MINIMAP_ICON_PROTECT_ACQUIRE, INGAME_EFFECT_VEHICLE_PROTECT_ACQUIRE)\r\n\ton_vehicle_destroyed(\"{ID}_lost\", \"{ID}_car\")\r\nend\r\n");
                s += &format!("function {ID}_have()\r\n\tremove_marker_vehicle(\"{ID}_car\")\r\n\tmission_waypoint_add(\"{ID}_goal_nav\")\r\n\tadd_marker_navpoint(\"{ID}_goal_nav\", MINIMAP_ICON_LOCATION, INGAME_EFFECT_VEHICLE_LOCATION)\r\n\tobjective_text(\"ACT_CHOP_SHOP_DELIVER_CAR_MSG\")\r\nend\r\n");
                s += &format!("function {ID}_left()\r\n\tmission_waypoint_remove()\r\n\tremove_marker_navpoint(\"{ID}_goal_nav\")\r\n\tadd_marker_vehicle(\"{ID}_car\", MINIMAP_ICON_PROTECT_ACQUIRE, INGAME_EFFECT_VEHICLE_PROTECT_ACQUIRE)\r\n\tobjective_text(\"{ID}_back\")\r\nend\r\n");
                s += &format!("function {ID}_lost()\r\n\tdelay(1.5)\r\n\tmission_end_failure(\"{ID}\", \"{ID}_lost_msg\")\r\nend\r\n");
                s += &format!("function {ID}_deliver()\r\n\tremove_marker_navpoint(\"{ID}_goal_nav\")\r\n\tmission_waypoint_remove()\r\n\tobjective_text_clear()\r\n\tvehicle_hide(\"{ID}_car\")\r\n\tdelay(1)\r\n\tmission_end_success(\"{ID}\")\r\nend\r\n");
            }
            Kind::Mayhem => {
                // act149: act145_app.rs counts the damage, runs the timer and calls act145_win / fails the level.
                s += &format!("\tobjective_text(\"{ID}_obj\")\r\n\tmission_help_table_nag(\"ACT_VANDAL_IN_DISTRICT_MSG\")\r\nend\r\n");
                s += &format!("function {ID}_msg_how()\r\n\tmission_help_table_nag(\"ACT_VANDAL_START_3_MSG\")\r\nend\r\n");
            }
            Kind::Hijack => if let Some(h) = &l.hijack { s += &crate::hijack176::lua(ID, &approach, h); }, // act176
            Kind::Drug => if let Some(d) = &l.drug { s += &crate::traffick178::lua(ID, d); }, // act178
            Kind::Race => {
                // act176: race176_app.rs starts the race at the line, drives the opponents, calls act145_go / _cp<i> / _win
                s += &approach;
                let n = l.race.as_ref().map_or(0, |r| r.foes.len());
                for i in 0..n { s += &format!("\tcharacter_add_vehicle(\"{ID}_dr{i}\", \"{ID}_op{i}\", 0)\r\n"); }
                s += &format!("\t{ID}_show(\"{ID}_target_nav\")\r\n\tobjective_text(\"ACT_RACING_DRIVE_TO_BARRELS_MSG\")\r\nend\r\n{ID}_cur = nil\r\n");
                s += &format!("function {ID}_show(n)\r\n\tif {ID}_cur ~= nil then\r\n\t\tremove_marker_navpoint({ID}_cur)\r\n\t\tmission_waypoint_remove()\r\n\tend\r\n\t{ID}_cur = n\r\n\tmission_waypoint_add(n)\r\n\tadd_marker_navpoint(n, MINIMAP_ICON_LOCATION, INGAME_EFFECT_VEHICLE_LOCATION)\r\nend\r\n");
                s += &format!("function {ID}_go()\r\n\tobjective_text(\"ACT_RACING_GOAL\")\r\nend\r\n");
                for i in 0..l.race.as_ref().map_or(0, |r| r.lines.len() * r.laps as usize) { s += &format!("function {ID}_cp{i}()\r\n\t{ID}_show(\"{ID}_line{i}\")\r\nend\r\n"); }
            }
            Kind::Fraud => {
                s += &format!("\tobjective_text(\"ACT_FRAUD_GO_SCORING_AREA\")\r\n\tmission_help_table_nag(\"ACT_FRAUD_GO_GET_HURT\")\r\nend\r\n");
                s += &format!("function {ID}_go()\r\n\tobjective_text(\"ACT_FRAUD_GO_SCORING_AREA\")\r\nend\r\n");
                for i in 0..self.act.areas.len() {
                    s += &format!("function {ID}_to{i}()\r\n\tmission_waypoint_add(\"{ID}_area{i}\")\r\n\tminimap_icon_add_navpoint(\"{ID}_area{i}\", MINIMAP_ICON_LOCATION)\r\nend\r\nfunction {ID}_in{i}()\r\n\tmission_waypoint_remove()\r\n\tobjective_text(\"{ID}_obj\")\r\nend\r\nfunction {ID}_off{i}()\r\n\tmission_waypoint_remove()\r\n\tminimap_icon_remove_navpoint(\"{ID}_area{i}\")\r\nend\r\n");
                }
                for (f, t) in [("msg_goal", "act145_goal_msg"), ("msg_area", "ACT_FRAUD_IN_AREA"), ("msg_move", "ACT_FRAUD_CHANGE_LOCATION"), ("msg_no", "ACT_FRAUD_NO_SCORE"), ("msg_how", "ACT_FRAUD_GO_GET_HURT"), ("msg_where", "ACT_FRAUD_EARN_MONEY")] {
                    s += &format!("function {ID}_{f}()\r\n\tmission_help_table_nag(\"{t}\")\r\nend\r\n");
                }
            }
        }
        s
    }

    pub fn strings(&self) -> Vec<(String, String)> {
        let l = self.lv();
        let sub = if self.act.kind == Kind::Chop { "Vehicle Delivered" } else { "Completed" }; // CHOP_SHOP_SUCCESS_SUB_TEXT / ACTIVITY_SUCCESS_SUB_TEXT
        vec![
            (format!("MSN_{ID}_DISPLAY_NAME"), self.act.title.clone()),
            ("MISSION_SUCCESS_SUB_TEXT".into(), sub.into()),
            ("MISSION_FAILURE_SUB_TEXT".into(), "FAILED".into()), // ACTIVITY_FAILURE_SUB_TEXT
            (format!("{ID}_obj"), self.objective()),
            (format!("{ID}_killed"), format!("You killed {}.", l.name)), // HITMAN_SUCCESS
            (format!("{ID}_wrong"), "The target wasn't killed as ordered.".into()), // ACT_HITMAN_KILL WRONG_MSG without the bonus sentence
            (format!("{ID}_lost_msg"), "The car you needed was destroyed.".into()), // GUESSED text
            (format!("{ID}_back"), "Get back in the <green>car</green>.".into()), // ACT_TRAFFIC_NOT_IN_VEHICLE wording
            (format!("{ID}_goal_msg"), format!("Earn {} before time runs out.", money(l.goal))),
        ]
    }
}

static ACTIVE: Mutex<Option<Run>> = Mutex::new(None);
pub fn register(r: Option<Run>) { *ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = r; }

/// Mission::new hook: serves the generated files for `act145`; every other mission gets `src` back unchanged.
pub fn wrap(name: &str, src: crate::mission::script::Source) -> crate::mission::script::Source {
    if !name.eq_ignore_ascii_case(ID) { return src; }
    let Some(r) = ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).clone() else { return src };
    let (lua, cts, strings) = (r.lua().into_bytes(), r.cts().into_bytes(), r.strings());
    std::rc::Rc::new(move |n: &str| {
        if n.eq_ignore_ascii_case(&format!("{ID}.lua")) { return Some(lua.clone()); }
        if n.eq_ignore_ascii_case(&format!("{ID}.cts")) { return Some(cts.clone()); }
        if n.eq_ignore_ascii_case("US_Strings.txt") {
            let b = src(n).unwrap_or_default();
            let mut text = if b.len() >= 2 && b[0] == 0xFF && b[1] == 0xFE {
                String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
            } else { b.iter().map(|&x| x as char).collect() };
            for (k, v) in &strings { text.push_str(&format!("\r\n{k}={v}")); }
            text.push_str("\r\n");
            let mut out = vec![0xFF, 0xFE];
            for u in text.encode_utf16() { out.extend_from_slice(&u.to_le_bytes()); }
            return Some(out);
        }
        src(n)
    })
}

// ---------------------------------------------------------------- progress (saved)

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Done { pub mask: u32, pub cash: i64, pub respect: i32 }

/// Total respect earned + completed levels per activity. Reset by a new game, stored in the save's (already existing,
/// so far empty) activity records: an old save simply has none.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Progress { pub respect: i32, pub done: BTreeMap<String, Done>, /** act176: respect used for story missions (respect176.rs, only with the lock on) */ pub spent: i32 }

static PROGRESS: Mutex<Progress> = Mutex::new(Progress { respect: 0, done: BTreeMap::new(), spent: 0 });
pub fn progress() -> Progress { PROGRESS.lock().unwrap_or_else(|e| e.into_inner()).clone() }
pub fn set_progress(p: Progress) { *PROGRESS.lock().unwrap_or_else(|e| e.into_inner()) = p; }

impl Progress {
    pub fn complete(&mut self, id: &str, level: usize, cash: i64, respect: i64) {
        self.respect = self.respect.saturating_add(respect as i32);
        let d = self.done.entry(id.to_owned()).or_default();
        d.mask |= 1 << level.min(31);
        d.cash += cash;
        d.respect += respect as i32;
    }
    /// First level not done yet (None = all done).
    pub fn next(&self, id: &str, n: usize) -> Option<usize> { let m = self.done.get(id).map_or(0, |d| d.mask); (0..n).find(|i| m & (1 << i) == 0) }
    pub fn count(&self, id: &str) -> u32 { self.done.get(id).map_or(0, |d| d.mask.count_ones()) }
    /// Fill of the HUD respect arc.
    pub fn balance(&self) -> i32 { (self.respect - self.spent).max(0) }
    /// act178: full respect bars (= missions that can be started).
    pub fn bars(&self) -> i32 { self.balance() / RESPECT_BAR }
    pub fn bar(&self) -> f32 {
        if crate::respect178::on() { return (self.balance() % RESPECT_BAR) as f32 / RESPECT_BAR as f32; } // act178: VERIFIED sub_822DD948, the full bars are the 'x2' text
        if crate::respect176::lock_on() { return (self.balance() as f32 / RESPECT_BAR as f32).min(1.0); } // act176: full = a mission can be started
        (self.respect.max(0) % RESPECT_BAR) as f32 / RESPECT_BAR as f32 }
}

const SPENT_ID: &str = "respect_spent"; // act176
/// saves.rs snapshot hook.
pub fn to_save(g: &mut crate::savefile::SaveGame) {
    let p = progress();
    g.total_respect = p.respect;
    g.activities = p.done.iter().map(|(id, d)| crate::savefile::ActivityRecord { id: id.clone(), completed_tiers: d.mask, best_tier: d.mask.count_ones() as u8, cash_earned: d.cash, props_earned: d.respect }).collect();
    // act176: an extra record only once respect was used, so other saves stay as they were
    if p.spent != 0 { g.activities.push(crate::savefile::ActivityRecord { id: SPENT_ID.into(), completed_tiers: 0, best_tier: 0, cash_earned: 0, props_earned: p.spent }); }
}
/// saves.rs apply hook.
pub fn from_save(g: &crate::savefile::SaveGame) {
    set_progress(Progress { respect: g.total_respect, spent: g.activities.iter().find(|a| a.id == SPENT_ID).map_or(0, |a| a.props_earned), done: g.activities.iter().filter(|a| a.id != SPENT_ID).map(|a| (a.id.clone(), Done { mask: a.completed_tiers, cash: a.cash_earned, respect: a.props_earned })).collect() });
}

// ---------------------------------------------------------------- insurance fraud money

/// One dive: everything from going limp until the player stands up.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Dive {
    /// Crush damage collected (speed change in mph x Crush_Damage_Per_Speed).
    pub damage: f32,
    /// Fastest car that hit the limp body (m/s); 0 = none.
    pub car: f32,
    pub air_ms: f32,
    pub witnesses: u32,
    pub cop: bool,
    pub distance: f32,
    /// play150 FRAUD150: contact money so far (contact150), scoring contacts in a row, value of the best car that hit, emergency car.
    pub base: f32,
    pub combo: u32,
    pub value: i64,
    pub civil: bool,
    /// time since the player went limp (ms).
    pub t_ms: f32,
}

/// play150 FRAUD150 (#254 'fraud payout too high'): the retail money rules, decoded from the exe (sub_821BB7C0 contact,
/// sub_821BB948 multipliers, sub_821BC090 payout; constants = fraud_globals.xtbl, all VERIFIED). STILWATER_FRAUD150=0 = old (GUESSED).
/// - contact: damage = normal speed (m/s) x Crush 0.875 x mass bonus; money = 1.25 x damage x (1 + 2 x (1 - t/1000 ms)) x body part.
/// - payout = floor(sum) x product of WHOLE-number multipliers (each floor(max x share), at least 1): car VALUE / $10,000 x 4,
///   air / 1.7 s x 3, witnesses / 7 x 4 (30 m, looking at you), cop 2, distance / 60 m x 4, emergency car 2, contacts in a row.
pub fn fraud150_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FRAUD150").map_or(true, |v| v.trim() != "0"))
}
const DELAY_MULT: f32 = 2.0;
const MAX_DELAY_MS: f32 = 1000.0;
/// Body_Multipliers head 2.5 + chest 1.5 + groin 2.5 + one arm 1 + one leg 1. Retail pays per limb contact; our limp body reports one
/// hit for all of it, so a hit counts as these five parts (GUESSED).
const BODY_SUM: f32 = 8.5;

/// Money of one hit of the limp body at `v` m/s; `kg` = the car (None = ground / wall: no mass bonus).
pub fn contact150(v: f32, kg: Option<f32>, t_ms: f32) -> f32 {
    let base = MONEY_CONVERSION * v.abs() * CRUSH_PER_SPEED * kg.filter(|k| *k > MASS_MIN.1).map_or(1.0, mass_mult);
    if base < 1.0 { return 0.0; } // Min_Money
    base * (1.0 + DELAY_MULT * (1.0 - t_ms / MAX_DELAY_MS).max(0.0)) * BODY_SUM
}

/// Contacts above Min_Combo_Money raise the combo (retail counts them in a row).
pub fn combo150(v: f32, kg: Option<f32>) -> bool { MONEY_CONVERSION * v.abs() * CRUSH_PER_SPEED * kg.filter(|k| *k > MASS_MIN.1).map_or(1.0, mass_mult) > MIN_COMBO }

fn dive_money150(d: &Dive) -> (i64, Vec<(&'static str, i32)>) {
    let whole = |max: f32, t: f32| (max * t.clamp(0.0, 1.0)).floor().max(1.0) as i64;
    let veh = whole(VEHICLE_MULT, d.value as f32 / 10_000.0);
    let air = whole(AIR_MULT, d.air_ms / AIR_MAX_MS);
    let wit = whole(WITNESS_MULT, d.witnesses as f32 / WITNESS_MAX);
    let cop = if d.cop { COP_MULT as i64 } else { 1 };
    let dist = whole(DISTANCE_MULT, d.distance / DISTANCE_MAX);
    let civil = if d.civil { 2 } else { 1 };
    let m = d.base.floor() as i64 * veh * air * wit * cop * dist * civil * d.combo.max(1) as i64;
    let b = [("ACT_FRAUD_BONUS_VEHICLE", veh), ("ACT_FRAUD_BONUS_AIR_TIME", air), ("ACT_FRAUD_BONUS_WITNESS", wit), ("ACT_FRAUD_BONUS_COP_WITNESS", cop), ("ACT_FRAUD_BONUS_DISTANCE", dist)]
        .into_iter().filter(|x| x.1 >= 2).map(|x| (x.0, x.1 as i32)).collect();
    (m, b)
}

static CVALUES: Mutex<Vec<(String, i64)>> = Mutex::new(Vec::new());
/// Retail vehicles.xtbl Value of a car (VERIFIED field of the fraud vehicle bonus); same name rules as `vandal_value`.
pub fn car_value150(res: &str) -> i64 { value_of(&CVALUES, res) }

/// fraud_globals.xtbl, all values VERIFIED.
const DAMAGE_MULT: f32 = 1.2;
const MONEY_CONVERSION: f32 = 1.25;
pub const CRUSH_PER_SPEED: f32 = 0.875;
const VEHICLE_MULT: f32 = 4.0;
const AIR_MULT: f32 = 3.0;
const AIR_MAX_MS: f32 = 1700.0;
const WITNESS_MULT: f32 = 4.0;
const WITNESS_MAX: f32 = 7.0;
const COP_MULT: f32 = 2.0;
const DISTANCE_MULT: f32 = 4.0;
const DISTANCE_MAX: f32 = 60.0;
const MASS_MIN: (f32, f32) = (2.0, 500.0);
const MASS_MAX: (f32, f32) = (6.0, 6000.0);
const MIN_COMBO: f32 = 10.0;
/// GUESSED overall scale so that a good car hit pays a few thousand (level 1 asks for $15,000 in 3 minutes).
const SCALE: f32 = 2.0;

fn ramp(max: f32, t: f32) -> f32 { 1.0 + (max - 1.0) * t.clamp(0.0, 1.0) }

/// Mass multiplier of the hitting car (kg), VERIFIED end points, linear in between (GUESSED).
pub fn mass_mult(kg: f32) -> f32 { MASS_MIN.0 + (MASS_MAX.0 - MASS_MIN.0) * ((kg - MASS_MIN.1) / (MASS_MAX.1 - MASS_MIN.1)).clamp(0.0, 1.0) }

/// (money, bonus lines). GUESSED: the retail multipliers are simply multiplied, each growing linearly to its maximum.
pub fn dive_money(d: &Dive) -> (i64, Vec<(&'static str, i32)>) {
    if fraud150_on() { return dive_money150(d); }
    dive_money_old(d)
}
fn dive_money_old(d: &Dive) -> (i64, Vec<(&'static str, i32)>) {
    let veh = if d.car > 0.0 { ramp(VEHICLE_MULT, d.car / 20.0) } else { 1.0 };
    let air = ramp(AIR_MULT, d.air_ms / AIR_MAX_MS);
    let wit = ramp(WITNESS_MULT, d.witnesses as f32 / WITNESS_MAX);
    let cop = if d.cop { COP_MULT } else { 1.0 };
    let dist = ramp(DISTANCE_MULT, d.distance / DISTANCE_MAX);
    let m = d.damage * DAMAGE_MULT * MONEY_CONVERSION * SCALE * veh * air * wit * cop * dist;
    let mut b = Vec::new();
    for (t, v) in [("ACT_FRAUD_BONUS_VEHICLE", veh), ("ACT_FRAUD_BONUS_AIR_TIME", air), ("ACT_FRAUD_BONUS_WITNESS", wit), ("ACT_FRAUD_BONUS_COP_WITNESS", cop), ("ACT_FRAUD_BONUS_DISTANCE", dist)] {
        if v.round() >= 2.0 { b.push((t, v.round() as i32)); }
    }
    (if m < MIN_COMBO { 0 } else { m.round() as i64 }, b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mission::script::{Outcome, Source};

    #[test]
    fn act145_progress_and_save_round_trip() {
        let mut p = Progress::default();
        assert_eq!(p.next("wr_hitman01", 8), Some(0));
        p.complete("wr_hitman01", 0, 100, 700);
        p.complete("wr_hitman01", 1, 250, 800);
        assert_eq!((p.respect, p.next("wr_hitman01", 8), p.count("wr_hitman01")), (1500, Some(2), 2));
        assert!((p.bar() - 0.75).abs() < 1e-4);
        p.spent = 600; // act176
        assert_eq!(p.balance(), 900);
        set_progress(p.clone());
        let mut g = crate::savefile::SaveGame::default();
        to_save(&mut g);
        let back = crate::savefile::decode(&crate::savefile::encode(&g).unwrap()).unwrap();
        set_progress(Progress::default());
        from_save(&back);
        assert_eq!(progress(), p);
        // an old save (no activity records) loads as 'nothing done'
        from_save(&crate::savefile::decode(&crate::savefile::encode(&crate::savefile::SaveGame::default()).unwrap()).unwrap());
        assert_eq!(progress(), Progress::default());
    }

    #[test]
    fn act145_dive_money() {
        assert_eq!(dive_money(&Dive::default()).0, 0);
        let hit = Dive { damage: 14.0 * 2.237 * CRUSH_PER_SPEED * mass_mult(1400.0), car: 14.0, air_ms: 800.0, witnesses: 3, cop: false, distance: 8.0, ..Default::default() };
        // play150: retail formula: one good hit of a $5000 car in front of three people = a few hundred to a few thousand dollars
        let new = Dive { base: contact150(14.0, Some(1400.0), 300.0), combo: 2, value: 5000, civil: false, ..hit };
        let (m, b) = dive_money150(&new);
        println!("play150 typical hit ${m} {b:?} base {}", new.base);
        assert!((300..8000).contains(&m) && b.iter().any(|x| x == &("ACT_FRAUD_BONUS_VEHICLE", 2)));
        // whole multipliers, floor, never below 1
        let max = Dive { base: 100.9, combo: 1, value: 20_000, air_ms: 5000.0, witnesses: 10, cop: true, distance: 90.0, civil: true, ..Default::default() };
        assert_eq!(dive_money150(&max).0, 100 * 4 * 3 * 4 * 2 * 4 * 2);
        assert_eq!(dive_money150(&Dive { base: 50.0, value: 2400, ..Default::default() }).0, 50);
        let (m, b) = dive_money_old(&hit);
        println!("act145 typical hit ${m} {b:?}");
        assert!((1500..8000).contains(&m));
        assert!(b.iter().any(|x| x.0 == "ACT_FRAUD_BONUS_VEHICLE"));
    }

    /// Every activity of the real packfiles: tables complete, navpoints found, and hitman levels run to success headless.
    #[test]
    fn act145_tables_and_headless() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { eprintln!("SR1_PACKFILES not set: skipped"); return };
        let p = std::sync::Arc::new(sr_formats::vpp::PackSet::open_dir(&dir).unwrap());
        let acts = load(&|n| p.read(n).ok());
        assert_eq!(acts.len(), if mayhem149_on() { 12 } else { 9 } + if crate::race176::on() { 3 } else { 0 } + if crate::hijack176::on() { 3 } else { 0 } + if crate::traffick178::on() { 3 } else { 0 });
        for a in &acts {
            assert_eq!(a.levels.len(), 8, "{}", a.id);
            println!("act145 {} {:?} start {:.1?} unlocks {:?} cutscene {} areas {}", a.id, a.title, a.start, a.unlocks, a.cutscene, a.areas.len());
            for (i, l) in a.levels.iter().enumerate() {
                println!("   {} {:?} {} {:?} ${} r{} at {:.0?} goal {} t {} spots {}", i + 1, l.name, l.ty, l.district, l.cash, l.respect, l.at.pos, l.goal, l.duration, l.spots);
                assert!(l.cash > 0 && l.respect > 0, "{} {}", a.id, i);
                if matches!(a.kind, Kind::Hitman | Kind::Chop) { assert!(l.at.pos != Vec3::ZERO && !l.ty.is_empty(), "{} {}", a.id, i); } else { assert!(l.goal > 0 && l.duration > 0.0); }
            }
        }
        for (a, level) in [(&acts[2], 0usize), (&acts[0], 7)] {
            let r = Run { act: a.clone(), level, cutscene: true, last: level == 7 };
            println!("{}\n{}", r.lua(), r.cts());
            register(Some(r));
            let base: Source = std::rc::Rc::new({ let p = p.clone(); move |n: &str| p.read(n).ok() });
            let rep = crate::mission::headless::run(wrap(ID, base), ID, 300.0).expect("run");
            println!("act145 outcome {:?} texts {:?} errors {:?} stubbed {:?}", rep.outcome, rep.texts, rep.errors, rep.stubbed);
            assert!(rep.errors.is_empty());
            assert_eq!(rep.outcome, Some(Outcome::Success));
        }
        register(None);
    }
}
