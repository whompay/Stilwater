// SPDX-License-Identifier: Apache-2.0
//! act176 (#254): SR1 Hijacking - tables. The running part is hijack176_app.rs.
//! VERIFIED (retail <id>.xtbl + <id>.cts + HELP_TEXT_HIJACK): cars, driver, where the car starts, warehouse, seek / lost timers,
//! tail radius, stop damage, health multiplier, notoriety, cash, respect; rules: reach the car in time, ram or shoot it until the
//! damage meter is full, it stops, take it, bring it back to the warehouse.
//! Stop_Vehicle_Damage = percent of the car's hit points: VERIFIED s177 (HUD bar sub_821C7648: (max - now) / max / stop, clamped to 1).
//! GUESSED: where the driver goes, his speeds.
use crate::activity145::{Level, Place};

/// STILWATER_HIJACK176: Hijacking on / off (default ON since s178: won in lc / vk / wr and lost / wrecked / left LOOKED; =0 off).
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::activity145::on() && std::env::var("STILWATER_HIJACK176").map_or(true, |v| v.trim() != "0"))
}
pub const IDS: [&str; 3] = ["lc_hijack01", "vk_hijack01", "wr_hijack01"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hijack {
    pub car: String,
    /// driver: character type, team, weapon.
    pub driver: String,
    pub item: Option<String>,
    pub tail: f32,
    pub seek: f32,
    pub lost: f32,
    /// share of the car's hit points that makes it stop.
    pub stop: f32,
    pub hp: f32,
    pub noto: (String, u8),
    /// the driver speeds up once he is attacked.
    pub evade: bool,
}

fn field(b: &str, t: &str) -> String {
    b.split(&format!("<{t}>")).nth(1).and_then(|r| r.split('<').next()).unwrap_or("").trim().to_owned()
}
fn quoted(l: &str) -> &str { l.split('"').nth(1).unwrap_or("") }

/// (character type, item) of a `$Human` of the .cts.
fn human(cts: &str, name: &str) -> Option<(String, Option<String>)> {
    let b = cts.split("$Human:").skip(1).find(|b| quoted(b).eq_ignore_ascii_case(name))?;
    let get = |k: &str| b.lines().map(str::trim).find(|l| l.starts_with(k)).map(|l| quoted(l).to_owned());
    Some((get("$Char type:")?, get("+Item:")))
}

pub fn levels(x: &str, cts: &str, nav: &dyn Fn(&str) -> Option<Place>) -> Vec<Level> {
    let x = x.split("<TableDescription>").next().unwrap_or(x);
    let mut out = Vec::new();
    for l in x.split("<Level>").skip(1) {
        let l = l.split("</Level>").next().unwrap_or(l);
        let n = |t: &str| field(l, t).parse::<f32>().unwrap_or(0.0);
        let Some(at) = nav(&field(l, "Target_Start")) else { log::warn!("hijack176: no navpoint {}", field(l, "Target_Start")); continue };
        let (mut driver, item) = human(cts, &field(l, "Name")).unwrap_or_default();
        if driver.is_empty() || driver.eq_ignore_ascii_case("placeholder") { driver = "PD_X_M_GenericYoung-02".into(); } // lc level 4 has a placeholder in retail
        let h = Hijack {
            car: field(l, "Vehicle_Type"), driver, item, tail: n("Tail_Radius").max(30.0), seek: n("Seek_Timer"), lost: n("Lost_Timer").max(5.0),
            stop: (n("Stop_Vehicle_Damage") / 100.0).clamp(0.05, 0.9), hp: n("Health_multiplier").max(1.0), noto: (field(l, "Notoriety_type"), n("Notoriety_Level") as u8),
            evade: field(l, "Attack_Evade") == "true",
        };
        out.push(Level { ty: h.car.clone(), cash: n("Cash_Award") as i64, respect: n("Props_Award") as i64, at, goal: 1, duration: h.seek, hijack: Some(std::sync::Arc::new(h)), ..Default::default() });
    }
    out
}

/// The generated .cts part: the car and its driver.
pub fn cts(id: &str, h: &Hijack) -> String {
    let gang = !h.noto.0.eq_ignore_ascii_case("police") && !h.driver.to_ascii_lowercase().starts_with("pd_");
    let item = h.item.as_ref().map_or(String::new(), |i| format!("+Item:\t\"{i}\"\r\n"));
    format!("#Vehicles\r\n$Vehicle:\t\"{id}_car\"\r\n$Vehicle type:\t\"{}\"\r\n$Start nav:\t\"{id}_target_nav\"\r\n$Group:\t\"{id}_group\"\r\n\r\n#Humans\r\n$Human:\t\"{id}_drv\"\r\n$Char type:\t\"{}\"\r\n$Start nav:\t\"{id}_target_nav\"\r\n{item}+Team:\t\"{}\"\r\n+Group:\t\"{id}_group\"\r\n\r\n#Groups\r\n$Group:\t\"{id}_group\"\r\n\r\n",
        h.car, h.driver, if gang { h.noto.0.as_str() } else { "Civilian" })
}

/// The generated Lua: hijack176_app.rs calls the functions as the level goes on.
pub fn lua(id: &str, approach: &str, h: &Hijack) -> String {
    let mut s = approach.replace("> 110)", "> 150)");
    let mark = format!("\tadd_marker_vehicle(\"{id}_car\", MINIMAP_ICON_PROTECT_ACQUIRE, INGAME_EFFECT_VEHICLE_PROTECT_ACQUIRE)\r\n");
    s += &format!("\tcharacter_add_vehicle(\"{id}_drv\", \"{id}_car\", 0)\r\n\tmission_waypoint_remove()\r\n{mark}end\r\n");
    s += &format!("function {id}_seen()\r\n\tobjective_text(\"ACT_HIJACK_ATTACK\")\r\n\tmission_help_table_nag(\"ACT_HIJACK_TRAILING_MSG\")\r\nend\r\n");
    s += &format!("function {id}_losing()\r\n\tmission_help_table_nag(\"ACT_HIJACK_LOSING_MSG\")\r\nend\r\n");
    s += &format!("function {id}_stopped()\r\n\tobjective_text(\"ACT_HIJACK_STOPPED_MSG\")\r\n\tvehicle_exit(\"{id}_drv\")\r\nend\r\n");
    s += &format!("function {id}_have()\r\n\tremove_marker_vehicle(\"{id}_car\")\r\n\tmission_waypoint_add(\"{id}_goal_nav\")\r\n\tadd_marker_navpoint(\"{id}_goal_nav\", MINIMAP_ICON_LOCATION, INGAME_EFFECT_VEHICLE_LOCATION)\r\n\tobjective_text(\"ACT_HIJACK_DRIVING_MSG\")\r\nend\r\n");
    s += &format!("function {id}_chased()\r\n\tnotoriety_set_min(\"{}\", {})\r\n\tmission_help_table_nag(\"ACT_HIJACK_EVADE\")\r\nend\r\n", h.noto.0, h.noto.1);
    s += &format!("function {id}_left()\r\n\tmission_waypoint_remove()\r\n\tremove_marker_navpoint(\"{id}_goal_nav\")\r\n{mark}\tobjective_text(\"ACT_ESCORT_GETBACK_MSG\")\r\nend\r\n");
    s += &format!("function {id}_deliver()\r\n\tremove_marker_navpoint(\"{id}_goal_nav\")\r\n\tmission_waypoint_remove()\r\n\tobjective_text_clear()\r\n\tvehicle_hide(\"{id}_car\")\r\n\tdelay(1)\r\n\tmission_end_success(\"{id}\")\r\nend\r\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hijack176_tables() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
        let p = sr_formats::vpp::PackSet::open_dir(&dir).unwrap();
        for id in IDS {
            let s = |e: &str| String::from_utf8_lossy(&p.read(&format!("{id}.{e}")).unwrap()).into_owned();
            let v = levels(&s("xtbl"), &s("cts"), &|_| Some(Place::default()));
            assert_eq!(v.len(), 8, "{id}");
            for l in &v {
                let h = l.hijack.as_ref().unwrap();
                println!("{id} {h:?}");
                assert!(!h.car.is_empty() && h.seek >= 100.0 && h.stop > 0.0 && (1..=5).contains(&h.noto.1) && l.cash > 0);
            }
        }
    }
}
