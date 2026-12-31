// SPDX-License-Identifier: Apache-2.0
//! wheel168 (#307, USER s168): the retail SR1 item radial ("Drug Menu") for food / drinks / booze / weed.
//!
//! USER: "a smaller weapon wheel down in the right corner where if I open with Q, I can pick stuff from it with either dpad or
//! the arrow keys, depending on if it's kbm or gamepad ... there's a real icon for it when it's gamepad but make one for kbm".
//!
//! VERIFIED (recomp generated/saintsrow_recomp.*.cpp + project/build/saintsrow_loaded_image.bin, xtbls):
//! - HUD: user_interface.xtbl XBox2 cluster "Drug Menu" (485, 240) from the screen centre, parts North / East / South / West
//!   at 48 px scale .9; drawn inside the weapon radial draw sub_8229E600 (only while the radial is up, not in MP): centre
//!   glyph radial_dpad, timed radial_dpad_arrow on the picked direction, per slot drug_circle (+ drug_circle_glow when
//!   picked) + the item's drugs.xtbl Bitmap (greyed when sub_8245C938 'can use' is false). No count text.
//! - Inventory: player+2376 list, ONE node per item; sub_8245B518 gives a new node the first free slot index (0..4); the
//!   menu draws / selects slots 0..3 only (so 4 usable items). Store purchase (sub_822F5A30) = give item (sub_8245C6E0)
//!   + pay; the save stores the list of item defs (load sub_822064A8 re-adds them in order).
//! - Input sub_8229DFB0 (radial update): left stick picks the weapon slot and CLEARS the item pick; d-pad buttons 67 / 70
//!   / 68 / 69 (up / right / down / left) pick slot 0 / 1 / 2 / 3 and arm the arrow timer; the picked node (or -1 = empty
//!   slot) is kept. Close sub_8229DD58: picked item -> use it (sub_8245CB28) and keep the weapon; empty slot -> nothing.
//! - Use sub_8245CB28 -> anim sub_8245DA90: drug type switch (0 booze: gin_n_juice own clip, else liquor; 1 weed: bong /
//!   pipe / spliff own clips, else blunt; 2 food; 3 drink), stand vs move variant. GML1.xtbl Default actions 'powerup X'
//!   (+ ' move'): clip + 'apply drug' trigger frame; anim_foley.xtbl cue frames.
//! - Apply sub_8245CD98: Health_Restore = PERCENT of max health (x 0.01 x max, clamped); weed = the active damage
//!   modifier (player+2440) for Duration s; every drug starts a Duration timer. Damage sub_8244xxxx (recomp 6.cpp:18631):
//!   damage x (1 - Damage_Reduction x 0.01) while the weed effect is active.
//! GUESSED / not done: in a vehicle the item applies at once (retail 2384 path not traced); arrow fade 0.6 s;
//! 'move' clip when the player moves faster than 0.3 m/s; full inventory refuses the purchase (store check not traced).
//! STILWATER_ITEMWHEEL168=0 = c167_1 (hud32 inner ring, stacking items, no save).

use std::sync::{Mutex, OnceLock};

pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ITEMWHEEL168").map_or(true, |v| v.trim() != "0"))
}

/// ui178 DRUG178 (#44): the rest of the retail drug rules (level = points that run out, screen effect, sick, melee boost, the item in
/// the hand). DEFAULT OFF (never run in game yet); STILWATER_DRUG178=1 = on, off = the s168 state.
///
/// VERIFIED (exe): every item used gets a node with `Points` left that fall to 0 over `Duration` (sub_8245C2F0); drunk = sum of the
/// booze nodes, high = sum of the weed nodes, each fading in over 4 s for the picture (sub_8245B680, cvar 827ACEC4). From 100 points on
/// the player is sick: 'stand Vomit' (booze, first) or 'stand Cough' (weed) every 5..8 s until the level is under 50 (sub_8245BC58 /
/// sub_8245C0D0, cvars 827ACE98 / 9C, 827AD07C = 50); not in a vehicle. Booze and drinks set the one melee slot (sub_8245CD98: food and
/// drinks clear it): damage x (1 + Melee_Boost %) (sub_82459CD0), push x (1 + Beer_Muscles %) (sub_82457900). The retail exe loads the
/// 'Drug Effects' timer cluster of user_interface.xtbl but nothing reads it again and its alcohol icon is a 2 x 2 dummy cell: the timer
/// bars were cut, so they are not shown (STILWATER_DRUGTIMER178=1 draws them for testing).
pub fn drug178_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| on() && std::env::var("STILWATER_DRUG178").is_ok_and(|v| v.trim() == "1"))
}
pub fn timer178_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| drug178_on() && std::env::var("STILWATER_DRUGTIMER178").is_ok_and(|v| v.trim() == "1"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Food,
    Drink,
    Booze,
    Weed,
}

/// One drugs.xtbl record (VERIFIED fields).
#[derive(Clone, Debug)]
pub struct Def {
    pub name: String,
    pub label: String,
    pub bitmap: String,
    pub kind: Kind,
    /// Health_Restore (% of max health).
    pub health_pct: f32,
    /// Weed Damage_Reduction (%).
    pub dr_pct: f32,
    /// Booze Melee_Boost (%), not modelled.
    pub melee_pct: f32,
    /// Duration (s).
    pub duration: f32,
    /// ui178: Points (level this item adds), Beer_Muscles (%).
    pub points: f32,
    pub beer_pct: f32,
}

static DEFS: Mutex<Vec<Def>> = Mutex::new(Vec::new());

/// drugs.xtbl -> item defs (shops::load_catalog, loader thread).
pub fn register(tables: &sr_tables::TableSet, strings: &crate::mission::defs::Strings) {
    let Ok(t) = tables.get("drugs") else { log::warn!("wheel168: drugs.xtbl missing"); return };
    let mut v = Vec::new();
    for r in t.records() {
        let Some(name) = r.text_at("Name").map(|s| s.trim().to_owned()) else { continue };
        let Some(g) = r.child_ci("Drug_Type").and_then(|t| t.children.first()).map(|g| g.name.clone()) else { continue };
        let kind = match g.to_ascii_lowercase().as_str() { "food" => Kind::Food, "drink" => Kind::Drink, "booze" => Kind::Booze, "weed" => Kind::Weed, _ => continue };
        let f = |k: &str| r.f32_at(&format!("Drug_Type/{g}/{k}")).unwrap_or(0.0);
        let key = r.text_at("DisplayName").unwrap_or("").trim().to_owned();
        let label = strings.get(&key).map(|s| s.to_string()).filter(|s| !s.trim().is_empty()).unwrap_or_else(|| name.replace('_', " ")).to_ascii_uppercase();
        v.push(Def { label, bitmap: r.text_at("Bitmap").unwrap_or("").trim().to_owned(), kind, health_pct: f("Health_Restore"), dr_pct: f("Damage_Reduction"), melee_pct: f("Melee_Boost"), duration: r.f32_at("Duration").unwrap_or(0.0), points: r.f32_at("Points").unwrap_or(0.0), beer_pct: f("Beer_Muscles"), name });
    }
    log::info!("wheel168: {} drugs.xtbl items: {}", v.len(), v.iter().map(|d| format!("{} {:?} hp {}% dr {}% {}s", d.name, d.kind, d.health_pct, d.dr_pct, d.duration)).collect::<Vec<_>>().join(", "));
    *DEFS.lock().unwrap_or_else(|e| e.into_inner()) = v;
}

pub fn def(name: &str) -> Option<Def> {
    DEFS.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|d| d.name.eq_ignore_ascii_case(name)).cloned()
}

/// GML1.xtbl Default 'powerup' actions (VERIFIED): (action id, clip, 'apply drug' frame, anim_foley cues (cue, frame)).
pub const ACTIONS: [(&str, &str, f32, &[(&str, f32)]); 16] = [
    ("powerup food", "gml1_bs_sd_eat", 49.0, &[("ANI_GML1_EAT", 28.0)]),
    ("powerup food move", "gml1_bs_sd_eat", 49.0, &[("ANI_GML1_EAT", 28.0)]),
    ("powerup drink", "gml1_bs_sd_pwup_sd", 50.0, &[("ANI_GML1_PWRUPSTAND_40OZ01_2", 12.0), ("ANI_GML1_PWRUPSTAND_40OZ01_3", 74.0)]),
    ("powerup drink move", "gml1_bs_pwupm_sd", 35.0, &[("ANI_GML1_PWRUPMOVE_40OZ01_2", 22.0), ("ANI_GML1_PWRUPMOVE_40OZ01_3", 59.0)]),
    ("powerup liquor", "gml1_bs_sd_pwup_fo", 50.0, &[("ANI_GML1_PWRUPSTAND_40OZ01_2", 12.0), ("ANI_GML1_PWRUPSTAND_40OZ01_3", 74.0)]),
    ("powerup liquor move", "gml1_bs_pwupm_foty", 35.0, &[("ANI_GML1_PWRUPMOVE_40OZ01_2", 22.0), ("ANI_GML1_PWRUPMOVE_40OZ01_3", 59.0)]),
    ("powerup gin n juice", "gml1_bs_sd_pwup_gnj", 50.0, &[("ANI_GML1_PWRUPSTAND_40OZ01_2", 12.0), ("ANI_GML1_PWRUPSTAND_40OZ01_3", 74.0)]),
    ("powerup gin n juice move", "gml1_bs_pwupm_gnj", 35.0, &[("ANI_GML1_PWRUPMOVE_40OZ01_2", 22.0), ("ANI_GML1_PWRUPMOVE_40OZ01_3", 59.0)]),
    ("powerup spliff", "gml1_bs_sd_pwup_bl", 49.0, &[("ANI_GML1_PWRUPSTAND_BLUNT01_1", 18.0)]),
    ("powerup spliff move", "gml1_bs_pwupm_blnt", 53.0, &[("ANI_GML1_PWRUPMOVE_BLUNT01_1", 40.0)]),
    ("powerup blunt", "gml1_bs_sd_pwup_bl", 49.0, &[("ANI_GML1_PWRUPSTAND_BLUNT01_1", 18.0)]),
    ("powerup blunt move", "gml1_bs_pwupm_blnt", 53.0, &[("ANI_GML1_PWRUPMOVE_BLUNT01_1", 40.0)]),
    ("powerup pipe", "gml1_bs_sd_pwup_pp", 45.0, &[("ANI_GML1_PWRUPSTAND_BLUNT01_1", 18.0)]),
    ("powerup pipe move", "gml1_bs_pwupm_pp", 33.0, &[("ANI_GML1_PWRUPMOVE_BLUNT01_1", 40.0)]),
    ("powerup bong", "gml1_bs_sd_pwup_bg", 58.0, &[("ANI_GML1_PWRUPSTAND_BONG_1", 18.0)]),
    ("powerup bong move", "gml1_bs_pwupm_bg", 58.0, &[("ANI_GML1_PWRUPMOVE_BONG_1", 24.0)]),
];

/// ui178: GML1.xtbl Default 'stand Vomit' / 'stand Cough' (VERIFIED): (action id, clip, effect, effect start / end frame, foley cue, frame).
pub const SICK: [(&str, &str, &str, f32, f32, &str, f32); 2] = [
    ("stand Vomit", "gml1_bs_sd_vom", "vomit", 30.0, 50.0, "ANI_VOMIT_MALE", 20.0),
    ("stand Cough", "gml1_bs_sd_cough", "weed_cough", 10.0, 10.0, "ANI_PLAYER_COUGH", 11.0),
];
/// ui178: frame at which the smoke of a weed clip starts / ends ('tag start' / 'tag end', VERIFIED; the moving pipe clip has none).
fn smoke_frames(id: &str) -> Option<(f32, f32)> {
    Some(match id {
        "powerup blunt" | "powerup spliff" => (82.0, 102.0),
        "powerup blunt move" | "powerup spliff move" => (60.0, 80.0),
        "powerup bong" | "powerup bong move" => (68.0, 107.0),
        "powerup pipe" => (55.0, 70.0),
        _ => return None,
    })
}
/// ui178: the item mesh leaves the hand at this frame: 'impact end' of the bottle clips (GUESSED meaning), 120 for the bong (Prop
/// EndFrame, VERIFIED); None = with the clip.
fn prop_end(id: &str) -> Option<f32> {
    Some(match id {
        "powerup drink" | "powerup liquor" | "powerup gin n juice" => 87.0,
        "powerup drink move" | "powerup liquor move" | "powerup gin n juice move" => 62.0,
        "powerup bong" | "powerup bong move" => 120.0,
        _ => return None,
    })
}
/// ui178: items_3d.xtbl mesh of an item in the hand (VERIFIED table; the_fist = drugs.xtbl Static_Mesh), read from the player's files.
pub const MESHES: [(&str, &str); 12] = [
    ("40oz", "dolt45"), ("pipe", "p_pipe"), ("bong", "p_bong"), ("spliff", "p_spliff"), ("blunt", "p_blunt"), ("chicken_bazooms", "bazoom"),
    ("gin_n_juice", "ginjuice"), ("hennessy", "cognac"), ("krystal", "krystal"), ("large_softdrink", "softdrink"), ("the_fist", "fistburger"), ("burgera", "burgera"),
];

/// Key of an action's clip in Combat::anims.
pub fn anim_key(id: &str) -> String {
    format!("item168:{id}")
}

/// Retail sub_8245DA90 action pick (VERIFIED names), stand / move.
pub fn action_of(d: &Def, moving: bool) -> &'static str {
    let n = d.name.to_ascii_lowercase();
    let base = match d.kind {
        Kind::Food => "powerup food",
        Kind::Drink => "powerup drink",
        Kind::Booze if n == "gin_n_juice" => "powerup gin n juice",
        Kind::Booze => "powerup liquor",
        Kind::Weed if n == "bong" => "powerup bong",
        Kind::Weed if n == "pipe" => "powerup pipe",
        Kind::Weed if n == "spliff" => "powerup spliff",
        Kind::Weed => "powerup blunt",
    };
    ACTIONS.iter().find(|a| if moving { a.0.len() == base.len() + 5 && a.0.starts_with(base) && a.0.ends_with(" move") } else { a.0 == base }).map_or(base, |a| a.0)
}

/// Arrow key -> slot (N up, E right, S down, W left).
pub fn arrow_dir(code: winit::keyboard::KeyCode) -> Option<usize> {
    use winit::keyboard::KeyCode as K;
    match code { K::ArrowUp => Some(0), K::ArrowRight => Some(1), K::ArrowDown => Some(2), K::ArrowLeft => Some(3), _ => None }
}

/// Pad d-pad bits pressed this frame -> slot.
pub fn dpad_dir(pressed: u32) -> Option<usize> {
    use crate::input_device as p;
    if pressed & p::DPAD_UP != 0 { Some(0) } else if pressed & p::DPAD_RIGHT != 0 { Some(1) } else if pressed & p::DPAD_DOWN != 0 { Some(2) } else if pressed & p::DPAD_LEFT != 0 { Some(3) } else { None }
}

#[derive(Clone, Debug)]
struct Use {
    def: Def,
    key: String,
    t: f32,
    apply: f32,
    dur: f32,
    applied: bool,
    w: f32,
    cues: &'static [(&'static str, f32)],
    /// ui178: action id (smoke / prop frames).
    id: &'static str,
}

/// ui178: one running drug (retail node): points left, fade-in of the picture 0..1.
#[derive(Clone, Debug)]
struct Run178 {
    name: String,
    kind: Kind,
    left: f32,
    rate: f32,
    ramp: f32,
    dr_pct: f32,
    melee_pct: f32,
    beer_pct: f32,
    dur: f32,
}

/// ui178: vomit / cough state of one kind.
#[derive(Clone, Copy, Debug, Default)]
struct Sick178 {
    on: bool,
    /// Seconds to the next attack.
    wait: f32,
}

/// ui178: events of a frame for Combat (effects at the mouth).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fx178 {
    Vomit,
    Cough,
    Smoke,
}

/// The player's item inventory + the item radial state + active drug effects.
#[derive(Clone, Debug, Default)]
pub struct Inv {
    /// Item name (drugs.xtbl Name) per slot N, E, S, W.
    pub slots: [Option<String>; 4],
    /// Slot picked while the radial is held.
    pub sel: Option<usize>,
    arrow: f32,
    using: Option<Use>,
    /// Weed: (Damage_Reduction %, seconds left).
    weed: Option<(f32, f32)>,
    /// Booze: (Melee_Boost %, seconds left) - timer only.
    booze: Option<(f32, f32)>,
    /// Slot to use (set on radial release).
    pub pending: Option<usize>,
    /// ui178: running drugs (oldest first), index names of the ones that own the damage / melee slots.
    runs: Vec<Run178>,
    /// The booze / drink / food node that owns the melee slot, the weed node that owns the damage slot (retail player+2436 / +2440).
    slot_booze: Option<u32>,
    slot_weed: Option<u32>,
    ids: Vec<u32>,
    next_id: u32,
    sick: [Sick178; 2],
    /// Sick clip running: (SICK index, time, length, weight).
    fit: Option<(usize, f32, f32, f32)>,
    rnd: u32,
    pub fx178: Vec<Fx178>,
}

pub const SAVE_PREFIX: &str = "item168:";

impl Inv {
    pub fn count(&self) -> usize {
        self.slots.iter().flatten().count()
    }
    pub fn full(&self) -> bool {
        self.slots.iter().all(Option::is_some)
    }
    /// Retail sub_8245B518: the first free slot. None = full.
    pub fn add(&mut self, name: &str) -> Option<usize> {
        let k = self.slots.iter().position(Option::is_none)?;
        self.slots[k] = Some(name.to_owned());
        log::info!("wheel168: + {name} -> slot {k} ({} items)", self.count());
        Some(k)
    }
    /// d-pad / arrow key while the radial is held (retail sub_8229DFB0).
    pub fn press(&mut self, dir: usize) {
        if dir >= 4 { return; }
        if self.sel != Some(dir) { crate::sfx::play_ui("SYS_MENU_SCROLL"); } // GUESSED cue (same as the weapon radial)
        self.sel = Some(dir);
        self.arrow = 1.0;
        log::info!("wheel168: pick slot {dir} = {:?}", self.slots[dir]);
    }
    /// The left stick / mouse picked a weapon: the item pick is dropped (retail).
    pub fn clear_sel(&mut self) {
        if self.sel.take().is_some() { log::info!("wheel168: item pick cleared (weapon picked)"); }
    }
    /// Radial closed (retail sub_8229DD58): an item pick means no weapon change; a filled slot is queued for use
    /// (`pending`, Combat::update starts it). True = an item slot was picked.
    pub fn release(&mut self) -> bool {
        self.arrow = 0.0;
        match self.sel.take() {
            Some(k) => {
                if self.slots[k].is_some() { self.pending = Some(k); }
                log::info!("wheel168: radial closed on item slot {k} ({:?})", self.slots[k]);
                true
            }
            None => false,
        }
    }
    pub fn busy(&self) -> bool {
        self.using.is_some()
    }
    /// Use the item in `slot` (retail sub_8245CB28): removed from the inventory now, effect at the clip's 'apply drug'
    /// frame. `dur_of` = loaded clip length by Combat::anims key. False = nothing used.
    pub fn start(&mut self, slot: usize, moving: bool, in_vehicle: bool, health: &mut sr_gameplay::Health, dur_of: impl Fn(&str) -> Option<f32>) -> bool {
        if self.busy() || slot >= 4 { return false; }
        let Some(name) = self.slots[slot].clone() else { return false };
        let Some(d) = def(&name) else { log::warn!("wheel168: no drugs.xtbl def for {name}"); return false };
        self.slots[slot] = None;
        let id = action_of(&d, moving);
        let a = ACTIONS.iter().find(|a| a.0 == id).copied();
        let key = anim_key(id);
        match (in_vehicle, a, dur_of(&key)) {
            (false, Some(a), Some(dur)) => {
                log::info!("wheel168: use {} (slot {slot}) action '{id}' clip {} {:.2} s, apply at frame {} ({} left)", d.name, a.1, dur, a.2, self.count());
                self.using = Some(Use { def: d, key, t: 0.0, apply: a.2 / 30.0, dur, applied: false, w: 0.0, cues: a.3, id });
            }
            _ => {
                log::info!("wheel168: use {} (slot {slot}) at once ({}) ({} left)", d.name, if in_vehicle { "in a vehicle, GUESSED" } else { "clip not loaded" }, self.count());
                self.apply(&d, health);
            }
        }
        true
    }
    fn apply(&mut self, d: &Def, h: &mut sr_gameplay::Health) {
        let before = h.current;
        if d.health_pct > 0.0 { h.heal(h.maximum * d.health_pct * 0.01); }
        if drug178_on() {
            self.next_id += 1;
            let id = self.next_id;
            self.runs.push(Run178 { name: d.name.clone(), kind: d.kind, left: d.points, rate: d.points / d.duration.max(0.1), ramp: 0.0, dr_pct: d.dr_pct, melee_pct: d.melee_pct, beer_pct: d.beer_pct, dur: d.duration });
            self.ids.push(id);
            if d.kind == Kind::Weed { self.slot_weed = Some(id); } else { self.slot_booze = Some(id); } // retail: food / drinks take the slot too (0 %)
            let (b, w) = self.level178();
            log::info!("drug178: {} {:?} +{} points over {} s -> drunk {b:.0} high {w:.0}, melee x{:.2} push x{:.2}", d.name, d.kind, d.points, d.duration, self.melee_mul178().0, self.melee_mul178().1);
        } else {
        match d.kind {
            Kind::Weed => self.weed = Some((d.dr_pct, d.duration)),
            Kind::Booze => self.booze = Some((d.melee_pct, d.duration)),
            _ => {}
        }
        }
        log::info!("wheel168: applied {} ({:?}): health {:.1} -> {:.1} of {:.0} (+{}% max){}", d.name, d.kind, before, h.current, h.maximum, d.health_pct,
            if d.kind == Kind::Weed { format!(", damage reduction {}% for {} s", d.dr_pct, d.duration) } else { String::new() });
    }
    /// Per frame (Combat::update): use clip clock, apply, cues, effect timers, the player's damage scale.
    pub fn tick(&mut self, dt: f32, health: &mut sr_gameplay::Health, pos: glam::Vec3) {
        let dt = dt.clamp(0.0, 0.1);
        self.arrow = (self.arrow - dt / 0.6).max(0.0);
        let mut done = None;
        if let Some(u) = self.using.as_mut() {
            let t0 = u.t;
            u.t += dt;
            for (cue, f) in u.cues {
                let at = f / 30.0;
                if t0 <= at && u.t > at { crate::sfx::play(cue, Some(pos), 1.0); }
            }
            u.w = if u.t > u.dur - 0.2 { (u.w - dt / 0.2).max(0.0) } else { (u.w + dt / 0.15).min(1.0) };
            if !u.applied && u.t >= u.apply.min(u.dur) {
                u.applied = true;
                done = Some(u.def.clone());
            }
            if u.t >= u.dur { self.using = None; }
        }
        if let Some(d) = done { self.apply(&d, health); }
        for e in [&mut self.weed, &mut self.booze] {
            if let Some((_, left)) = e.as_mut() {
                *left -= dt;
                if *left <= 0.0 { *e = None; log::info!("wheel168: drug effect ended"); }
            }
        }
        health.damage_scale = self.weed.map_or(1.0, |(dr, _)| (1.0 - dr * 0.01).clamp(0.0, 1.0));
        if drug178_on() { self.step178(dt, health); }
    }

    /// ui178: (drunk, high) in points (retail player+2444 / +2448).
    pub fn level178(&self) -> (f32, f32) {
        self.runs.iter().fold((0.0, 0.0), |(b, w), r| match r.kind { Kind::Booze => (b + r.left, w), Kind::Weed => (b, w + r.left), _ => (b, w) })
    }
    fn owner(&self, id: Option<u32>) -> Option<&Run178> {
        let k = self.ids.iter().position(|x| Some(*x) == id)?;
        self.runs.get(k)
    }
    /// ui178: melee damage and push factors of the drink that owns the slot.
    pub fn melee_mul178(&self) -> (f32, f32) {
        self.owner(self.slot_booze).map_or((1.0, 1.0), |r| (1.0 + r.melee_pct * 0.01, 1.0 + r.beer_pct * 0.01))
    }
    fn rand178(&mut self) -> f32 {
        self.rnd = self.rnd.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.rnd >> 8) as f32 / (1u32 << 24) as f32
    }
    fn step178(&mut self, dt: f32, health: &mut sr_gameplay::Health) {
        for r in &mut self.runs {
            r.left -= r.rate * dt;
            r.ramp = (r.ramp + dt / 4.0).min(1.0);
        }
        let mut k = 0;
        while k < self.runs.len() {
            if self.runs[k].left > 0.0 { k += 1; continue; }
            let (r, id) = (self.runs.remove(k), self.ids.remove(k));
            if self.slot_booze == Some(id) { self.slot_booze = None; }
            if self.slot_weed == Some(id) { self.slot_weed = None; }
            log::info!("drug178: {} is over", r.name);
        }
        health.damage_scale = self.owner(self.slot_weed).map_or(1.0, |r| (1.0 - r.dr_pct * 0.01).clamp(0.0, 1.0));
        // picture
        let vis = self.runs.iter().fold((0.0, 0.0), |(b, w), r| match r.kind { Kind::Booze => (b + r.left * r.ramp, w), Kind::Weed => (b, w + r.left * r.ramp), _ => (b, w) });
        let dead = health.is_dead();
        sr_render::drug178::set_level(if dead { Default::default() } else { sr_render::drug178::Level { drunk: vis.0 * 0.01, high: vis.1 * 0.01 } });
        if dead { self.fit = None; return; }
        // sick: booze first, weed only while not booze-sick
        let (b, w) = self.level178();
        for (i, lvl) in [(0usize, b), (1, w)] {
            if !self.sick[i].on && lvl >= 100.0 {
                // first attack: the shorter of 5..8 s and the use clip's length + 1 s
                let rest = self.using.as_ref().map_or(1.0, |u| (u.dur - u.t).max(0.0) + 1.0);
                let r = 5.0 + 3.0 * self.rand178();
                self.sick[i] = Sick178 { on: true, wait: r.min(rest) };
                log::info!("drug178: {} at {lvl:.0} points, sick ({} in {:.1} s)", if i == 0 { "drunk" } else { "high" }, SICK[i].0, self.sick[i].wait);
            } else if self.sick[i].on && lvl < 50.0 {
                self.sick[i].on = false;
                log::info!("drug178: {} at {lvl:.0} points, no longer sick", if i == 0 { "drunk" } else { "high" });
            }
            if self.sick[i].on { self.sick[i].wait -= dt; }
        }
    }
    /// ui178: per frame from Combat: start / run the sick clip. `free` = on foot, on the ground, nothing else in the way;
    /// `dur_of` = clip length by Combat::anims key. Pushes the mouth effects of the frame to `fx178`.
    pub fn sick178(&mut self, dt: f32, free: bool, pos: glam::Vec3, dur_of: impl Fn(&str) -> Option<f32>) {
        self.fx178.clear();
        if !drug178_on() { return; }
        let dt = dt.clamp(0.0, 0.1);
        if self.fit.is_none() && free && self.using.is_none() {
            let i = if self.sick[0].on { 0 } else { 1 };
            if self.sick[i].on && self.sick[i].wait <= 0.0 {
                let r = 5.0 + 3.0 * self.rand178();
                self.sick[i].wait = r;
                if let Some(d) = dur_of(&anim_key(SICK[i].0)) {
                    self.fit = Some((i, 0.0, d, 0.0));
                    log::info!("drug178: {} ({d:.2} s), next in {r:.1} s", SICK[i].0);
                } else { log::warn!("drug178: clip for {} not loaded", SICK[i].0); }
            }
        }
        if !free { self.fit = None; }
        let step = |f: f32, t0: f32, t1: f32| t0 <= f / 30.0 && t1 > f / 30.0;
        if let Some((i, t, d, w)) = self.fit.as_mut() {
            let (t0, k) = (*t, SICK[*i]);
            *t += dt;
            *w = if *t > *d - 0.25 { (*w - dt / 0.25).max(0.0) } else { (*w + dt / 0.2).min(1.0) };
            if step(k.6, t0, *t) { crate::sfx::play(k.5, Some(pos), 1.0); }
            if k.3 == k.4 {
                if step(k.3, t0, *t) { self.fx178.push(Fx178::Cough); }
            } else if *t >= k.3 / 30.0 && *t <= k.4 / 30.0 {
                self.fx178.push(Fx178::Vomit);
            }
            if *t >= *d { self.fit = None; }
        }
        if let Some(u) = &self.using && let Some((a, b)) = smoke_frames(u.id) && u.t >= a / 30.0 && u.t <= b / 30.0 {
            self.fx178.push(Fx178::Smoke);
        }
    }
    /// ui178: the sick clip on the body: (Combat::anims key, time, weight).
    pub fn fit178(&self) -> Option<(String, f32, f32)> {
        self.fit.filter(|f| f.3 > 0.0).map(|(i, t, d, w)| (anim_key(SICK[i].0), t.min(d), w))
    }
    /// ui178: model key of the item in the right hand now.
    pub fn prop178(&self) -> Option<String> {
        if !drug178_on() { return None; }
        let u = self.using.as_ref()?;
        if prop_end(u.id).is_some_and(|f| u.t > f / 30.0) || u.t > u.dur - 0.1 { return None; }
        Some(format!("item178:{}", u.def.name.to_ascii_lowercase()))
    }
    /// ui178: timers for the (cut) retail timer bars: (item bitmap, share left 0..1) of the drink and the weed slot.
    pub fn timers178(&self) -> [Option<(String, f32)>; 2] {
        let one = |id: Option<u32>| self.owner(id).filter(|r| matches!(r.kind, Kind::Booze | Kind::Weed))
            .and_then(|r| Some((def(&r.name)?.bitmap, (r.left / (r.rate * r.dur).max(1e-3)).clamp(0.0, 1.0))));
        [one(self.slot_booze), one(self.slot_weed)]
    }
    /// The use clip on the body now: (Combat::anims key, time, weight).
    pub fn anim(&self) -> Option<(&str, f32, f32)> {
        self.using.as_ref().filter(|u| u.w > 0.0).map(|u| (u.key.as_str(), u.t.min(u.dur), u.w))
    }
    /// HUD of the item radial.
    pub fn hud(&self, pad: bool) -> sr_ui::DrugMenu168 {
        let bm = |s: &Option<String>| s.as_deref().and_then(def).map(|d| d.bitmap);
        sr_ui::DrugMenu168 {
            slots: [bm(&self.slots[0]), bm(&self.slots[1]), bm(&self.slots[2]), bm(&self.slots[3])],
            sel: self.sel,
            arrow: self.arrow,
            pad,
            usable: !self.busy(),
            name: self.sel.and_then(|k| self.slots[k].as_deref()).and_then(def).map(|d| d.label).unwrap_or_default(),
        }
    }
    /// Save: one "item168:<slot>:<name>" per item (SaveGame::unlocked_items; old saves have none -> empty inventory).
    pub fn to_save(&self, out: &mut Vec<String>) {
        out.retain(|s| !s.starts_with(SAVE_PREFIX));
        for (k, n) in self.slots.iter().enumerate() {
            if let Some(n) = n { out.push(format!("{SAVE_PREFIX}{k}:{n}")); }
        }
    }
    pub fn from_save(list: &[String]) -> Self {
        let mut inv = Self::default();
        for s in list.iter().filter_map(|s| s.strip_prefix(SAVE_PREFIX)) {
            if let Some((k, n)) = s.split_once(':') && let Ok(k) = k.trim().parse::<usize>() && k < 4 && inv.slots[k].is_none() {
                inv.slots[k] = Some(n.trim().to_owned());
            }
        }
        inv.rnd = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.subsec_nanos());
        if drug178_on() { sr_render::drug178::set_level(Default::default()); } // ui178: a load starts sober
        log::info!("wheel168: save -> {} items {:?}", inv.count(), inv.slots);
        inv
    }
}

/// QA only: STILWATER_ITEM168_QA="2:GIVE chicken_bazooms,3:HURT 60,4:Q+,5:U,6:Q-,..." on the qa19 live clock
/// (STILWATER_QA_LIVE). Events: GIVE <name>, HURT <hp>, Q+ / Q- (hold / release Q), U R D L (arrow keys, the window key
/// path), PU PR PD PL (pad d-pad, the pad path), LOG.
pub fn qa_due() -> Vec<String> {
    static Q: Mutex<Option<Vec<(f32, String)>>> = Mutex::new(None);
    let mut g = Q.lock().unwrap_or_else(|e| e.into_inner());
    let q = g.get_or_insert_with(|| {
        std::env::var("STILWATER_ITEM168_QA").unwrap_or_default().split(',').filter_map(|e| {
            let (t, k) = e.split_once(':')?;
            Some((t.trim().parse::<f32>().ok()?, k.trim().to_owned()))
        }).collect()
    });
    if q.is_empty() { return Vec::new(); }
    let now = crate::qa_live::QA_T145.load(std::sync::atomic::Ordering::Relaxed) as f32 / 1000.0;
    if now <= 0.0 { return Vec::new(); }
    let (due, rest): (Vec<_>, Vec<_>) = std::mem::take(q).into_iter().partition(|(t, _)| *t <= now);
    *q = rest;
    due.into_iter().map(|(_, k)| k).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn d(name: &str, kind: Kind) -> Def {
        Def { name: name.into(), label: name.into(), bitmap: name.into(), kind, health_pct: 60.0, dr_pct: 25.0, melee_pct: 0.0, duration: 60.0, points: 20.0, beer_pct: 0.0 }
    }
    #[test]
    fn wheel168_inventory_and_actions() {
        let mut inv = Inv::default();
        assert_eq!(inv.add("a"), Some(0));
        assert_eq!(inv.add("b"), Some(1));
        assert_eq!(inv.add("c"), Some(2));
        assert_eq!(inv.add("d"), Some(3));
        assert_eq!(inv.add("e"), None);
        inv.slots[1] = None;
        assert_eq!(inv.add("f"), Some(1)); // first free slot (retail)
        let mut v = vec!["map55:x".to_string()];
        inv.to_save(&mut v);
        let back = Inv::from_save(&v);
        assert_eq!(back.slots, inv.slots);
        assert_eq!(Inv::from_save(&["map55:x".to_string()]).count(), 0); // old save = empty
        assert_eq!(action_of(&d("chicken_bazooms", Kind::Food), false), "powerup food");
        assert_eq!(action_of(&d("chicken_bazooms", Kind::Food), true), "powerup food move");
        assert_eq!(action_of(&d("gin_n_juice", Kind::Booze), true), "powerup gin n juice move");
        assert_eq!(action_of(&d("krystal", Kind::Booze), false), "powerup liquor");
        assert_eq!(action_of(&d("blunt", Kind::Weed), false), "powerup blunt");
        assert_eq!(action_of(&d("bong", Kind::Weed), true), "powerup bong move");
        assert_eq!(action_of(&d("large_softdrink", Kind::Drink), false), "powerup drink");
        inv.press(2);
        assert!(inv.release());
        assert_eq!(inv.pending, Some(2));
        assert!(!inv.release());
    }
    #[test]
    fn wheel168_effects() {
        *DEFS.lock().unwrap() = vec![d("chicken_bazooms", Kind::Food), Def { dr_pct: 50.0, health_pct: 0.0, ..d("pipe", Kind::Weed) }];
        let mut h = sr_gameplay::Health::with_maximum(200.0);
        h.current = 50.0;
        let mut inv = Inv::default();
        inv.add("chicken_bazooms");
        inv.add("pipe");
        assert!(inv.start(0, false, true, &mut h, |_| None)); // vehicle: at once
        assert_eq!(h.current, 170.0); // 60 % of 200
        assert!(inv.start(1, false, false, &mut h, |_| Some(2.0))); // clip: effect at frame 45
        for _ in 0..10 { inv.tick(0.1, &mut h, glam::Vec3::ZERO); } // 1.0 s < frame 45 (1.5 s)
        assert_eq!(h.damage_scale, 1.0);
        for _ in 0..6 { inv.tick(0.1, &mut h, glam::Vec3::ZERO); }
        assert_eq!(h.damage_scale, 0.5);
        h.damage(40.0, sr_gameplay::DeathCause::Damage);
        assert_eq!(h.current, 150.0);
        assert_eq!(inv.count(), 0);
    }
    /// ui178 DRUG178: retail node rules (points run out over Duration, stacking, melee slot, sick from 100 to 50).
    #[test]
    fn drug178_levels_and_sickness() {
        if !drug178_on() { return; }
        let mut h = sr_gameplay::Health::with_maximum(1000.0);
        let mut inv = Inv::default();
        let krystal = Def { points: 75.0, duration: 30.0, melee_pct: 45.0, beer_pct: 300.0, health_pct: 0.0, dr_pct: 0.0, ..d("krystal", Kind::Booze) };
        let soda = Def { points: 20.0, duration: 60.0, health_pct: 20.0, ..d("large_softdrink", Kind::Drink) };
        let bong = Def { points: 80.0, duration: 30.0, dr_pct: 65.0, health_pct: 0.0, ..d("bong", Kind::Weed) };
        inv.apply(&krystal, &mut h);
        assert_eq!(inv.level178(), (75.0, 0.0));
        let (m, p) = inv.melee_mul178();
        assert!((m - 1.45).abs() < 1e-5 && (p - 4.0).abs() < 1e-5);
        let step = |inv: &mut Inv, h: &mut sr_gameplay::Health, s: f32| for _ in 0..(s * 20.0) as usize { inv.tick(0.05, h, glam::Vec3::ZERO); inv.sick178(0.05, true, glam::Vec3::ZERO, |_| Some(2.0)); };
        step(&mut inv, &mut h, 6.0); // 75 -> 60
        assert!((inv.level178().0 - 60.0).abs() < 0.5 && !inv.sick[0].on);
        inv.apply(&krystal, &mut h); // 135: sick
        step(&mut inv, &mut h, 2.0);
        assert!(inv.sick[0].on && inv.fit.is_some());
        inv.apply(&soda, &mut h); // a drink takes the melee slot
        assert_eq!(inv.melee_mul178(), (1.0, 1.0));
        step(&mut inv, &mut h, 40.0); // both over
        assert_eq!(inv.level178(), (0.0, 0.0));
        assert!(!inv.sick[0].on);
        inv.apply(&bong, &mut h);
        step(&mut inv, &mut h, 1.0);
        assert!((h.damage_scale - 0.35).abs() < 1e-4);
        step(&mut inv, &mut h, 30.0);
        assert_eq!(h.damage_scale, 1.0);
    }
}
