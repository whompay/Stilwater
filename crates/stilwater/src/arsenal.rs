// SPDX-License-Identifier: Apache-2.0
//! play2: the full SR1 weapon set on top of `combat.rs` (adopted from the
//! weapons2 seam, reduced to what the exe needs).
//!
//! - **Slots**: one weapon per `Category` of weapons.xtbl (`WPNCAT_*`, the
//!   retail categories). The slot ORDER of [`SLOTS`] is GUESSED.
//! - **Clips**: per `Animation_Group`, from the GML1.xtbl group states /
//!   actions by ID (`stand ready`, `stand fire`, `attack a`, `throw item`,
//!   `reload`, `walk ready ...`). Groups that only override a few IDs fall
//!   back along [`group_chain`] (chains GUESSED from the shared clip prefixes:
//!   Mac10/SMG/Revolver use `gml1_ps_*`, Shot Gun uses `gml1_ak_*`).
//! - **Projectiles**: thrown weapons and the RPG fly with `Projectile_Info`
//!   (Speed, Fuse_Time, Linear_Damp, Restitution, Gravity) and explode with the
//!   explosions.xtbl record named by the weapon's `Explosion`.
//! - **Pickups**: killed armed peds drop a weapon of their rank
//!   (spawn_info_ranks.xtbl weapon chances) with `pickup_info`
//!   min..max ammo.

use crate::combat::{Capsule, Clip, CombatTarget, ShotWorld, ray_capsule};
use glam::Vec3;
use sr_gameplay::{ExplosionProfile, Weapon};
use std::collections::HashMap;

/// (weapons.xtbl `Category`, HUD label) per slot; number keys 1..=8.
pub const SLOTS: [(&str, &str); 8] = [
    ("WPNCAT_MELEE", "Melee"),
    ("WPNCAT_PISTOL", "Pistol"),
    ("WPNCAT_SUB_MACHINE_GUN", "SMG"),
    ("WPNCAT_SHOTGUN", "Shotgun"),
    ("WPNCAT_RIFLE", "Rifle"),
    ("WPNCAT_THROWN", "Thrown"),
    ("WPNCAT_SPECIAL", "Special"),
    ("WPNCAT_DRUG", "Drink"),
];

/// Slot index of a weapon (by its `Category`).
pub fn slot_of(w: &Weapon) -> Option<usize> {
    SLOTS
        .iter()
        .position(|(c, _)| c.eq_ignore_ascii_case(w.category.trim()))
}

/// The player can carry it: it has a slot and is not a cutscene prop.
pub fn carryable(w: &Weapon) -> bool {
    slot_of(w).is_some()
        && !w
            .flags
            .iter()
            .any(|f| f.eq_ignore_ascii_case("cutscene only"))
}

/// Held-mesh files per weapon. Every file name is in the retail packs; a
/// weapon without its own mesh in the data uses the closest one (marked
/// stand-in, GUESSED).
pub fn mesh_names(weapon: &str) -> &'static [&'static str] {
    match weapon.to_ascii_lowercase().as_str() {
        "glock" | "glockl" => &["p_glock21c.smesh_xbox2"],
        "beretta" | "desert eagle" | "desert_eagle_gold" | "tanya_pistol" => &["p_glock21c.smesh_xbox2"], // stand-in
        "magnum" | "magnuml" => &["p_colt_anaconda.smesh_xbox2"],
        "mac10" | "mac10l" => &["p_mac_10.smesh_xbox2"],
        "tec9" => &["p_tec9.smesh_xbox2"],
        "tec9b" => &["p_tec9b.smesh_xbox2"],
        "twelve_gauge" | "pimpcane" => &["p_dblb_shotgun.smesh_xbox2"],
        "pump_action_shotgun" => &["cut_shotgun.smesh_xbox2", "p_dblb_shotgun.smesh_xbox2"],
        "spas12" => &["p_spas_12.smesh_xbox2"],
        "spas12b" => &["p_spas_12b.smesh_xbox2"],
        "ak47" | "ak47l" | "m16" => &["cut_ak47.smesh_xbox2"], // m16: stand-in
        "sniper_rifle" => &["p_sniper.smesh_xbox2"],
        "rpg_launcher" => &["p_rpg.smesh_xbox2"],
        "rpg_laser" => &["p_laser_rpg.smesh_xbox2"],
        "grenade" => &["hand_grenade.smesh_xbox2"],
        "molotov" => &["p_molotov.smesh_xbox2"],
        "pipe_bomb" => &["p_pipebomb.smesh_xbox2"],
        "knife" | "knifel" => &["p_knife.smesh_xbox2"],
        "baseball_bat" => &["p_batwood.smesh_xbox2"],
        "tire_iron" => &["p_tire_iron.smesh_xbox2"],
        "nightstick" => &["p_tonfa.smesh_xbox2"],
        "kabob" => &["p_kab.smesh_xbox2"],
        "pcp" => &["p_pcp.smesh_xbox2"],
        _ => &[],
    }
}

/// Mesh of a flying projectile (`Projectile_Info/Model`).
pub fn projectile_mesh(model: &str) -> Option<&'static str> {
    Some(match model.to_ascii_lowercase().as_str() {
        "grenade" => "hand_grenade.smesh_xbox2",
        "pipe_bomb" => "p_pipebomb.smesh_xbox2",
        "molotov" => "p_molotov.smesh_xbox2",
        "rpg_projectile" => "rpgprojectile.smesh_xbox2",
        _ => return None,
    })
}

/// Groups searched for a state ID, most specific first (GUESSED chains).
pub fn group_chain(group: &str) -> Vec<String> {
    let g = group.to_ascii_lowercase();
    let tail: &[&str] = match g.as_str() {
        "mac10" | "smg" | "revolver" => &["pistol"],
        "spas12" | "sawedoff" => &["shot gun", "ak"],
        "shot gun" | "sniper" | "rpg" => &["ak"],
        "melee 2h" | "knife" | "nightstick" | "stun gun" | "pimpslap" | "pimp" | "thrown" => {
            &["melee 1h", "melee"]
        }
        "melee 1h" => &["melee"],
        _ => &[],
    };
    let mut out = vec![g.clone()];
    out.extend(tail.iter().map(|s| s.to_string()));
    out.push("default".into());
    out
}

/// GML1.xtbl IDs that play a clip, in preference order.
fn clip_ids(c: Clip) -> &'static [&'static str] {
    match c {
        Clip::Ready => &["stand ready", "combat stand"],
        Clip::Fire => &["stand fire", "attack a", "throw item"],
        Clip::Reload => &["reload"],
        Clip::ReloadMove => &["walk reload"],
        Clip::ReloadRun => &["run reload", "walk reload"], // anim33: shotgun has its own RelMv_B
        Clip::FireMove => &["walk fire"], // anim33: shotgun / rpg / sniper / sawedoff / spas12 groups
        Clip::FireRun => &["run fire", "walk fire"], // anim33
        Clip::WalkF => &["walk ready"],
        Clip::WalkB => &["walk ready back"],
        Clip::WalkL => &["walk ready left"],
        Clip::WalkR => &["walk ready right"],
        Clip::JogF => &["run ready"],
        Clip::JogB => &["run ready back"],
        Clip::JogL => &["run ready left"],
        Clip::JogR => &["run ready right"],
    }
}

/// GML1.xtbl: group (lower case) -> state / action ID (lower case) -> clip.
#[derive(Clone, Debug, Default)]
pub struct GroupClips {
    pub groups: HashMap<String, HashMap<String, String>>,
    /// play136 DRAW136: group -> 'stand to ready' action (clip, 'weapon raised' trigger frame), GML1.xtbl VERIFIED
    /// (Pistol gml1_ps_sd_to_rd frame 4, AK gml1_ak_sd_to_rd 4, RPG gml1_rl_sd_to_rd 6, Sniper gml1_sr_sd_to_rd 9).
    pub raise136: HashMap<String, (String, f32)>,
}

impl GroupClips {
    pub fn from_table(t: &sr_tables::Table) -> Self {
        fn walk(e: &sr_tables::Element, out: &mut HashMap<String, String>) {
            if let (Some(id), Some(file)) = (e.text_at("ID"), e.text_at("Animation/Filename")) {
                let clip = file
                    .trim()
                    .trim_end_matches(".animx")
                    .trim_end_matches(".ANIMX")
                    .to_ascii_lowercase();
                out.entry(id.trim().to_ascii_lowercase()).or_insert(clip);
                return;
            }
            for c in &e.children {
                walk(c, out);
            }
        }
        // play136: 'stand to ready' Action + its 'weapon raised' trigger frame
        fn raise(e: &sr_tables::Element) -> Option<(String, f32)> {
            if e.name == "Action" && e.text_at("ID").is_some_and(|i| i.trim().eq_ignore_ascii_case("stand to ready")) {
                let clip = e.text_at("Animation/Filename")?.trim().to_ascii_lowercase().trim_end_matches(".animx").to_owned();
                let f = e.path("Triggers").and_then(|t| t.children.iter().filter(|c| c.name == "Trigger")
                    .find(|c| c.text_at("Name").is_some_and(|n| n.trim().eq_ignore_ascii_case("weapon raised"))).and_then(|c| c.f32_at("Frame")))?;
                return Some((clip, f));
            }
            e.children.iter().find_map(raise)
        }
        let mut raise136 = HashMap::new();
        let mut groups = HashMap::new();
        // <Skeleton_Set><Groups><Group><group>name</group>...
        let sets = t.records().iter().flat_map(|r| r.children_named("Groups")).flat_map(|g| g.children_named("Group"));
        for r in sets {
            let Some(name) = r.text_at("group") else { continue };
            let mut ids = HashMap::new();
            walk(r, &mut ids);
            if let Some(x) = raise(r) { raise136.insert(name.trim().to_ascii_lowercase(), x); } // play136
            groups.insert(name.trim().to_ascii_lowercase(), ids);
        }
        Self { groups, raise136 }
    }

    /// play136 DRAW136: the group's (or its fallback chain's) 'stand to ready' clip + 'weapon raised' frame.
    pub fn raise136(&self, group: &str) -> Option<(String, f32)> {
        group_chain(group).iter().find_map(|g| self.raise136.get(g).cloned())
    }

    /// play151 RELAX151 (#276): a GML1 state of the group's own chain (never Default), e.g. Pistol "stand" = gml1_ps_sd.
    pub fn state151(&self, group: &str, id: &str) -> Option<String> {
        group_chain(group).iter().find_map(|g| self.groups.get(g).and_then(|m| m.get(id)).cloned())
    }

    /// Clip name for `clip` in weapon animation group `group`.
    pub fn resolve(&self, group: &str, clip: Clip) -> Option<String> {
        let chain = group_chain(group);
        for id in clip_ids(clip) {
            for g in &chain {
                if let Some(f) = self.groups.get(g).and_then(|m| m.get(*id)) {
                    return Some(f.clone());
                }
            }
        }
        None
    }
}

/// explosions.xtbl name (lower case) -> profile.
pub fn explosions(tables: &sr_tables::TableSet) -> HashMap<String, ExplosionProfile> {
    let mut out = HashMap::new();
    let Ok(t) = tables.get("explosions") else {
        log::warn!("arsenal: explosions.xtbl not found");
        return out;
    };
    for r in t.records() {
        let Some(n) = r.text_at("Name") else { continue };
        let f = |p: &str| r.f32_at(p);
        out.insert(
            n.trim().to_ascii_lowercase(),
            ExplosionProfile {
                radius_m: f("Radius").unwrap_or(0.0),
                damage_max: f("Damage_Max").unwrap_or(0.0),
                damage_min: f("Damage_Min").unwrap_or(0.0),
                player_damage_max: f("Damage_Max_Player"),
                player_damage_min: f("Damage_Min_player"),
                impulse: f("Impulse").unwrap_or(0.0),
            },
        );
    }
    out
}

/// items_inventory.xtbl: name (lower case) -> (held mesh file, store cost).
/// VERIFIED: `Mesh/Filename` (`.smeshx` = `.smesh_xbox2` in the packs) and
/// `Cost` of every weapon.
pub fn inventory_items(tables: &sr_tables::TableSet) -> HashMap<String, (Option<String>, i64)> {
    let mut out = HashMap::new();
    let Ok(t) = tables.get("items_inventory") else { return out };
    for r in t.records() {
        let Some(n) = r.text_at("Name") else { continue };
        let mesh = r.text_at("Mesh/Filename").map(|f| {
            let f = f.trim().to_ascii_lowercase();
            match f.strip_suffix(".smeshx") {
                Some(stem) => format!("{stem}.smesh_xbox2"),
                None => f,
            }
        });
        out.insert(n.trim().to_ascii_lowercase(), (mesh, r.i64_at("Cost").unwrap_or(0)));
    }
    out
}

/// Extra per-weapon fields `sr-gameplay` does not keep.
#[derive(Clone, Debug, Default)]
pub struct WeaponExtra {
    /// `Projectile_Info/Gravity` (0 = rockets fly straight); default 1.
    pub gravity: f32,
    /// `Fire_Damage_Per_Second` (molotov).
    pub fire_dps: f32,
    /// `pickup_info` min / max ammo.
    pub pickup_ammo: (u32, u32),
}

impl WeaponExtra {
    pub fn from_record(r: &sr_tables::Element) -> Self {
        let a = r.f32_at("pickup_info/min_ammo_given").unwrap_or(0.0).max(0.0) as u32;
        let b = r.f32_at("pickup_info/max_ammo_given").unwrap_or(0.0).max(0.0) as u32;
        Self {
            gravity: r.f32_at("Projectile_Info/Gravity").unwrap_or(1.0),
            fire_dps: r.f32_at("Fire_Damage_Per_Second").unwrap_or(0.0),
            pickup_ammo: (a.min(b), a.max(b)),
        }
    }
}

/// Seconds a molotov's fire burns the targets in its radius (GUESSED; the
/// retail sticky fire spreads and burns over time).
pub const MOLOTOV_BURN_SECONDS: f32 = 3.0;
/// Upward tilt added to the aim for a throw (GUESSED arc).
pub const THROW_LIFT: f32 = 0.22;

/// A flying grenade / molotov / pipe bomb / rocket.
#[derive(Clone, Debug)]
pub struct Projectile {
    pub weapon: String,
    pub model: String,
    pub pos: Vec3,
    pub vel: Vec3,
    /// Seconds left; `None` = explodes on impact.
    pub fuse: Option<f32>,
    pub gravity: f32,
    pub damp: f32,
    pub restitution: f32,
    pub travelled: f32,
    pub range: f32,
    pub explosion: Option<String>,
    pub spin: f32,
}

impl Projectile {
    pub fn launch(w: &Weapon, extra: &WeaponExtra, origin: Vec3, aim: Vec3) -> Self {
        let p = w.projectile.clone().unwrap_or_default();
        let rocket = extra.gravity == 0.0;
        let dir = if rocket {
            aim.normalize_or(Vec3::NEG_Z)
        } else {
            (aim.normalize_or(Vec3::NEG_Z) + Vec3::Y * THROW_LIFT).normalize()
        };
        let speed = if p.speed > 0.0 { p.speed } else { 20.0 };
        Self {
            weapon: w.name.clone(),
            model: p.model.clone(),
            pos: origin,
            vel: dir * speed,
            fuse: (p.fuse_ms > 0.0).then_some(p.fuse_ms / 1000.0),
            gravity: extra.gravity * 9.81,
            damp: p.linear_damp.max(0.0),
            restitution: p.restitution.clamp(0.0, 1.0),
            travelled: 0.0,
            range: w.range_max_m.max(25.0),
            explosion: w.explosion.clone(),
            spin: 0.0,
        }
    }

    /// Advance; returns the detonation point when it goes off.
    pub fn step(&mut self, dt: f32, world: &impl ShotWorld, targets: &[CombatTarget]) -> Option<Vec3> {
        if let Some(f) = self.fuse.as_mut() {
            *f -= dt;
            if *f <= 0.0 {
                return Some(self.pos);
            }
        }
        self.vel.y -= self.gravity * dt;
        self.vel /= 1.0 + dt * self.damp;
        self.spin += dt * self.vel.length();
        let step = self.vel * dt;
        let len = step.length();
        if len < 1e-5 {
            return None;
        }
        let dir = step / len;
        let impact = self.fuse.is_none();
        if impact {
            for t in targets {
                if ray_capsule(self.pos, dir, t.capsule, len).is_some() {
                    return Some(self.pos + dir * len);
                }
            }
        }
        match world.shot_ray(self.pos, dir, len + 0.05) {
            Some((d, p, n)) => {
                if impact {
                    return Some(p);
                }
                self.pos = self.pos + dir * (d - 0.05).max(0.0) + n * 0.05;
                let vn = self.vel.dot(n);
                if vn < 0.0 {
                    // Bounce, then friction along the surface (GUESSED 0.6).
                    self.vel -= n * vn * (1.0 + self.restitution);
                    // motion13: a real bounce loses 40 %; resting/rolling contact (every frame)
                    // gets the same loss per 1/60 s of REAL time instead of per render frame.
                    self.vel *= if -vn > 1.0 { 0.6 } else { (60.0 * 0.6_f32.ln() * dt).exp() };
                }
            }
            None => self.pos += step,
        }
        self.travelled += len;
        if impact && self.travelled > self.range * 2.0 {
            return Some(self.pos);
        }
        None
    }
}

/// A capsule centre for explosion distance tests.
pub fn capsule_centre(c: &Capsule) -> Vec3 {
    (c.bottom + c.top) * 0.5
}

/// Weapon chances of a spawn_info_ranks.xtbl record: (firearm chance %,
/// [(weapon, chance)]) from the first `weapon_chances_*` block.
pub fn rank_firearms(r: &sr_tables::Element) -> (f32, Vec<(String, f32)>) {
    for block in r.children.iter().filter(|c| c.name.to_ascii_lowercase().starts_with("weapon_chances")) {
        let Some(fa) = block.child_ci("firearm_weapon_chances") else { continue };
        let equip = fa.f32_at("category_equip_chance").unwrap_or(0.0);
        let list = fa
            .child_ci("weapon_equip_chances")
            .map(|l| {
                l.children
                    .iter()
                    .filter_map(|e| Some((e.text_at("weapon")?.trim().to_ascii_lowercase(), e.f32_at("chance").unwrap_or(0.0))))
                    .collect()
            })
            .unwrap_or_default();
        return (equip, list);
    }
    (0.0, Vec::new())
}

/// Deterministic pick from weighted chances with `roll` in 0..1.
pub fn pick_weighted(list: &[(String, f32)], roll: f32) -> Option<&str> {
    let total: f32 = list.iter().map(|w| w.1.max(0.0)).sum();
    if total <= 0.0 {
        return None;
    }
    let mut x = roll.clamp(0.0, 0.9999) * total;
    for (n, c) in list {
        if x < c.max(0.0) {
            return Some(n);
        }
        x -= c.max(0.0);
    }
    list.last().map(|w| w.0.as_str())
}

/// A weapon lying in the world.
#[derive(Clone, Debug)]
pub struct Pickup {
    pub weapon: String,
    pub ammo: u32,
    pub pos: Vec3,
    pub age: f32,
}

/// Pickups vanish after this long (GUESSED).
pub const PICKUP_SECONDS: f32 = 30.0;
/// Walk-over radius (GUESSED).
pub const PICKUP_RADIUS: f32 = 1.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chains_end_in_default() {
        assert_eq!(group_chain("SMG"), vec!["smg", "pistol", "default"]);
        assert_eq!(group_chain("Thrown").last().unwrap(), "default");
    }

    #[test]
    fn weighted_pick() {
        let l = vec![("a".to_string(), 20.0), ("b".to_string(), 80.0)];
        assert_eq!(pick_weighted(&l, 0.1), Some("a"));
        assert_eq!(pick_weighted(&l, 0.5), Some("b"));
        assert_eq!(pick_weighted(&[], 0.5), None);
    }

    #[test]
    fn real_data_arsenal() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
        let packs = std::sync::Arc::new(sr_formats::vpp::PackSet::open_dir(&dir).unwrap());
        let tables = sr_tables::TableSet::from_packset(packs.clone());
        let all = Weapon::load_all(&tables).unwrap();
        let carry: Vec<_> = all.iter().filter(|w| carryable(w)).collect();
        assert!(carry.len() >= 25, "{} carryable", carry.len());
        for w in &carry {
            for m in mesh_names(&w.name) {
                assert!(packs.contains(m), "{m} missing");
            }
        }
        let gml = GroupClips::from_table(&tables.get("GML1").unwrap());
        for w in &carry {
            assert!(gml.resolve(&w.animation_group, Clip::Ready).is_some(), "{} ready", w.name);
            assert!(gml.resolve(&w.animation_group, Clip::Fire).is_some(), "{} fire", w.name);
        }
        let ex = explosions(&tables);
        assert!(ex.contains_key("grenade") && ex.contains_key("rpg"));
    }
}
