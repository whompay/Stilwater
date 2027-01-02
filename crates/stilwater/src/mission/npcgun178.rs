// SPDX-License-Identifier: Apache-2.0
//! mis178 NPCGUN178: mission gunmen carry and fire their own retail weapon. Before, every one of them held and fired the
//! pistol (NPC_GUN_SLOT), also the 17 rocket launcher men of tss02 / lc05 / lc10 / vk06b. Weapon = the .cts `+Item`, else a
//! weighted pick from the character's rank firearms (the table the street drops already use). From weapons.xtbl: model,
//! magazine, refire delay, damage relation, pellets, AI range, NPC fire cue, projectile + explosion of the rocket launcher.
//! GUESSED: burst lengths, pauses, hit chance (the engine's old distance rule), damage scale (glock = the old damage).
//! DEFAULT ON since s190 (10 missions played by bot), STILWATER_NPCGUN178=0 = old.

use sr_gameplay::Weapon;
use std::collections::HashMap;
use std::sync::Arc;

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_NPCGUN178").map_or(true, |v| v.trim() != "0"))
}

/// Which GML1 clip set the gun is held with.
pub const PISTOL: u8 = 0;
pub const RIFLE: u8 = 1;
pub const ROCKET: u8 = 2;
pub const SNIPER: u8 = 3;

#[derive(Clone, Debug)]
pub struct Arm {
    pub name: String,
    pub kind: u8,
    /// Damage to the player / to another NPC per trigger pull, relative to the glock.
    pub dmg: f32,
    pub dmg_npc: f32,
    pub refire: f32,
    /// Shots per burst (1 = single).
    pub burst: u32,
    pub mag: u32,
    pub range: f32,
    pub sound: String,
    pub rocket: bool,
}

impl Arm {
    /// `None` = not a gun an NPC fires here (melee, thrown, props): he keeps the old pistol.
    pub fn from_weapon(w: &Weapon) -> Option<Arm> {
        if w.is_melee() || w.damage_max_player <= 0.0 { return None; }
        let g = w.animation_group.to_ascii_lowercase();
        let rocket = g == "rpg";
        if g == "thrown" || (w.is_projectile() && !rocket) { return None; }
        let kind = match g.as_str() { "ak" | "shot gun" | "spas12" => RIFLE, "rpg" => ROCKET, "sniper" => SNIPER, _ => PISTOL };
        let refire = (w.refire_ms as f32 / 1000.0).max(0.05);
        // auto weapons (<= 150 ms) fire short bursts, the rest single shots
        let burst = if refire <= 0.15 { 4 } else { 1 };
        Some(Arm {
            name: w.name.to_ascii_lowercase(),
            kind,
            dmg: (w.damage_max_player / 90.0).clamp(0.05, 2.5),
            dmg_npc: (w.damage_max_npc / 150.0).clamp(0.05, 3.0),
            refire,
            burst,
            mag: w.magazine_size.max(1),
            range: w.ai_range_max_m.clamp(20.0, 90.0),
            sound: w.fire_sound.to_ascii_uppercase().replace("_PLAYER", "_NPC"),
            rocket,
        })
    }
    /// Seconds to the next shot after `n` shots of the current burst; `r` 0..1. The second value = the burst goes on.
    pub fn next(&self, n: u32, r: f32) -> (f32, bool) {
        if self.rocket { return (4.0 + 2.0 * r, false); }
        if n < self.burst { return (self.refire, true); }
        (if self.burst > 1 { 0.7 + 0.8 * r } else { (0.5 + 0.4 * r).max(self.refire) }, false)
    }
}

/// Weapon catalogue -> arms (one Arc per weapon name).
#[derive(Default)]
pub struct Arms { by_name: HashMap<String, Option<Arc<Arm>>> }

impl Arms {
    pub fn get(&mut self, name: &str, catalog: &HashMap<String, (Weapon, crate::combat::WeaponVisual)>) -> Option<Arc<Arm>> {
        let k = name.trim().to_ascii_lowercase();
        if let Some(a) = self.by_name.get(&k) { return a.clone(); }
        if catalog.is_empty() { return None; } // tables still loading
        let a = catalog.get(&k).and_then(|(w, _)| Arm::from_weapon(w)).map(Arc::new);
        if let Some(a) = &a { log::info!("npcgun178: {k}: {a:?}"); }
        self.by_name.insert(k, a.clone());
        a
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(name: &str, group: &str, refire: u32, player: f32, npc: f32, mag: u32) -> Weapon {
        Weapon { name: name.into(), animation_group: group.into(), refire_ms: refire, damage_max_player: player, damage_max_npc: npc, magazine_size: mag, ai_range_max_m: 100.0,
            fire_sound: format!("{}_FIRE_PLAYER", name.to_ascii_uppercase()), class: sr_gameplay::WeaponClass::Unknown, ..Default::default() }
    }

    #[test]
    fn npcgun178_kinds_bursts_and_sound() {
        let ak = Arm::from_weapon(&w("ak47", "AK", 125, 40.0, 130.0, 30)).unwrap();
        assert_eq!((ak.kind, ak.burst, ak.sound.as_str(), ak.mag), (RIFLE, 4, "AK47_FIRE_NPC", 30));
        assert!(ak.next(1, 0.5).1 && (ak.next(1, 0.5).0 - 0.125).abs() < 1e-6 && !ak.next(4, 0.5).1);
        let g = Arm::from_weapon(&w("glock", "Pistol", 300, 90.0, 150.0, 12)).unwrap();
        assert!((g.dmg - 1.0).abs() < 1e-6 && (g.dmg_npc - 1.0).abs() < 1e-6 && g.burst == 1 && g.kind == PISTOL);
        let r = Arm::from_weapon(&w("rpg_launcher", "RPG", 2000, 750.0, 1500.0, 1)).unwrap();
        assert!(r.rocket && r.kind == ROCKET && r.next(1, 0.0).0 >= 2.0);
        assert!(Arm::from_weapon(&w("grenade", "Thrown", 0, 1000.0, 1000.0, 1)).is_none());
        assert!(Arm::from_weapon(&w("camera", "Pistol", 0, 0.0, 0.0, 10)).is_none());
    }
}
