// SPDX-License-Identifier: Apache-2.0
//! csgun110 (SR1_ISSUES #10, USER 2026-12-09): story characters held AK-47s through tss01_scene02 ("Blood In,
//! Blood Out", Troy at "C'mon, get on your feet"). Retail: nobody holds a gun there.
//!
//! Cause: every main actor of tss01_scene02 has `+Item: "ak47"` in the CTS (Dex, Gat, Julius, Troy, Saints a-c) and
//! the scene Lua never calls npc_unholster_best_weapon / inv_item_equip. cut32 only hid a firearm until a LATER
//! unholster/equip (`armed` shot); an actor that is never armed showed his +Item gun for the whole scene.
//! Retail data pattern (VERIFIED from the scene Lua): CTS +Item is the actor's INVENTORY, not what is in the hand.
//! tss_intro lists watchcase / spraycancut / baseball_bat / guns as +Item and still calls inv_item_equip for each prop
//! and npc_unholster_best_weapon for each gun at the drive-by (shot 17); tss_final01 uses set_human_cutscene_weapon.
//! So a +Item firearm stays holstered unless the scene unholsters or equips it.
//! STILWATER_CSGUN110=0 = old (a never-armed actor shows his +Item gun all scene).

/// csgun110: default ON, STILWATER_CSGUN110=0 = old behaviour.
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CSGUN110").map_or(true, |v| v.trim() != "0"))
}

/// csgun110: a firearm of an actor that the scene never unholsters / equips (`armed` None) stays holstered.
pub fn never_armed(armed: Option<usize>) -> bool {
    on() && armed.is_none()
}

#[cfg(test)]
mod tests {
    /// csgun110 census over every SR1 cutscene: actors with a firearm item, the shot it comes out (armed) and
    /// the scene's weapon Lua calls. `armed None` = csgun110 changes it (gun no longer drawn).
    #[test]
    fn csgun110_census() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
        let Ok(packs) = sr_formats::vpp::PackSet::open_dir(std::path::Path::new(&dir)) else { return };
        let (mut scenes, mut changed, mut kept) = (0, 0, 0);
        for name in crate::cutscene::def::all_names(&packs) {
            let Ok(d) = crate::cutscene::def::load(&packs, &name) else { continue };
            scenes += 1;
            let lua = packs.read(&format!("{name}.lua")).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
            let calls: Vec<String> = lua
                .lines()
                .map(|l| l.split("--").next().unwrap_or("").trim())
                .filter(|l| ["holster", "weapon", "inv_item", "equip"].iter().any(|k| l.to_ascii_lowercase().contains(k)))
                .map(|l| l.to_owned())
                .collect();
            for a in &d.actors {
                if a.items.is_empty() { continue; }
                let guns = a.items.iter().any(|(_, i)| crate::cutscene::runtime::is_firearm(i));
                let tag = if !guns { "PROP" } else if a.armed.is_none() { changed += 1; "HIDE110" } else { kept += 1; "ARMED" };
                println!("CSGUN110 {tag} {name} {} items {:?} armed {:?}", a.name, a.items, a.armed);
            }
            if !calls.is_empty() {
                println!("CSGUN110 LUA {name}: {}", calls.join(" | "));
            }
        }
        println!("CSGUN110 scenes {scenes} actors hidden {changed} armed kept {kept}");
    }
}
