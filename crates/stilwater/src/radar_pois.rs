// SPDX-License-Identifier: Apache-2.0
//! hud18: static radar icons like retail SR1: stores + cribs (the `.cts`
//! `$Trigger action` sites of [`crate::shops`]), activity starts
//! (`sr_city_activities.xtbl` `Name`/`Type` -> navpoint `<name>_$activate` in
//! `<name>.cts`, VERIFIED e.g. lc_drug01.cts) and story mission starts
//! (`mission_start.cts` navpoints `mission_start_<gang><nn>`, VERIFIED).
//! Icons = hud_sheet_03 `map_store_*` / `map_start_*` cells (bitmap_sheets.xtbl).
//! GUESSED: which missions / activities are unlocked (all shown, one icon per
//! spot), the show range and the icon size.

use glam::Vec3;
use sr_formats::vpp::PackSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

// s25-map_filter: indices match pause_menu.rs FILTERS; NONE is not a POI.
pub const MAP_FILTER_ALL: u8 = 0;
pub const MAP_FILTER_MISSIONS: u8 = 1;
pub const MAP_FILTER_ACTIVITIES: u8 = 2;
pub const MAP_FILTER_STRONGHOLDS: u8 = 3;
pub const MAP_FILTER_STORES: u8 = 4;
pub const MAP_FILTER_CRIBS: u8 = 5;
pub const MAP_FILTER_SAVE_POINTS: u8 = 6;
pub const MAP_FILTER_OBJECTIVES: u8 = 7;

/// s25-map_filter: retail category is encoded by the hud_sheet_03 cell family.
pub fn pause_filter_for_sprite(sprite: &sr_ui::Sprite) -> u8 {
    if sprite.texture != "hud_sheet_03.tga" { return MAP_FILTER_OBJECTIVES; }
    let [x, y, _, _] = sprite.px;
    match (x, y) {
        (101, _) if y <= 437 => MAP_FILTER_ACTIVITIES,
        (149, 5..=53) => MAP_FILTER_ACTIVITIES,
        (149, 101..=245) => MAP_FILTER_MISSIONS,
        (149, 293..=437) => MAP_FILTER_STRONGHOLDS,
        (5, _) | (53, 5..=245) => MAP_FILTER_STORES,
        (341, 197) => MAP_FILTER_CRIBS,
        (293, 437) => MAP_FILTER_SAVE_POINTS,
        (348, 252) => MAP_FILTER_OBJECTIVES,
        _ => MAP_FILTER_OBJECTIVES,
    }
}

/// map30: pause-map hover label of a hud_sheet_03 cell = retail US_Strings MAP_ICON_* (VERIFIED texts).
pub fn map_icon_label(sprite: &sr_ui::Sprite) -> Option<&'static str> {
    let name = sr_ui::MAP_ICONS.iter().find(|(_, px)| *px == sprite.px && sprite.texture == "hud_sheet_03.tga")?.0;
    Some(match name {
        "map_store_cardealer_high" | "map_store_cardealer_low" => "Car Dealer",
        "map_store_clothing_high" | "map_store_clothing_low" | "map_store_clothing_mid" => "Clothing",
        "map_store_gun" => "Weapon",
        "map_store_hairsalon" => "Hair Salon",
        "map_store_jewelry" => "Jewelry",
        "map_store_liqour" => "Liquor",
        "map_store_mechanic" => "Car Mechanic",
        "map_store_movie" => "Theater",
        "map_store_music" => "Music",
        "map_store_surgeon" => "Plastic Surgeon",
        "map_store_tattoo" => "Tattoo Parlor",
        "map_store_forgive" => "Forgive and Forget",
        "map_store_food" => "Fast Food",
        "map_start_chopshop" => "Chop Shop",
        "map_start_demoderby" => "Demolition Derby",
        "map_start_drugtrafficking" => "Drug Trafficking",
        "map_start_escort" => "Escort",
        "map_start_hijacking" => "Hijacking",
        "map_start_hitman" => "Hitman",
        "map_start_insfraud" => "Insurance Fraud",
        "map_start_loanoffice" => "Loan Office",
        "map_start_pimping" => "Snatch",
        "map_start_racing" => "Racing",
        "map_start_theft" => "Theft",
        "map_start_vandalism" => "Mayhem",
        "map_start_mission_3ss" => "3rd Street Saints Mission",
        "map_start_mission_lc" => "Los Carnales Mission",
        "map_start_mission_vk" => "Vice Kings Mission",
        "map_start_mission_wr" => "Westside Rollerz Mission",
        "map_start_stronghold_3ss" => "3rd Sreet Saints Stronghold", // sic (retail string)
        "map_start_stronghold_lc" => "Los Carnales Stronghold",
        "map_start_stronghold_vk" => "Vice Kings Stronghold",
        "map_start_stronghold_wr" => "Westside Rollerz Stronghold",
        "map_other_crib" => "Crib",
        "map_other_train" => "Stilwater Transit Depot",
        "map_other_save" => "Save Point",
        _ => return None,
    })
}

/// Activity `Type` (sr_city_activities.xtbl) -> map icon.
pub fn activity_icon(kind: &str) -> Option<&'static str> {
    Some(match kind.trim().to_ascii_lowercase().as_str() {
        "chop shop" => "map_start_chopshop",
        "demolition derby" => "map_start_demoderby",
        "trafficking" => "map_start_drugtrafficking",
        "escort" => "map_start_escort",
        "fraud" => "map_start_insfraud",
        "hijacking" => "map_start_hijacking",
        "hitman" => "map_start_hitman",
        "pimping" => "map_start_pimping",
        "racing" => "map_start_racing",
        "theft" => "map_start_theft",
        "vandalism" => "map_start_vandalism",
        _ => return None,
    })
}

/// `mission_start_<gang><nn>` -> gang mission icon.
pub fn mission_icon(nav: &str) -> Option<&'static str> {
    let rest = nav.to_ascii_lowercase();
    let rest = rest.strip_prefix("mission_start_")?;
    Some(if rest.starts_with("lc") {
        "map_start_mission_lc"
    } else if rest.starts_with("vk") {
        "map_start_mission_vk"
    } else if rest.starts_with("wr") {
        "map_start_mission_wr"
    } else if rest.starts_with("tss") {
        "map_start_mission_3ss"
    } else {
        return None;
    })
}

/// Range (m) at which activity / mission icons show (pinned to the ring edge). GUESSED.
pub const START_RANGE_M: f32 = 450.0;

fn push(out: &mut Vec<sr_ui::RadarBlip>, p: Vec3, icon: &str, range: f32, clamp: bool) {
    let Some(sprite) = sr_ui::map_icon(icon) else { return };
    if !p.is_finite() || out.iter().any(|b| b.sprite == sprite && (b.x - p.x).hypot(b.z - p.z) < 20.0) {
        return;
    }
    out.push(sr_ui::RadarBlip { x: p.x, z: p.z, sprite, scale: crate::hud::POI_SCALE, range, clamp, colour: [1.0; 4] });
}

/// Everything (blocking; run on a thread or in screenshot mode).
/// Static icons + story mission starts (id like `lc03`, icon); the HUD shows
/// only the next mission of each storyline (see [`next_missions`]).
#[derive(Clone, Debug, Default)]
pub struct Pois {
    pub icons: Vec<sr_ui::RadarBlip>,
    pub missions: Vec<(String, sr_ui::RadarBlip)>,
    /// map30: retail unlock gate of each `icons` entry (same index).
    pub gates: Vec<Gate>,
}

// ---------------------------------------------------------------- map30: retail availability
// VERIFIED (research/interiors/lua/mission_global.lua): activities are mission_unlock()ed
// only in tss02_activity_cell (Julius' call after tss01a is complete) / tss02a_success;
// the *_theft activities are never unlocked (commented out = cut). cribs.xtbl: all four
// cribs Locked=true; US_Strings UNL_DESC_TSS01A / LC10 / WR09 / VK09 unlock Saints Row
// Loft / Lopez Mansion / Price Mansion / King Penthouse. HELP_TEXT_RESPECT: missions
// "are unlocked and appear on the Pause Menu Map" only once unlocked + respect is full.
// GUESSED: the call comes ~6 s after tss01a (delay(6)); we unlock at tss01a completion.

/// map30: STILWATER_MAP30=0 = old icon set (every activity / crib + next mission per gang).
pub fn map30_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(map30_on_raw146); } map30_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn map30_on_raw146() -> bool {
    std::env::var("STILWATER_MAP30").as_deref() != Ok("0")
}

#[derive(Clone, Debug, PartialEq)]
pub enum Gate {
    Always,
    /// retail tss02_activity_cell list (after tss01a).
    Activities,
    /// cut content (theft activities).
    Never,
    /// shown once this mission is complete (crib unlocks).
    After(&'static str),
    /// map55: stronghold = shown once its unlock mission is complete and until the stronghold itself is done.
    Stronghold(&'static str, &'static str),
}

/// map55: stronghold -> the mission that unlocks it (VERIFIED: research lua mission_unlock("<stronghold>") in lc02 lc04
/// lc05 lc07 lc08 tss01a vk02 vk06a vk07 vkx wr02 wr05 wr07 wr08). Unknown names: after tss01 like activities (GUESSED).
pub fn stronghold_gate(name: &str) -> Gate {
    const T: [(&str, &str); 14] = [
        ("factory_sh_steel", "lc02"), ("docks_sh_peninsula", "lc04"), ("factory_sh_oil", "lc05"), ("barrio_stronghold", "lc07"),
        ("docks_stronghold_ware", "lc08"), ("saintsrow_stronghold", "tss01a"), ("projects_sh_loft", "vk02"),
        ("vksuburb_sh_grocery", "vk06a"), ("redlight_sh_rooftop", "vk07"), ("downtown_sh_parking", "vkx"),
        ("racetrack_stronghold_store", "wr02"), ("wrsuburb_stronghold_apart", "wr05"), ("truckyard_stronghold", "wr07"),
        ("wrsuburb_stronghold_price", "wr08"),
    ];
    let n = name.trim().to_ascii_lowercase();
    // rend151 SHGATE151 (#274 'stronghold icons show at tss02'): projects_police was missing from the table and fell back to
    // 'after tss01' -> shown from Freckle Bitch's on. Retail: vk04a.lua line 184 mission_unlock("projects_police") (VERIFIED).
    // STILWATER_SHGATE151=0 = old.
    if n == "projects_police" && shgate151_on() {
        return Gate::Stronghold("vk04a", "projects_police");
    }
    T.iter().find(|(sh, _)| *sh == n).map_or(Gate::Activities, |&(sh, m)| Gate::Stronghold(m, sh))
}

fn shgate151_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SHGATE151").map_or(true, |v| v.trim() != "0"))
}

/// map30: every activity of the retail unlock list opens with Julius' call after tss01a.
pub fn activities_unlocked(done: &[String]) -> bool {
    done.iter().any(|d| !d.eq_ignore_ascii_case("tss01"))
}

pub fn gate_open(g: &Gate, done: &[String]) -> bool {
    match g {
        Gate::Always => true,
        Gate::Never => false,
        Gate::Activities => activities_unlocked(done),
        Gate::After(id) => done.iter().any(|d| d.eq_ignore_ascii_case(id)),
        Gate::Stronghold(m, sh) => !stronghold55_on() || (done.iter().any(|d| d.eq_ignore_ascii_case(m)) && !done.iter().any(|d| d.eq_ignore_ascii_case(sh))),
    }
}

/// map55: STILWATER_SHGATE55=0 = strongholds always shown (old).
pub fn stronghold55_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(stronghold55_on_raw146); } stronghold55_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn stronghold55_on_raw146() -> bool {
    std::env::var("STILWATER_SHGATE55").as_deref() != Ok("0")
}

/// map30: crib name (cribs.xtbl Name) -> unlocking mission (UNL_DESC_*).
pub fn crib_gate(label: &str) -> Gate {
    let l = label.to_ascii_lowercase();
    if l.contains("loft") || l.contains("saints row") {
        Gate::After("tss01a")
    } else if l.contains("lopez") {
        Gate::After("lc10")
    } else if l.contains("price") {
        Gate::After("wr09")
    } else if l.contains("king") || l.contains("penthouse") {
        Gate::After("vk09")
    } else {
        Gate::Always
    }
}

/// map30: the static icons the player may see now.
pub fn visible_icons(p: &Pois, done: &[String]) -> Vec<sr_ui::RadarBlip> {
    p.icons.iter().enumerate().filter(|(i, _)| p.gates.get(*i).is_none_or(|g| gate_open(g, done))).map(|(_, b)| b.clone()).collect()
}

/// map30: story mission icon(s) = the mission the player can start now (the armed
/// mission's start marker, already respect/unlock gated by the mission flow), with
/// its gang icon. Empty while a mission runs or none is armed.
pub fn armed_starts(name: &str, markers: &[Vec3]) -> Vec<(String, sr_ui::RadarBlip)> {
    let id = name.to_ascii_lowercase();
    let icon = mission_icon(&format!("mission_start_{id}")).unwrap_or("map_start_mission_3ss");
    let mut out = Vec::new();
    for p in markers {
        let mut one = Vec::new();
        push(&mut one, *p, icon, START_RANGE_M, true);
        out.extend(one.into_iter().map(|b| (id.clone(), b)));
    }
    out
}

/// hud18: retail shows one start icon per storyline: its lowest-numbered
/// mission not completed yet (GUESSED: respect gating ignored).
pub fn next_missions(starts: &[(String, sr_ui::RadarBlip)], done: &[String]) -> Vec<sr_ui::RadarBlip> {
    let mut best: Vec<(&str, &str, &sr_ui::RadarBlip)> = Vec::new();
    for (id, b) in starts {
        if done.iter().any(|d| d.eq_ignore_ascii_case(id)) {
            continue;
        }
        let gang: &str = &id[..id.find(|c: char| c.is_ascii_digit()).unwrap_or(id.len())];
        match best.iter_mut().find(|e| e.0 == gang) {
            Some(e) if (if crate::sr1fix57::on("NEXTMIS") { crate::sr1fix57::story_key(id) < crate::sr1fix57::story_key(e.1) } else { id.as_str() < e.1 }) => *e = (gang, id, b), // sr1fix57 NEXTMIS57: lc10 after lc02
            Some(_) => {}
            None => best.push((gang, id, b)),
        }
    }
    best.into_iter().map(|e| e.2.clone()).collect()
}

pub fn load(packs: Arc<PackSet>) -> anyhow::Result<Pois> {
    let cat = crate::shops::load_catalog(packs.clone())?;
    let mut out = crate::hud::site_blips(&cat.sites);
    let stores = out.len();
    // map30: crib blips -> the nearest crib site's name -> its unlock mission.
    let crib_sprite = sr_ui::map_icon("map_other_crib");
    let mut gates: Vec<Gate> = out
        .iter()
        .map(|b| {
            if Some(&b.sprite) != crib_sprite.as_ref() {
                return Gate::Always;
            }
            cat.sites
                .iter()
                .filter(|s| s.kind == crate::shops::SiteKind::Crib)
                .min_by(|a, c| (a.centre.x - b.x).hypot(a.centre.z - b.z).total_cmp(&(c.centre.x - b.x).hypot(c.centre.z - b.z)))
                .map_or(Gate::Always, |s| crib_gate(&s.label))
        })
        .collect();
    // map55: save spots that are not a crib (no cribs.xtbl save nav within 60 m) are retail SAVE POINTS (map_other_save);
    // before they were all drawn as cribs.
    if crate::map55::on() {
        if let (Some(crib), Some(save)) = (crib_sprite, sr_ui::map_icon("map_other_save")) {
            for (b, g) in out.iter_mut().zip(gates.iter_mut()).filter(|(b, _)| b.sprite == crib) {
                let real = cat.sites.iter().filter(|s| s.kind == crate::shops::SiteKind::Crib && s.label != "Crib")
                    .any(|s| (s.centre.x - b.x).hypot(s.centre.z - b.z) < 60.0);
                if !real {
                    *g = Gate::Always; // map55: save points are not locked cribs
                    b.sprite = save;
                }
            }
            // sr1fix57 SAVEPT57: a real crib's save spot is ALSO a retail save point (map55r_f1 SAVE POINTS shows the
            // Saints Row Loft spot saintsrow_$crib_save000 next to the church spot + saintsrow_save = 3 in MB; ALL shows
            // the crib house there). Inserted before the crib (house drawn on top), same unlock gate as the crib.
            if crate::sr1fix57::on("SAVEPT") {
                let mut i = 0;
                while i < out.len() {
                    if out[i].sprite == crib {
                        let mut sv = out[i].clone();
                        sv.sprite = save;
                        out.insert(i, sv);
                        let g = gates[i].clone();
                        gates.insert(i, g);
                        i += 1;
                    }
                    i += 1;
                }
            }
        }
        // map55: El train stations (bbcity) = map_other_train "Stilwater Transit Depot".
        if let Ok(city) = packs.read("sr_city.bbcity_xbox2") {
            for (_, [x, z]) in crate::map55::parse_stations(&city) {
                push(&mut out, Vec3::new(x, 0.0, z), "map_other_train", crate::hud::POI_RANGE_M, false);
            }
        }
        // map55: strongholds = cts `$Stronghold:` blocks ($Start navpoint or the first $Primary nav, $Team).
        let mut cts: Vec<String> = packs.by_extension("cts").map(|(_, e)| e.name.to_ascii_lowercase()).filter(|n| !n.contains("camera") && !n.starts_with("e3_")).collect();
        cts.sort();
        cts.dedup();
        let mut n_sh = 0;
        for name in &cts {
            let Ok(b) = packs.read(name) else { continue };
            let text = String::from_utf8_lossy(&b);
            if !text.contains("$Stronghold:") {
                continue;
            }
            let mut d = crate::mission::defs::MissionDefs::default();
            if d.add_cts(&b).is_err() {
                continue;
            }
            for blk in text.split("$Stronghold:").skip(1) {
                let q = |key: &str| blk.lines().find(|l| l.trim_start().starts_with(key)).and_then(|l| l.split('"').nth(1)).map(str::to_owned);
                let Some(nav) = q("$Start navpoint").or_else(|| q("$Primary")) else { continue };
                let team = q("$Team").unwrap_or_default().to_ascii_lowercase();
                let icon = if team.contains("carnales") { "map_start_stronghold_lc" } else if team.contains("vice") { "map_start_stronghold_vk" } else if team.contains("roller") { "map_start_stronghold_wr" } else { "map_start_stronghold_3ss" };
                let sh_name = blk.lines().next().unwrap_or("").trim().trim_matches('"').to_owned();
                if let Some(n) = d.nav(&nav) {
                    let before = out.len();
                    push(&mut out, n.pos, icon, START_RANGE_M, false);
                    if out.len() > before {
                        n_sh += 1;
                        gates.resize(out.len() - 1, Gate::Always);
                        gates.push(stronghold_gate(&sh_name));
                        log::info!("map55: stronghold {sh_name:?} ({name}) at {:.0},{:.0} team {team:?} gate {:?}", n.pos.x, n.pos.z, gates.last());
                    }
                }
            }
        }
        gates.resize(out.len(), Gate::Always); // map55: keep gates index-aligned (activities push theirs below)
        log::info!("map55: + {n_sh} strongholds, train stations, save points");
    }
    let mut defs = crate::mission::defs::MissionDefs::default();
    if let Ok(b) = packs.read("mission_start.cts") {
        defs.add_cts(&b).ok();
    }
    let mut missions: Vec<(String, Vec3)> = defs.navs.values().filter(|n| mission_icon(&n.name).is_some()).map(|n| (n.name.to_ascii_lowercase(), n.pos)).collect();
    missions.sort_by(|a, b| a.0.cmp(&b.0));
    let mut starts = Vec::new();
    for (name, p) in &missions {
        let Some(icon) = mission_icon(name) else { continue };
        let mut one = Vec::new();
        push(&mut one, *p, icon, START_RANGE_M, true); // next story mission: pinned to the ring
        if let Some(b) = one.pop() {
            starts.push((name.trim_start_matches("mission_start_").to_owned(), b));
        }
    }
    let n_missions = starts.len();
    let tables = sr_tables::TableSet::from_packset(packs.clone());
    let mut acts = 0;
    if let Ok(t) = tables.get("sr_city_activities") {
        for r in t.records() {
            let (Some(name), Some(kind)) = (r.text_at("Name"), r.text_at("Type")) else { continue };
            let name = name.trim().to_ascii_lowercase();
            let Some(icon) = activity_icon(kind) else { continue };
            let mut d = crate::mission::defs::MissionDefs::default();
            let Ok(b) = packs.read(&format!("{name}.cts")) else { continue };
            if d.add_cts(&b).is_err() {
                continue;
            }
            // act145 (#254): chop shops / insurance fraud start at `<name>_start` / `<name>_start_nav` (VERIFIED .cts): their icons were missing
            let act145 = if crate::activity145::on() && crate::activity145::more() { d.nav(&format!("{name}_start")).or_else(|| d.nav(&format!("{name}_start_nav"))) } else { None };
            if let Some(n) = d.nav(&format!("{name}_$activate")).or(act145) {
                let before = out.len();
                push(&mut out, n.pos, icon, START_RANGE_M, false); // activities: only on the disc
                if out.len() > before {
                    // map30: theft = cut (never unlocked), *_mission = part of a story mission
                    gates.push(if kind.trim().eq_ignore_ascii_case("theft") || name.contains("_mission") { Gate::Never } else { Gate::Activities });
                }
                acts += 1;
            }
        }
    }
    // radar19: STILWATER_RADAR_DUMP=1 writes every icon (engine x z, sheet cell) to out/radar_pois.txt (verification).
    if std::env::var("STILWATER_RADAR_DUMP").as_deref() == Ok("1") {
        let mut t = String::new();
        for b in out.iter().chain(starts.iter().map(|(_, b)| b)) {
            t.push_str(&format!("{:.1} {:.1} {} {} {} {}\n", b.x, b.z, b.sprite.px[0], b.sprite.px[1], b.clamp, b.range));
        }
        let _ = std::fs::write("out/radar_pois.txt", t);
    }
    log::info!("hud18: radar icons: {stores} stores/cribs, {n_missions} mission starts, {acts} activities");
    gates.resize(out.len(), Gate::Always);
    for (i, g) in gates.iter().enumerate() {
        log::debug!("map30: icon {i} at {:.0},{:.0} gate {g:?}", out[i].x, out[i].z);
    }
    Ok(Pois { icons: out, missions: starts, gates })
}

/// Background loader for the game loop.
pub struct RadarPois {
    rx: Option<Receiver<anyhow::Result<Pois>>>,
}

impl RadarPois {
    pub fn new(packs_dir: Option<PathBuf>) -> Self {
        let rx = packs_dir.map(|dir| {
            let (tx, rx) = channel();
            std::thread::Builder::new()
                .name("radar_pois".into())
                .spawn(move || {
                    let r = PackSet::open_dir(&dir).map_err(anyhow::Error::from).and_then(|p| load(Arc::new(p)));
                    let _ = tx.send(r);
                })
                .ok();
            rx
        });
        Self { rx }
    }

    /// The icons once loaded (exactly once).
    pub fn poll(&mut self) -> Option<Pois> {
        let r = self.rx.as_ref()?.try_recv().ok()?;
        self.rx = None;
        match r {
            Ok(v) => Some(v),
            Err(e) => {
                log::error!("hud18: radar icons failed: {e:#}");
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn icons_exist() {
        for k in ["Chop Shop", "Demolition Derby", "Trafficking", "Escort", "Fraud", "Hijacking", "Hitman", "Pimping", "Racing", "Theft", "Vandalism"] {
            assert!(sr_ui::map_icon(activity_icon(k).unwrap()).is_some(), "{k}");
        }
        assert_eq!(mission_icon("mission_start_lc03"), Some("map_start_mission_lc"));
        assert_eq!(mission_icon("mission_start_tss01"), Some("map_start_mission_3ss"));
        assert_eq!(mission_icon("other"), None);
        let b = sr_ui::RadarBlip { x: 0.0, z: 0.0, sprite: sr_ui::map_icon("map_start_mission_lc").unwrap(), scale: 1.0, range: 1.0, clamp: true, colour: [1.0; 4] };
        let starts = vec![("lc02".to_owned(), b.clone()), ("lc01".to_owned(), b.clone()), ("tss01".to_owned(), b.clone()), ("vk01".to_owned(), b)];
        assert_eq!(next_missions(&starts, &[]).len(), 3);
        assert_eq!(next_missions(&starts, &["lc01".into(), "lc02".into()]).len(), 2);
    }

    #[test]
    fn pause_filter_follows_retail_sprite_families() {
        assert_eq!(pause_filter_for_sprite(&sr_ui::map_icon("map_store_gun").unwrap()), MAP_FILTER_STORES);
        assert_eq!(pause_filter_for_sprite(&sr_ui::map_icon("map_start_racing").unwrap()), MAP_FILTER_ACTIVITIES);
        assert_eq!(pause_filter_for_sprite(&sr_ui::map_icon("map_start_mission_lc").unwrap()), MAP_FILTER_MISSIONS);
        assert_eq!(pause_filter_for_sprite(&sr_ui::map_icon("map_start_stronghold_lc").unwrap()), MAP_FILTER_STRONGHOLDS);
        assert_eq!(pause_filter_for_sprite(&sr_ui::map_icon("map_other_crib").unwrap()), MAP_FILTER_CRIBS);
        assert_eq!(pause_filter_for_sprite(&sr_ui::map_icon("map_other_save").unwrap()), MAP_FILTER_SAVE_POINTS);
        assert_eq!(pause_filter_for_sprite(&sr_ui::map_icon("map_other_waypoint").unwrap()), MAP_FILTER_OBJECTIVES);
    }
}
