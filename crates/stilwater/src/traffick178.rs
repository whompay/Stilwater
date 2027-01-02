// SPDX-License-Identifier: Apache-2.0
//! act178 (#254): SR1 Drug Trafficking - tables. The running part is traffick178_app.rs.
//! VERIFIED (retail <id>.xtbl + <id>.cts + notoriety_spawn.xtbl + HELP_TEXT_TRAFFICKING + the exe, sub_821EDD48 state machine):
//! the player rides shotgun, the dealer drives; per level the deals (path, buyer, buyer type), return path, cash, respect, weapons + rounds
//! (-1 = endless), police / gang notoriety, number of gang cars; path nodes `<path>-NNN`, a name ending in 'r' = along the roads, else
//! straight (sub_821EFF10 / sub_821F0010 compare the last letter with 'r'); the car starts on the first node, 10 m/s for 5 s, then 20 m/s;
//! the dealer gets out, walks up to 3 m from the buyer (20 s at most), hands over, gets back in; the DAMAGE bar = hit points of the car;
//! fail: dealer killed / left behind / the buyer killed during the deal.
//! GUESSED: which gang (by the part of town the id names), how far 'left behind' is, when the gang cars come, shots from their cars.
use crate::activity145::{Level, Place};
use glam::Vec3;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// STILWATER_TRAFFICK178: Drug Trafficking on / off.
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::activity145::on() && std::env::var("STILWATER_TRAFFICK178").map_or(true, |v| v.trim() != "0"))
}
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// The car the player rides in as a passenger (vehicle id + 1, 0 = none): the front passenger door is his (drive.rs).
static RIDE: AtomicUsize = AtomicUsize::new(0);
/// A Drug Trafficking level is running (combat.rs: the passenger may shoot).
pub fn active() -> bool { ACTIVE.load(Ordering::Relaxed) }
pub fn set(active: bool, ride: Option<usize>) {
    if ACTIVE.load(Ordering::Relaxed) != active { crate::gang178::block178(active); } // our own gang cars come
    ACTIVE.store(active, Ordering::Relaxed); RIDE.store(ride.map_or(0, |i| i + 1), Ordering::Relaxed); }
pub fn ride(id: usize) -> bool { RIDE.load(Ordering::Relaxed) == id + 1 }

pub const IDS: [&str; 3] = ["lc_drug01", "vk_drug01", "wr_drug01"];
/// Most gang cars at the same time (retail Notoriety_Vehicle_Count goes to 4).
pub const SLOTS: usize = 4;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Node { pub at: Place, pub road: bool }
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Deal { pub buyer: String, pub spot: Place, pub path: Vec<Node> }
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gang { pub team: String, pub car: String, pub man: String, pub men: usize, pub cars: usize, pub cap: usize, pub every: (f32, f32) }
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drug {
    pub car: String,
    pub dealer: String,
    pub deals: Vec<Deal>,
    pub home: Vec<Node>,
    /// (weapon group of the table, rounds, -1 = endless)
    pub weapons: Vec<(String, i32)>,
    pub police: u8,
    pub gang_level: u8,
    pub gang: Option<Gang>,
}

fn field(b: &str, t: &str) -> String {
    b.split(&format!("<{t}>")).nth(1).and_then(|r| r.split('<').next()).unwrap_or("").trim().to_owned()
}
fn body(x: &str) -> &str { x.split("<TableDescription>").next().unwrap_or(x) }

/// Every node of `path` in file-number order: names `<path>-NNN` or `<path>-NNNr`.
fn nodes(cts: &str, path: &str, nav: &dyn Fn(&str) -> Option<Place>) -> Vec<Node> {
    let want = format!("{}-", path.to_ascii_lowercase());
    let mut v: Vec<(u32, String)> = cts.lines().filter(|l| l.trim_start().starts_with("$Navpoint:")).filter_map(|l| {
        let n = l.split('"').nth(1)?;
        let low = n.to_ascii_lowercase();
        let r = low.strip_prefix(&want)?;
        Some((r.trim_end_matches('r').parse().ok()?, n.to_owned()))
    }).collect();
    v.sort_by_key(|x| x.0);
    v.iter().filter_map(|(_, n)| Some(Node { at: nav(n)?, road: n.to_ascii_lowercase().ends_with('r') })).collect()
}

/// The retail gang response of `team` at `level` (notoriety_spawn.xtbl): who comes, in what, how many, how often.
pub fn gang(spawn: &str, id: &str, level: u8, cars: i32) -> Option<Gang> {
    let (table, team) = match id.get(..2)? { "lc" => ("los carnales", "Los Carnales"), "vk" => ("vice lords", "Vice Kings"), _ => ("rollers", "Westside Rollerz") };
    let b = body(spawn);
    let i = b.find(&format!("<Name>{table}</Name>"))?;
    let b = &b[i + 6..];
    let b = &b[..b.find("<Name>").unwrap_or(b.len())];
    let lv = |t: &str| b.split(&format!("<{t}>")).map(str::to_owned).filter(move |r| field(&format!("<x>{r}"), "level").parse::<u8>().ok() == Some(level)).collect::<Vec<_>>();
    let info = lv("level_info").into_iter().find(|r| r.contains("<max_vehicles>"))?;
    let res = lv("resource_info").into_iter().find(|r| r.contains("<vehicle_name>"))?;
    let n = |t: &str| field(&info, t).parse::<f32>().unwrap_or(0.0);
    let cars = if cars >= 0 { cars as usize } else { n("max_vehicles") as usize };
    Some(Gang { team: team.into(), car: field(&res, "vehicle_name"), man: field(&res, "npc_name"), men: (n("max_vehicle_occupants") as usize).clamp(1, 4), cars: cars.min(SLOTS), cap: n("npc_cap") as usize, every: (n("min_spawn_time"), n("max_spawn_time")) })
}

pub fn levels(id: &str, x: &str, cts: &str, spawn: &str, nav: &dyn Fn(&str) -> Option<Place>) -> Vec<Level> {
    let x = body(x);
    let (car, dealer) = (field(x, "Vehicle_Type"), field(x, "Driver_Type"));
    let mut out = Vec::new();
    for l in x.split("<Level>").skip(1) {
        let l = l.split("</Level>").next().unwrap_or(l);
        let n = |t: &str| field(l, t).parse::<f32>().unwrap_or(0.0);
        let mut deals = Vec::new();
        for d in l.split("<Deal>").skip(1) {
            let d = d.split("</Deal>").next().unwrap_or(d);
            let Some(spot) = nav(&field(d, "Buyer_Spawn")) else { log::warn!("traffick178: no navpoint {}", field(d, "Buyer_Spawn")); continue };
            deals.push(Deal { buyer: field(d, "Buyer_Type"), spot, path: nodes(cts, &field(d, "Path"), nav) });
        }
        let home = nodes(cts, &field(l, "Return_Path"), nav);
        let weapons = l.split("<Weapons>").nth(1).and_then(|w| w.split("</Weapons>").next()).map_or(Vec::new(), |w| {
            ["Pistol", "SMG", "Shotgun", "Rifle", "RPG", "Thrown"].iter().filter_map(|t| Some(((*t).to_owned(), field(w, t).parse::<i32>().ok().filter(|n| *n != 0)?))).collect()
        });
        let Some(at) = deals.first().and_then(|d| d.path.first()).map(|p| p.at) else { log::warn!("traffick178: {id} level {}: no path", out.len() + 1); continue };
        let gl = n("Gang_Notoriety") as u8;
        let cars = if l.contains("<Notoriety_Vehicle_Count>") { n("Notoriety_Vehicle_Count") as i32 } else { -1 };
        let d = Drug { car: car.clone(), dealer: dealer.clone(), deals, home, weapons, police: n("Police_Notoriety") as u8, gang_level: gl, gang: gang(spawn, id, gl, cars) };
        out.push(Level { ty: car.clone(), cash: n("Cash_Award") as i64, respect: n("Props_Award") as i64, at, goal: d.deals.len().max(1) as i64, duration: 1.0, drug: Some(std::sync::Arc::new(d)), ..Default::default() });
    }
    out
}

/// Weapon handed over for a group of the table (retail takes a random one of the group, sub_821EDF48; GUESSED pick like Mayhem).
pub fn weapon(group: &str) -> &'static str {
    match group { "SMG" => "tec9", "Shotgun" => "pump_action_shotgun", "Rifle" => "ak47", "RPG" => "rpg_launcher", "Thrown" => "molotov", _ => "beretta" }
}

/// The generated .cts part: the dealer with his car, the buyers, the gang cars with their men.
pub fn cts(id: &str, d: &Drug, nav: &dyn Fn(&str, Place) -> String) -> String {
    let beside = |p: Place, r: f32| Place { pos: p.pos + Vec3::new(p.yaw.cos(), 0.0, -p.yaw.sin()) * r, yaw: p.yaw };
    let at = d.deals.first().and_then(|x| x.path.first()).map(|n| n.at).unwrap_or_default();
    let mut s = nav("drv_nav", beside(at, 2.5));
    for (i, x) in d.deals.iter().enumerate() { s += &nav(&format!("buyer{i}_nav"), x.spot); }
    for (i, n) in d.deals.iter().map(|x| &x.path).chain([&d.home]).enumerate() { if let Some(e) = n.last() { s += &nav(&format!("end{i}_nav"), e.at); } }
    let car = |n: &str, t: &str, at: &str, g: &str| format!("$Vehicle:\t\"{id}_{n}\"\r\n$Vehicle type:\t\"{t}\"\r\n$Start nav:\t\"{id}_{at}\"\r\n$Group:\t\"{id}_{g}\"\r\n\r\n");
    let man = |n: &str, t: &str, at: &str, team: &str, g: &str, more: &str| format!("$Human:\t\"{id}_{n}\"\r\n$Char type:\t\"{t}\"\r\n$Start nav:\t\"{id}_{at}\"\r\n+Team:\t\"{team}\"\r\n{more}+Group:\t\"{id}_{g}\"\r\n\r\n");
    let mut v = String::from("#Vehicles\r\n") + &car("car", &d.car, "target_nav", "group");
    let mut h = String::from("#Humans\r\n") + &man("drv", &d.dealer, "drv_nav", "Civilian", "group", "");
    let mut g = format!("#Groups\r\n$Group:\t\"{id}_group\"\r\n\r\n");
    for (i, x) in d.deals.iter().enumerate() {
        h += &man(&format!("buyer{i}"), &x.buyer, &format!("buyer{i}_nav"), "Civilian", &format!("bg{i}"), "");
        g += &format!("$Group:\t\"{id}_bg{i}\"\r\n\r\n");
    }
    if let Some(q) = &d.gang {
        // far from everything: the script moves the car to a spot behind the player at once (teleport_vehicle_notoriety_pos)
        for k in 0..q.cars {
            v += &car(&format!("g{k}"), &q.car, "target_nav", &format!("gg{k}"));
            for m in 0..q.men { h += &man(&format!("g{k}m{m}"), &q.man, "drv_nav", &q.team, &format!("gg{k}"), "+AttackPlayerOnSight\r\n"); }
            g += &format!("$Group:\t\"{id}_gg{k}\"\r\n\r\n");
        }
    }
    s + &v + &h + &g
}

/// The generated Lua: the start puts everybody into the car, traffick178_app.rs calls the other functions as the level goes on.
pub fn lua(id: &str, d: &Drug) -> String {
    let mut s = format!("\tgroup_create(\"{id}_group\", true)\r\n\tgroup_create(\"{id}_bg0\", true)\r\n\tcharacter_add_vehicle(\"{id}_drv\", \"{id}_car\", 0)\r\n\tobjective_text(\"ACT_TRAFFIC_PROTECT_M\")\r\nend\r\n");
    s += &format!("function {id}_ride()\r\n\tcharacter_add_vehicle(\"#PLAYER#\", \"{id}_car\", 1)\r\nend\r\n");
    s += &format!("function {id}_seat()\r\n\tcharacter_add_vehicle(\"{id}_drv\", \"{id}_car\", 0)\r\nend\r\n");
    s += &format!("function {id}_heat()\r\n");
    if d.police > 0 { s += &format!("\tnotoriety_set_min(\"Police\", {})\r\n", d.police); }
    if let Some(g) = &d.gang { s += &format!("\tnotoriety_set_min(\"{}\", {})\r\n", g.team, d.gang_level); }
    s += &format!("end\r\nfunction {id}_back()\r\n\tobjective_text(\"ACT_TRAFFIC_NOT_IN_VEHICLE\")\r\nend\r\n");
    s += &format!("function {id}_drives()\r\n\tobjective_text(\"ACT_TRAFFIC_PROTECT_M\")\r\nend\r\n");
    s += &format!("function {id}_hit()\r\n\tmission_help_table_nag(\"ACT_TRAFFIC_DEALER_ATTACK\")\r\nend\r\n");
    s += &format!("function {id}_buyer_hit()\r\n\tmission_help_table_nag(\"ACT_TRAFFIC_BUYER_ATTACK\")\r\nend\r\n");
    s += &format!("function {id}_out()\r\n\t{id}_unmark()\r\n\tobjective_text(\"ACT_TRAFFIC_DEALING_PROTECT\")\r\n\tvehicle_exit(\"{id}_drv\")\r\nend\r\n");
    // VERIFIED (sub_821EFC80): an icon and the car effect stand on the last node of the path; here also the GPS line (GUESSED)
    s += &format!("{id}_cur = nil\r\nfunction {id}_unmark()\r\n\tif {id}_cur ~= nil then\r\n\t\tremove_marker_navpoint({id}_cur)\r\n\t\tmission_waypoint_remove()\r\n\t\t{id}_cur = nil\r\n\tend\r\nend\r\n");
    for i in 0..=d.deals.len() { s += &format!("function {id}_to{i}()\r\n\t{id}_unmark()\r\n\t{id}_cur = \"{id}_end{i}_nav\"\r\n\tadd_marker_navpoint({id}_cur, MINIMAP_ICON_LOCATION, INGAME_EFFECT_VEHICLE_LOCATION)\r\n\tmission_waypoint_add({id}_cur)\r\nend\r\n"); }
    for i in 0..d.deals.len() {
        let next = i + 1 < d.deals.len();
        s += &format!("function {id}_done{i}()\r\n\tobjective_text(\"{}\")\r\n{}end\r\n", if next { "ACT_TRAFFIC_DEAL_SUCCESS" } else { "ACT_TRAFFIC_DRIVE_HOME" }, if next { format!("\tgroup_create(\"{id}_bg{}\", true)\r\n", i + 1) } else { String::new() });
        s += &format!("function {id}_gone{i}()\r\n\tgroup_destroy(\"{id}_bg{i}\")\r\nend\r\n");
    }
    if let Some(g) = &d.gang {
        for k in 0..g.cars {
            s += &format!("function {id}_foe{k}()\r\n\tgroup_create(\"{id}_gg{k}\", true)\r\n");
            for m in 0..g.men { s += &format!("\tcharacter_add_vehicle(\"{id}_g{k}m{m}\", \"{id}_g{k}\", {m})\r\n"); }
            s += &format!("\twhile not(teleport_vehicle_notoriety_pos(\"{id}_g{k}\")) do\r\n\t\tdelay(0.2)\r\n\tend\r\n\tvehicle_chase(\"{id}_g{k}\", \"#PLAYER#\")\r\nend\r\n");
            s += &format!("function {id}_stop{k}()\r\n\tvehicle_stop_do(\"{id}_g{k}\")\r\nend\r\n");
            for m in 0..g.men { s += &format!("function {id}_out{k}_{m}()\r\n\tvehicle_exit(\"{id}_g{k}m{m}\")\r\n\tattack(\"{id}_g{k}m{m}\", \"#PLAYER#\")\r\nend\r\n"); }
            s += &format!("function {id}_away{k}()\r\n\tgroup_destroy(\"{id}_gg{k}\")\r\nend\r\n");
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn traffick178_tables() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
        let p = sr_formats::vpp::PackSet::open_dir(&dir).unwrap();
        let read = |n: &str| String::from_utf8_lossy(&p.read(n).unwrap()).into_owned();
        let spawn = read("notoriety_spawn.xtbl");
        for id in IDS {
            let c = read(&format!("{id}.cts"));
            let mut navs = crate::mission::defs::MissionDefs::default();
            navs.add_cts(c.as_bytes()).unwrap();
            let nav = |n: &str| navs.nav(n).map(|v| Place { pos: v.pos, yaw: v.engine_yaw() });
            let v = levels(id, &read(&format!("{id}.xtbl")), &c, &spawn, &nav);
            assert_eq!(v.len(), 8, "{id}");
            for (i, l) in v.iter().enumerate() {
                let d = l.drug.as_ref().unwrap();
                println!("{id} {} {} deals {:?} home {} weapons {:?} police {} gang {:?}", i + 1, d.car, d.deals.iter().map(|x| (x.buyer.as_str(), x.path.len())).collect::<Vec<_>>(), d.home.len(), d.weapons, d.police, d.gang);
                assert!((2..=5).contains(&d.deals.len()) && !d.home.is_empty() && d.deals.iter().all(|x| !x.path.is_empty() && !x.buyer.is_empty()));
                assert!(l.cash > 0 && l.respect > 0 && d.weapons[0] == ("Pistol".to_owned(), -1));
                assert_eq!(d.gang.is_some(), d.gang_level >= 2);
                if let Some(g) = &d.gang { assert!(g.cars > 0 && g.every.1 >= g.every.0 && !g.car.is_empty() && !g.man.is_empty()); }
            }
        }
    }
}
