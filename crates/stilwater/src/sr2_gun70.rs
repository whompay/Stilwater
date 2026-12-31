// SPDX-License-Identifier: Apache-2.0
//! combat70 (session 70): SR2-mode PLAYER FIREARMS. Before s70 the SR2 player had fists only (inv_weapon_add_temporary
//! AR200_ss03 on the tss01 boat was a stub). STILWATER_GUN70 (=0 old: no player guns).
//! API: crate::sr2_combat::give_player_gun69(name) (story70 registers inv_weapon_add_temporary with it), remove_player_gun70(),
//! player_gun70(). QA: STILWATER_GUN70_QA=<weapon> gives the gun at the first SR2 walk frame.
//! RETAIL DATA (weapons.xtbl, read at runtime; compiled-in fallback = the same numbers, VERIFIED dump _engine_scratch/s35/sr2/x_common):
//! - Magazine_Size, Damage_Max/NPC_Damage (damage dealt to NPCs: glock 150, AR200 185, AR200_ss03 400), Time_Management/Refire_Delay
//!   (glock 150 ms, AR200 100 ms), Trigger_Type (single = one shot per click, burst/automatic = hold), Range_Max,
//!   PlayerWeaponSpread Player_Spread_Min/Max (deg) + SpreadMovementMultipliers walk/run/sprint/fine aim, Player_To_Spread_Max
//!   (read as: shots to reach max spread, GUESSED) / Player_To_Spread_Min (read as: ms back to min, GUESSED),
//!   Audio Fire_Sound / Reload_Sound / No_Ammo_Sound, Animation_Group (Pistol / AK / Shotgun), Player_Combat_Ready_MS (body stays
//!   turned to the aim after a shot), Tracer_Frequency.
//! GUESSED (marked): aim = camera centre ray (third person; RMB = fine aim x0.5 spread), aim assist cone (tweak), hit capsule
//!   0.35 m x 1.85 m, vehicle hit sphere + hit points, reserve ammo (temporary weapons = unlimited reserve), reload time,
//!   muzzle offsets for the rifle, flash / tracer look (retail muzz_md / gun_tracer effects not decoded), weapon -> mesh mapping.
use glam::{Mat4, Quat, Vec3};
use sr_anim::sr2_pose::Sr2Clip;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use winit::keyboard::KeyCode;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::sr2_combat::enabled() && std::env::var("STILWATER_GUN70").map_or(true, |v| v.trim() != "0"))
}

/// tweak70 value or the default (rows may not exist yet).
fn tw(key: &str, def: f32) -> f32 { crate::tweak70::index(key).map_or(def, crate::tweak70::get) }

#[derive(Clone, Debug)]
pub(crate) struct Stats {
    pub name: String,
    mag: u32,
    dmg: f32,
    refire: f32,
    auto: bool,
    spread: (f32, f32),
    to_max: f32,
    to_min: f32,
    mv: [f32; 4], // walk run sprint fine-aim
    range: f32,
    fire: String,
    reload: String,
    dry: String,
    group: String,
    ready: f32,
    // gun75 (session 75): more retail weapons.xtbl / ammo.xtbl fields
    pub(crate) pellets: u32,     // Shots_Per_Round (shotguns 4, pimpcane 9; else 1)
    pub(crate) cone: f32,        // Fire_Cone_Angle (deg, pellet cone)
    pub(crate) dmg_min: f32,     // Damage_Min/NPC_Damage (at Range_Max, linear falloff GUESSED)
    pub(crate) ammo_type: String, // Ammo (ammo.xtbl Name, reserve shared per ammo type)
    pub(crate) slot: String,     // Inv_Slot (pistol / smg / shotgun / rifle / launcher ...)
    pub(crate) class: String,    // Weapon_Class
    pub(crate) max_reserve: u32, // ammo.xtbl Max_in_Reserve
    pub(crate) pick: (u32, u32), // pickup_info min/max_ammo_given
    // gun76 (session 76): retail weapons.xtbl look fields
    pub(crate) category: String,  // Category (WPNCAT_PISTOL ... = retail hud reticule / radial category)
    pub(crate) muzzle_fx: String, // Muzzle_Effect (muzz_handgun_nl / muzz_mac / muzz_lg / muzz_md / muzz_minigun)
    pub(crate) tracer_fx: String, // Tracer_Effect (gun_tracer / sniper_tracer)
    pub(crate) tracer_freq: u32,  // Tracer_Frequency (missing = 1, GUESSED: a tracer every Nth shot)
    // gun79 (session 79): retail Audio/Fire_Release_Sound, Audio/Hit_Wall_Sound, Audio/ImpactFoleyFlesh, Brass
    pub(crate) release79: String,
    pub(crate) hit_wall79: String,
    pub(crate) flesh79: String,
    pub(crate) brass79: String,
    // gun103 (session 103): retail Flags 'brass during reload only', spread crouch multiplier, SpreadDynamicMultipliers
    // (crouch / walk / run / sprint: > 1 faster recovery), Ragdoll_Force_Shoot (weapon power -> camera kick scale)
    pub(crate) brass_reload103: bool,
    pub(crate) crouch103: f32,
    pub(crate) dyn103: [f32; 4],
    pub(crate) rag103: f32,
}
impl Stats { /** trainer184: damage per second at the muzzle (picks the best gun of a slot) */ pub(crate) fn score184(&self) -> f32 { self.dmg * self.pellets.max(1) as f32 / self.refire.max(0.05) }
 pub(crate) fn mag75(&self) -> u32 { self.mag } pub(crate) fn group75(&self) -> &str { &self.group } }

/// weapons.xtbl fallback rows (VERIFIED dump): name, mag, NPC_Damage, refire ms, trigger auto, spread min/max, to max, to min ms,
/// walk/run/sprint/fine mult, range, fire, reload, dry, group, combat ready ms.
const FALLBACK: &[(&str, u32, f32, f32, bool, f32, f32, f32, f32, [f32; 4], f32, &str, &str, &str, &str, f32)] = &[
    ("glock", 12, 150., 150., false, 0.1, 3.0, 3., 200., [1.5, 1.8, 2.0, 0.5], 120., "GLOCK_FIRE", "GLOCK_RELOAD", "GLOCK_DRY", "Pistol", 3000.),
    ("AR200", 100, 185., 100., true, 1.0, 3.5, 2., 750., [1.5, 1.8, 2.0, 0.5], 240., "M249_FIRE_PLAYER", "M16_RELOAD", "M16_DRY", "AK", 3000.),
    ("AR200_ss03", 100, 400., 100., true, 1.0, 3.0, 5., 500., [1.5, 1.8, 2.0, 0.5], 240., "M249_FIRE_PLAYER", "M16_RELOAD", "M16_DRY", "AK", 3000.),
];

fn fallback(name: &str) -> Option<Stats> {
    FALLBACK.iter().find(|r| r.0.eq_ignore_ascii_case(name)).map(|r| Stats {
        name: r.0.to_string(), mag: r.1, dmg: r.2, refire: r.3 / 1000., auto: r.4, spread: (r.5, r.6), to_max: r.7, to_min: r.8 / 1000., mv: r.9,
        range: r.10, fire: r.11.into(), reload: r.12.into(), dry: r.13.into(), group: r.14.into(), ready: r.15 / 1000.,
        pellets: 1, cone: 0., dmg_min: 0., ammo_type: if r.14 == "Pistol" { "Bullet Pistol".into() } else { "Bullet Rifle".into() }, slot: if r.14 == "Pistol" { "pistol".into() } else { "rifle".into() },
        class: if r.14 == "Pistol" { "pistol".into() } else { "rifle".into() }, max_reserve: if r.14 == "Pistol" { 250 } else { 500 }, pick: (5, 15),
        category: if r.14 == "Pistol" { "WPNCAT_PISTOL".into() } else { "WPNCAT_RIFLE".into() }, muzzle_fx: if r.14 == "Pistol" { "muzz_handgun_nl".into() } else { "muzz_md".into() },
        tracer_fx: "gun_tracer".into(), tracer_freq: 1,
        release79: if r.11 == "M249_FIRE_PLAYER" { "M249_RELEASE_PLAYER".into() } else { String::new() }, hit_wall79: "IMP_METAL_HIT".into(), flesh79: String::new(), brass79: if r.14 == "Pistol" { "Pistol".into() } else { "Rifle".into() },
        brass_reload103: false, crouch103: 0.8, dyn103: [1.2, 0.75, 0.75, 0.75], rag103: if r.14 == "Pistol" { 150. } else { 120. },
    })
}

pub(crate) fn from_xtbl(inst: &sr_formats::sr2_tables::Sr2Install, name: &str) -> Option<Stats> {
    let x = inst.xtbl("weapons").ok()?;
    let ammo = inst.xtbl("ammo").ok();
    from_xtbl_rec(&x, ammo.as_ref(), name)
}
/// gun75: one weapons.xtbl record -> Stats (ammo = ammo.xtbl for Max_in_Reserve).
pub(crate) fn from_xtbl_rec(x: &sr_formats::sr2_tables::Xtbl, ammo: Option<&sr_formats::sr2_tables::Xtbl>, name: &str) -> Option<Stats> {
    let r = x.records().iter().find(|r| r.get("Name").is_some_and(|n| n.eq_ignore_ascii_case(name)))?;
    let fb = fallback(name);
    let sp = "PlayerWeaponSpread/SpreadMinMax";
    let trig = r.get("Trigger_Type").unwrap_or("single").to_ascii_lowercase();
    let mvm = |k: &str, d: f32| r.f32(&format!("{sp}/SpreadMovementMultipliers/Movement_Multiplier_{k}")).unwrap_or(d);
    Some(Stats {
        name: r.get("Name").unwrap_or(name).to_string(),
        mag: r.f32("Magazine_Size").map_or(fb.as_ref().map_or(12, |f| f.mag), |v| v.max(1.) as u32),
        dmg: r.f32("Damage_Max/NPC_Damage").unwrap_or(100.),
        refire: r.f32("Time_Management/Refire_Delay").unwrap_or(150.) / 1000.,
        auto: trig != "single",
        spread: (r.f32(&format!("{sp}/Player_Spread_Min")).unwrap_or(1.0), r.f32(&format!("{sp}/Player_Spread_Max")).unwrap_or(3.0)),
        to_max: r.f32("PlayerWeaponSpread/SpreadDynamics/Player_To_Spread_Max").unwrap_or(3.),
        to_min: r.f32("PlayerWeaponSpread/SpreadDynamics/Player_To_Spread_Min").unwrap_or(300.) / 1000.,
        mv: [mvm("Walk", 1.5), mvm("Run", 1.8), mvm("Sprint", 2.0), mvm("Fine_Aim", 0.5)],
        range: r.f32("Range_Max").unwrap_or(120.),
        fire: r.get("Audio/Fire_Sound").unwrap_or("GLOCK_FIRE").to_string(),
        reload: r.get("Audio/Reload_Sound").unwrap_or("GLOCK_RELOAD").to_string(),
        dry: r.get("Audio/No_Ammo_Sound").unwrap_or("GLOCK_DRY").to_string(),
        group: r.get("Animation_Group").unwrap_or("Pistol").to_string(),
        ready: r.f32("Player_Combat_Ready_MS").unwrap_or(3000.) / 1000.,
        pellets: r.f32("Shots_Per_Round").map_or(1, |v| v.max(1.) as u32),
        cone: r.f32("Fire_Cone_Angle").unwrap_or(0.),
        dmg_min: r.f32("Damage_Min/NPC_Damage").unwrap_or(0.),
        ammo_type: r.get("Ammo").unwrap_or("Bullet Pistol").to_string(),
        slot: r.get("Inv_Slot").unwrap_or("pistol").to_ascii_lowercase(),
        class: r.get("Weapon_Class").unwrap_or("pistol").to_ascii_lowercase(),
        max_reserve: {
            let a = r.get("Ammo").unwrap_or("Bullet Pistol");
            ammo.and_then(|t| t.records().iter().find(|q| q.get("Name").is_some_and(|n| n.eq_ignore_ascii_case(a)))).and_then(|q| q.f32("Max_in_Reserve")).map_or(250, |v| v.max(0.) as u32)
        },
        pick: (r.f32("pickup_info/min_ammo_given").map_or(5, |v| v as u32), r.f32("pickup_info/max_ammo_given").map_or(15, |v| v as u32)),
        category: r.get("Category").filter(|c| c.starts_with("WPNCAT")).unwrap_or("WPNCAT_PISTOL").to_string(),
        muzzle_fx: r.get("Muzzle_Effect").unwrap_or("muzz_handgun_nl").to_string(),
        tracer_fx: r.get("Tracer_Effect").unwrap_or("gun_tracer").to_string(),
        tracer_freq: r.f32("Tracer_Frequency").map_or(1, |v| v.max(1.) as u32),
        release79: r.get("Audio/Fire_Release_Sound").unwrap_or("").to_string(),
        hit_wall79: r.get("Audio/Hit_Wall_Sound").unwrap_or("").to_string(),
        flesh79: r.get("Audio/ImpactFoleyFlesh").unwrap_or("").to_string(),
        brass79: r.get("Brass").unwrap_or("").to_string(),
        brass_reload103: r.child("Flags").is_some_and(|f| f.children_named("Flag").any(|e| e.text().trim().eq_ignore_ascii_case("brass during reload only"))),
        crouch103: mvm("Crouch", 0.8),
        dyn103: { let d = |k: &str| r.f32(&format!("PlayerWeaponSpread/SpreadDynamics/SpreadDynamicMultipliers/Movement_Multiplier_{k}")).unwrap_or(1.0); [d("Crouch"), d("Walk"), d("Run"), d("Sprint")] },
        rag103: r.f32("Ragdoll_Force_Shoot").unwrap_or(150.),
    })
}

/// retail anim group -> (stand ready, fire, reload, run fwd, back, left, right, stand idle)
fn clips_of(group: &str) -> [&'static str; 8] {
    if group.eq_ignore_ascii_case("pistol") {
        ["gml1_ps_rd", "gml1_ps_rd_fire", "gml1_ps_rd_rload", "gml1_ps_rd_runfr", "gml1_ps_rd_runfr_bck", "gml1_ps_rd_runfr_lft", "gml1_ps_rd_runfr_rgt", "gml1_ps_sd"]
    } else {
        ["gml1_ak_rd", "gml1_ak_rd_fire", "gml1_ak_rd_rload", "gml1_ak_rd_runfr", "gml1_ak_rd_runfr_bck", "gml1_ak_rd_runfr_lft", "gml1_ak_rd_runfr_rgt", "gml1_ak_sd"]
    }
}
/// gun75: the 8 clip names of a weapon (WEAP75: retail GML1.xtbl anim group states, else combat70 clips_of).
fn set_of(st: &Stats) -> [String; 8] {
    crate::sr2_weap75::anim_set75(&st.group).unwrap_or_else(|| clips_of(&st.group).map(|s| s.to_string()))
}
#[allow(dead_code)]
const ALL_CLIPS: &[&str] = &["gml1_ps_rd", "gml1_ps_rd_fire", "gml1_ps_rd_rload", "gml1_ps_rd_runfr", "gml1_ps_rd_runfr_bck", "gml1_ps_rd_runfr_lft", "gml1_ps_rd_runfr_rgt", "gml1_ps_sd",
    "gml1_ak_rd", "gml1_ak_rd_fire", "gml1_ak_rd_rload", "gml1_ak_rd_runfr", "gml1_ak_rd_runfr_bck", "gml1_ak_rd_runfr_lft", "gml1_ak_rd_runfr_rgt", "gml1_ak_sd"];

/// GUESSED weapon -> retail cutscene prop mesh (meshes.vpp_pc CS_* characters), muzzle offset in prop space.
fn mesh_of(s: &Stats) -> (&'static str, Vec3) {
    let n = s.name.to_ascii_lowercase();
    if n.starts_with("ar200") { ("cs_ar200", Vec3::new(0., 0.05, 0.62)) }
    else if n.contains("ak") { ("cs_ak47", Vec3::new(0., 0.05, 0.62)) }
    else if s.group.eq_ignore_ascii_case("pistol") { ("cs_pistol", Vec3::new(0., 0.077, 0.191)) }
    // gun75: classes without their own fitted cs_* mesh yet (GUESSED stand-ins): shotguns = cs_shotgun, pistols / SMGs = cs_pistol
    else if s.class == "shotgun" || s.slot == "shotgun" { ("cs_shotgun", Vec3::new(0., 0.05, 0.62)) }
    else if s.class == "pistol" || s.class == "smg" || s.slot == "pistol" || s.slot == "smg" { ("cs_pistol", Vec3::new(0., 0.077, 0.191)) }
    else if n == "m16" { ("cs_ak47", Vec3::new(0., 0.05, 0.62)) }
    else { ("cs_ar200", Vec3::new(0., 0.05, 0.62)) }
}

struct Gun {
    st: Stats,
    ammo: u32,
    reserve: Option<u32>,
    temp: bool,
}

struct Fx { a: Vec3, b: Vec3, age: f32, flash: bool }

#[derive(Default)]
struct World {
    gun: Option<Gun>,
    want: Option<(String, bool)>,
    rx: Option<std::sync::mpsc::Receiver<(Stats, bool)>>,
    clips_rx: Option<std::sync::mpsc::Receiver<HashMap<String, Sr2Clip>>>,
    clips: HashMap<String, Sr2Clip>,
    clips_tried: std::collections::HashSet<String>, // gun75
    lmb: bool,
    rmb: bool,
    press: bool,
    rdown: bool,
    refire: f32,
    reload: f32,
    heat: f32,
    ready: f32,
    fire_t: f32,
    anim_t: f32,
    aim: Vec3,
    cam: Vec3,
    feet: Vec3,
    last_feet: Option<Vec3>,
    vel: Vec3,
    muzzle: Option<Vec3>,
    fx: Vec<Fx>,
    veh_hp: HashMap<String, f32>,
    destroyed: Vec<String>,
    rng: u64,
    shots: u32,
    hits: u32,
    qa_done: bool,
    grip76: Option<Vec3>,           // gun76: item grip (weapon_handle) world position, for the muzzle log
    tex76: Option<(String, Option<String>, Option<String>)>, // gun76: (weapon, flash texture key, tracer texture key)
    aimed81: bool,                  // aim81: this frame's render posed the aim (ready) clip -> w.muzzle = the raised gun's muzzle
    aim_pt81: Option<Vec3>,         // aim81: crosshair point (camera ray -> world / sea / far point), last frame70
    barrel81: Vec3,                 // aim81: drawn barrel direction (item +Z, world), for the log
    wait81: u8,                     // aim81: frames a shot waited for the raised pose (safety: fire anyway after 3)
    pend83: Option<(Vec3, Vec3, u32)>, // aim83: last shot (fire origin, end, shot #) -> logged against the muzzle drawn in the next render
    gate83: f32,                    // aim83: time a shot waited for the drawn barrel to come onto the shot line
}

thread_local! { static W: RefCell<World> = RefCell::new(World { rng: 0x9e3779b97f4a7c15, ..Default::default() }); }
fn with<R>(f: impl FnOnce(&mut World) -> R) -> R { W.with(|w| f(&mut w.borrow_mut())) }

impl World {
    fn rand(&mut self) -> f32 {
        self.rng ^= self.rng << 13; self.rng ^= self.rng >> 7; self.rng ^= self.rng << 17;
        (self.rng >> 11) as f32 / (1u64 << 53) as f32
    }
}

/// give the player a weapon (retail weapons.xtbl name, e.g. "AR200_ss03", "glock"); temporary = retail inv_weapon_add_temporary
/// (unlimited reserve ammo GUESSED). Stats load off the main thread; the gun is in hand a frame later.
pub(crate) fn give(name: &str, temporary: bool) -> bool {
    if !on() { return false; }
    let name = name.trim().to_string();
    if name.is_empty() || name.eq_ignore_ascii_case("unarmed") { remove(); return true; }
    log::info!("combat70: give player gun {name} (temporary {temporary})");
    with(|w| {
        w.want = Some((name.clone(), temporary));
        let (tx, rx) = std::sync::mpsc::channel();
        w.rx = Some(rx);
        let _ = std::thread::Builder::new().name("gun70".into()).spawn(move || {
            let st = sr_formats::sr2_tables::Sr2Install::find_default().and_then(|i| from_xtbl(&i, &name)).map(|s| { log::info!("combat70: weapons.xtbl {} {s:?}", s.name); s })
                .or_else(|| { log::warn!("combat70: {name} not in weapons.xtbl - fallback"); fallback(&name) })
                .unwrap_or_else(|| { let mut s = fallback("glock").unwrap(); s.name = name.clone(); s });
            let _ = tx.send((st, temporary));
        });
    });
    true
}
pub(crate) fn remove() { with(|w| { if w.gun.take().is_some() { log::info!("combat70: player gun removed"); } w.want = None; w.rx = None; }); }
pub(crate) fn current() -> Option<String> { with(|w| w.gun.as_ref().map(|g| g.st.name.clone())) }
/// story70: vehicles destroyed by player gunfire since the last call (mission names) -> io.vehicles destroyed + on_vehicle_destroyed.
pub(crate) fn take_destroyed70() -> Vec<String> { with(|w| std::mem::take(&mut w.destroyed)) }
pub(crate) fn veh_hp80(n: &str) -> Option<f32> { with(|w| w.veh_hp.get(n).copied()) } // smoke80: read-only vehicle hit points
pub(crate) fn armed() -> bool { on() && with(|w| w.gun.is_some()) }
/// gun75 (WEAP75 inventory): the held gun (stats, rounds in the magazine, reserve None = unlimited) - taken out of the hand.
pub(crate) fn holster75() -> Option<(Stats, u32, Option<u32>)> {
    with(|w| { w.want = None; w.rx = None; w.reload = 0.; w.gun.take().map(|g| (g.st, g.ammo, g.reserve)) })
}
/// gun75: the held gun's (name, ammo, reserve, ammo type) without taking it.
pub(crate) fn peek75() -> Option<(String, u32, Option<u32>, String)> {
    with(|w| w.gun.as_ref().map(|g| (g.st.name.clone(), g.ammo, g.reserve, g.st.ammo_type.clone())))
}
/// trainer184: infinite ammo = the gun in the hand stays full, a running reload ends.
pub(crate) fn refill184() {
    with(|w| if let Some(g) = w.gun.as_mut() {
        if g.ammo < g.st.mag { g.ammo = g.st.mag; w.reload = 0.0; }
        if let Some(r) = g.reserve.as_mut() { *r = (*r).max(g.st.max_reserve); }
    });
}
/// gun77: QA flash hold seconds (0 = retail-ish 0.05 s flash).
fn qa_hold77() -> f32 { static H: std::sync::OnceLock<f32> = std::sync::OnceLock::new(); *H.get_or_init(|| std::env::var("STILWATER_MUZZ77_HOLD").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0.0)) }
/// gun77 HUD77: held gun for the retail HUD weapon item (name, category, ammo, reserve None = unlimited, reloading, spread heat 0..1, slot).
pub(crate) fn hud77_state() -> Option<(String, String, u32, Option<u32>, bool, f32, String)> {
    with(|w| w.gun.as_ref().map(|g| (g.st.name.clone(), g.st.category.clone(), g.ammo, g.reserve, w.reload > 0., w.heat.clamp(0., 1.), g.st.slot.clone())))
}
pub(crate) fn shots75() -> u32 { with(|w| w.shots) } // story75: player firearm shots so far (retail on_weapon_fired)
/// gun75: put an already-loaded weapon in the hand (no table load, no frame delay).
pub(crate) fn draw75(st: Stats, ammo: u32, reserve: Option<u32>) {
    if !on() { return; }
    log::info!("gun75: draw {} (mag {}/{}, reserve {:?}, slot {}, group {}, pellets {})", st.name, ammo, st.mag, reserve, st.slot, st.group, st.pellets);
    with(|w| { w.want = None; w.rx = None; w.reload = 0.; w.refire = w.refire.max(0.25); w.gun = Some(Gun { ammo: ammo.min(st.mag), st, reserve, temp: false }); });
}
/// gun75: add picked-up rounds to the held gun's reserve when it uses that ammo type (capped). True = added.
pub(crate) fn add_reserve75(ammo_type: &str, n: u32, cap: u32) -> bool {
    with(|w| match w.gun.as_mut() {
        Some(g) if g.st.ammo_type.eq_ignore_ascii_case(ammo_type) => { if let Some(r) = g.reserve.as_mut() { *r = (*r + n).min(cap); } true }
        _ => false,
    })
}
/// gun75: landed dropped props (holder, item mesh, world position) for weapon pickups.
pub(crate) fn drops75() -> Vec<(String, String, Vec3)> {
    DROPS71.with(|d| d.borrow().iter().filter(|(_, x)| x.landed).map(|(k, x)| (k.clone(), x.item.clone(), x.m.w_axis.truncate())).collect())
}
/// gun75: a picked-up drop disappears (the holder keeps no weapon).
pub(crate) fn take_drop75(who: &str) { DROPS71.with(|d| { d.borrow_mut().remove(who); }); TAKEN75.with(|t| { t.borrow_mut().insert(who.to_string()); }); }
thread_local! { static TAKEN75: RefCell<std::collections::HashSet<String>> = RefCell::new(std::collections::HashSet::new()); }

/// app.rs / QA mouse (via sr2_combat::mouse57): true = consumed by the gun (LMB fire, RMB fine aim).
pub(crate) fn mouse70(button: winit::event::MouseButton, pressed: bool) -> bool {
    if !armed() { return false; }
    with(|w| match button {
        winit::event::MouseButton::Left => { if pressed && !w.lmb { w.press = true; } w.lmb = pressed; true }
        // melee110: retail PC binds Attack Primary / Attack Secondary / Fine Aim separately (platform_PC_US strings);
        // with a firearm out SECONDARY (RMB) = melee (pistol whip / rifle butt) -> sr2_combat; fine aim moves to the
        // middle button (GUESSED default bind). STILWATER_MELEE110=0 = old (RMB fine aim, no armed melee).
        winit::event::MouseButton::Right if melee110_on() => false,
        winit::event::MouseButton::Middle if melee110_on() => { w.rmb = pressed; true }
        winit::event::MouseButton::Right => { w.rmb = pressed; true }
        _ => false,
    })
}

/// melee110 (user s110: no melee with a gun in SR2, courthouse mission very hard): armed melee on RMB.
pub(crate) fn melee110_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MELEE110").as_deref() != Ok("0"))
}

/// melee110: the held gun uses the pistol animation group (pistol whip) rather than the rifle butt.
pub(crate) fn pistol110() -> Option<bool> {
    if !on() { return None; }
    with(|w| w.gun.as_ref().map(|g| g.st.group.eq_ignore_ascii_case("pistol")))
}

/// ray (o, d unit) vs vertical capsule-ish cylinder (feet p, radius r, height h): entry distance
fn ray_cyl(o: Vec3, d: Vec3, p: Vec3, r: f32, h: f32) -> Option<f32> {
    let (ox, oz, dx, dz) = (o.x - p.x, o.z - p.z, d.x, d.z);
    let a = dx * dx + dz * dz;
    if a < 1e-8 { return None; }
    let b = ox * dx + oz * dz;
    let c = ox * ox + oz * oz - r * r;
    let disc = b * b - a * c;
    if disc < 0. { return None; }
    let sq = disc.sqrt();
    for t in [(-b - sq) / a, (-b + sq) / a] {
        if t <= 0. { continue; }
        let y = o.y + d.y * t - p.y;
        if (0. ..=h).contains(&y) { return Some(t); }
    }
    None
}
fn ray_sphere(o: Vec3, d: Vec3, c: Vec3, r: f32) -> Option<f32> {
    let oc = o - c;
    let b = oc.dot(d);
    let cc = oc.length_squared() - r * r;
    let disc = b * b - cc;
    if disc < 0. { return None; }
    let t = -b - disc.sqrt();
    (t > 0.).then_some(t)
}
fn g(e: Vec3) -> Vec3 { Vec3::new(-e.x, e.y, e.z) }

/// sr2_map (SR2 walk mode, every frame incl. riding a mission vehicle): aim, fire, hit, reload.
#[allow(clippy::too_many_arguments)]
pub(crate) fn frame70(cam_pos: Vec3, cam_fwd: Vec3, feet: Vec3, keys: &std::collections::HashSet<KeyCode>, io: Option<&Rc<RefCell<crate::sr2_mission::Io>>>, phys: Option<&sr_physics::PhysicsWorld>, dt: f32) {
    if !on() { return; }
    let (cam_pos, cam_fwd) = crate::sr2_gun102::qa_aim102(feet).unwrap_or((cam_pos, cam_fwd)); // gun102 QA only (STILWATER_GUN102_QA_AIM unset = nothing)
    let riding81 = io.is_some_and(|i| i.borrow().player_veh.is_some()); // aim81
    let qa = with(|w| { let d = w.qa_done; w.qa_done = true; d });
    if !qa && let Ok(q) = std::env::var("STILWATER_GUN70_QA") && !q.trim().is_empty() { give(q.trim(), true); }
    crate::sr2_weap75::frame75(keys, feet, dt); // gun75: weapon inventory (switch keys, wheel, pickups)
    with(|w| {
        let got = w.rx.as_ref().and_then(|rx| rx.try_recv().ok());
        if let Some((st, temp)) = got {
            let mag = st.mag;
            log::info!("combat70: player gun {} in hand (mag {mag}, dmg {}, refire {:.2} s, auto {}, spread {:?}, group {})", st.name, st.dmg, st.refire, st.auto, st.spread, st.group);
            w.gun = Some(Gun { st, ammo: mag, reserve: if temp { None } else { Some(mag * 4) }, temp });
            w.rx = None;
            w.ready = 0.;
        }
        let gotc = w.clips_rx.as_ref().and_then(|rx| rx.try_recv().ok());
        if let Some(c) = gotc { log::info!("combat70: {} gun clips loaded", c.len()); w.clips.extend(c); w.clips_rx = None; } // gun75: extend (clip sets load per weapon group)
        for f in w.fx.iter_mut() { f.age += dt; }
        let hold77 = qa_hold77(); // gun77: QA-only STILWATER_MUZZ77_HOLD=<s> keeps flash/tracer cards up for screenshots
        w.fx.retain(|f| f.age < if f.flash { 0.05f32.max(hold77) } else { 0.08f32.max(hold77) });
        w.cam = cam_pos;
        w.aim = cam_fwd.normalize_or_zero();
        let moved80 = w.last_feet.map_or(Vec3::ZERO, |l| feet - l); // muzzle80: player motion since the last render (muzzle lag)
        if let Some(l) = w.last_feet { let v = (feet - l) / dt.max(1e-3); if v.length() < 30. { w.vel = w.vel.lerp(Vec3::new(v.x, 0., v.z), (dt * 10.).min(1.)); } }
        w.last_feet = Some(feet);
        w.feet = feet;
        crate::sr2_gun103::frame103(dt, w.muzzle, w.grip76, w.aim, feet.y + 0.02); // gun103: casings on the retail clip 'eject brass' trigger
        if aim81_on() && riding81 { crate::sr2_gun79::carry81(moved80); } // aim81: tracers in flight ride with the boat (drawn from the gun to the crosshair the rider sees)
        w.anim_t += dt;
        w.fire_t += dt;
        w.refire -= dt;
        w.ready = (w.ready - dt).max(0.);
        let Some(gn) = w.gun.as_ref() else { w.press = false; return };
        let st = gn.st.clone();
        if aim81_on() { // aim81: crosshair point for the upper-body aim (sr2_player -> aim81)
            let t0 = (feet + Vec3::Y * 1.4 - cam_pos).dot(w.aim).max(0.);
            let far = st.range.clamp(20., 150.);
            let wt = phys.and_then(|ph| ph.raycast_static(cam_pos + w.aim * t0, w.aim, far)).map(|h| h.distance + t0).unwrap_or(far);
            let t = crate::sr2_gun79::water_t79(cam_pos, w.aim, wt).unwrap_or(wt);
            w.aim_pt81 = Some(cam_pos + w.aim * t.max(4.));
        }
        if w.rmb { w.ready = w.ready.max(0.3); }
        // spread recovery (Player_To_Spread_Min read as ms from max back to min, GUESSED)
        // gun103: retail SpreadDynamicMultipliers (crouch 1.2, walk / run / sprint 0.75: > 1 = faster recovery) scale the recovery rate
        let crouch103 = crate::sr2_gun103::on() && crate::sr2_move82::crouched103();
        let dyn103 = if !crate::sr2_gun103::on() { 1.0 } else { let sp = w.vel.length(); if sp > 5.5 { st.dyn103[3] } else if sp > 2.5 { st.dyn103[2] } else if sp > 0.4 { st.dyn103[1] } else if crouch103 { st.dyn103[0] } else { 1.0 } };
        w.heat = (w.heat - dt * dyn103 / st.to_min.max(0.05)).max(0.);
        // reload: R (retail PC Reload), or automatic on an empty magazine (GUESSED)
        let r = keys.contains(&KeyCode::KeyR);
        let r_edge = r && !w.rdown;
        w.rdown = r;
        if w.reload > 0. {
            w.reload -= dt;
            if w.reload <= 0. && let Some(gn) = w.gun.as_mut() {
                let need = gn.st.mag - gn.ammo;
                let got = match gn.reserve.as_mut() { Some(res) => { let k = need.min(*res); *res -= k; k } None => need };
                gn.ammo += got;
                log::info!("combat70: reloaded {} -> {} (reserve {:?})", gn.st.name, gn.ammo, gn.reserve);
            }
            w.press = false;
            return;
        }
        let (ammo, reserve_left) = { let gn = w.gun.as_ref().unwrap(); (gn.ammo, gn.reserve.is_none_or(|r| r > 0)) };
        let reload_t = w.clips.get(&set_of(&st)[2]).map_or(1.6, |c| c.duration()).max(0.5); // GUESSED: reload = retail reload clip length
        if r_edge && ammo < st.mag && reserve_left {
            w.reload = reload_t; w.ready = w.ready.max(reload_t);
            crate::sr2_gun103::reload103(&st.name, &st.brass79, &set_of(&st)[2], st.brass_reload103); // gun103
            crate::sr2_sfx61::cue61(&st.reload, Some(g(feet + Vec3::Y)));
            return;
        }
        let want_fire = if st.auto { w.lmb || w.press } else { w.press };
        // gun102: a click in the last BUFFER102 s of a single-shot weapon's refire is kept and fires when the refire ends (GUESSED;
        // old: dropped -> pump shotgun (Refire_Delay 1000 ms) ignored clicks that came a little early)
        w.press = crate::sr2_gun102::on() && !st.auto && w.press && w.refire > 0. && w.refire <= crate::sr2_gun102::BUFFER102;
        if !want_fire || w.refire > 0. { return; }
        w.press = false;
        if crate::sr2_hud59::modal67() { return; }
        // aim81: the shot leaves the RAISED gun - the first press of a burst raises the gun (aim clip, drawn next frame) and fires one frame later
        // (s80: the first bullet came from the lowered gun's muzzle, 0.55 m off / 14 cm under the drawn raised gun, log 10025)
        if aim81_on() && !w.aimed81 && w.wait81 < 3 { w.wait81 += 1; w.ready = w.ready.max(0.3); if !st.auto { w.press = true; } return; }
        w.wait81 = 0;
        // aim83: hold the shot while the DRAWN barrel is > GATE83 deg off the muzzle -> crosshair line (barrel still swinging after a
        // fast camera turn), max GATE83_T s, so no tracer leaves a gun that visibly points elsewhere
        if aim83_on() && ammo > 0 && w.gate83 < GATE83_T && let (Some(mz), Some(pt)) = (w.muzzle, w.aim_pt81) {
            let off = w.barrel81.dot((pt - mz).normalize_or_zero()).clamp(-1., 1.).acos().to_degrees();
            if off > GATE83 { w.gate83 += dt; if !st.auto { w.press = true; } if log83() { log::info!("aim83: gate barrel {off:.1} deg off the shot line, waited {:.3} s", w.gate83); } return; }
        }
        if log83() && w.gate83 > 0. { log::info!("aim83: gate released after {:.3} s", w.gate83); }
        w.gate83 = 0.;
        if ammo == 0 {
            crate::sr2_sfx61::cue61(&st.dry, Some(g(feet + Vec3::Y)));
            w.refire = 0.3;
            if reserve_left { w.reload = reload_t; w.ready = w.ready.max(reload_t); crate::sr2_sfx61::cue61(&st.reload, Some(g(feet + Vec3::Y))); crate::sr2_gun103::reload103(&st.name, &st.brass79, &set_of(&st)[2], st.brass_reload103); } // gun103
            return;
        }
        // ---- fire one shot
        w.gun.as_mut().unwrap().ammo -= 1;
        // gun103: held automatic fire keeps the retail Refire_Delay cadence (the frame overshoot is carried; old: reset every shot ->
        // tec9 75 ms fired every 83 ms at 60 fps / 100 ms at 30 fps, ak47 125 ms -> 133 ms)
        w.refire = if crate::sr2_gun103::on() && st.auto && w.refire > -dt.max(1e-3) * 1.5 { w.refire + st.refire } else { st.refire };
        w.ready = st.ready;
        w.fire_t = 0.;
        w.shots += 1;
        let sp = w.vel.length();
        let mvk = if sp > 5.5 { st.mv[2] } else if sp > 2.5 { st.mv[1] } else if sp > 0.4 { st.mv[0] } else { 1.0 } * if w.rmb { st.mv[3] } else { 1.0 }
            * if crouch103 && sp <= 2.5 { st.crouch103 } else { 1.0 }; // gun103: retail Movement_Multiplier_Crouch (0.8)
        let spread = (st.spread.0 + (st.spread.1 - st.spread.0) * w.heat.min(1.)) * mvk * tw("gun_spread_mult", 1.0);
        w.heat = (w.heat + 1. / st.to_max.max(1.)).min(1.);
        let mut dir = w.aim;
        // aim assist (GUESSED cone, tweak 'aim_assist'): bend the shot toward the enemy chest nearest the reticle
        let assist = tw("aim_assist", 1.0) * 3.0_f32.to_radians();
        let tgts = crate::sr2_combat::targets70();
        if assist > 0. {
            let mut best: Option<(f32, Vec3)> = None;
            for (_, p, friend) in &tgts {
                if *friend { continue; }
                let c = *p + Vec3::Y * 1.2;
                let v = c - cam_pos;
                let dd = v.length();
                if dd > st.range || dd < 1.0 { continue; }
                let ang = (v / dd).dot(dir).clamp(-1., 1.).acos();
                if ang < assist && best.is_none_or(|b| ang < b.0) { best = Some((ang, v / dd)); }
            }
            if let Some((_, v)) = best { dir = v; }
        }
        // gun75: retail Shots_Per_Round pellets (shotguns 4) inside Fire_Cone_Angle; 1 pellet = combat70 single ray
        let aim_dir = dir;
        let side = aim_dir.cross(Vec3::Y).normalize_or_zero();
        let up = side.cross(aim_dir).normalize_or_zero();
        let chest = feet + Vec3::Y * 1.4;
        let pellets = if crate::sr2_weap75::on() { st.pellets.clamp(1, 16) } else { 1 };
        let m = w.muzzle.unwrap_or(chest + Vec3::new(aim_dir.x, 0., aim_dir.z).normalize_or_zero() * 0.5);
        // muzzle80: QA-only STILWATER_MUZZLE80_LAG=1 carries w.muzzle by the player motion (10022 log: the render transform = the next frame70 feet, so w.muzzle is already current -> OFF)
        let m = if crate::sr2_gun79::muzzle80_on() && w.muzzle.is_some() && moved80.length() < 3.0 && std::env::var("STILWATER_MUZZLE80_LAG").is_ok_and(|v| v.trim() == "1") { m + moved80 } else { m };
        let mut first: Option<(Option<(f32, String, bool)>, f32, Vec3)> = None;
        let mut flesh = false;
        let mut ph102: Vec<String> = Vec::new(); // gun102: pellet hits of this shot
        for k in 0..pellets {
            // spread cone (uniform disk, degrees) + pellet cone
            let (r1, r2) = (w.rand(), w.rand());
            let rad = spread.to_radians().tan() * r1.sqrt();
            let th = r2 * std::f32::consts::TAU;
            let mut dir = (aim_dir + side * rad * th.cos() + up * rad * th.sin()).normalize_or_zero();
            if pellets > 1 && st.cone > 0. {
                let (r1, r2) = (w.rand(), w.rand());
                let rad = crate::sr2_gun102::cone_half102(st.cone).to_radians().tan() * r1.sqrt(); // gun102: Fire_Cone_Angle = full cone (GUESSED)
                let th = r2 * std::f32::consts::TAU;
                let s2 = dir.cross(Vec3::Y).normalize_or_zero();
                let u2 = s2.cross(dir).normalize_or_zero();
                dir = (dir + s2 * rad * th.cos() + u2 * rad * th.sin()).normalize_or_zero();
            }
            // hits beyond the player (camera ray starts behind the body)
            let t0 = (chest - cam_pos).dot(dir).max(0.);
            let wall = phys.and_then(|ph| ph.raycast_static(cam_pos + dir * t0, dir, st.range)).map(|h| h.distance + t0);
            let mut hit: Option<(f32, String, bool)> = None; // (t, name, vehicle)
            for (n, p, friend) in &tgts {
                if *friend { continue; }
                if let Some(t) = ray_cyl(cam_pos, dir, *p, 0.35, 1.85) && t > t0 && t < st.range && hit.as_ref().is_none_or(|h| t < h.0) { hit = Some((t, n.clone(), false)); }
            }
            if let Some(io) = io {
                let io = io.borrow();
                for (n, v) in io.vehicles.iter() {
                    if !v.shown || v.destroyed { continue; }
                    if crate::sr2_gun79::skip_vehicle79(v) { continue; } // gun79: never the player's own ridden vehicle (9840: every shot hit the own yacht)
                    let kd = v.kind.to_ascii_lowercase();
                    let r = if kd.contains("heli") || kd.contains("boat") || kd.contains("yacht") { 3.0 } else { 2.2 }; // GUESSED
                    if let Some(t) = ray_sphere(cam_pos, dir, g(v.pos) + Vec3::Y * 1.0, r) && t > t0 && t < st.range && hit.as_ref().is_none_or(|h| t < h.0) { hit = Some((t, n.clone(), true)); }
                }
            }
            if let (Some(h), Some(wd)) = (hit.as_ref(), wall) && wd < h.0 { hit = None; }
            let end_t = hit.as_ref().map(|h| h.0).or(wall).unwrap_or(st.range.min(150.));
            let end = cam_pos + dir * end_t;
            // muzzle80: retail fire = camera ray -> aim point, bullet muzzle -> aim point; a wall between the muzzle and the aim point takes the bullet
            let blocked80 = if crate::sr2_gun79::muzzle80_on() && let Some(ph) = phys { let v = end - m; let l = v.length(); if l > 0.6 { ph.raycast_static(m, v / l, l - 0.3).filter(|h| h.distance < l - 0.35).map(|h| m + v / l * h.distance) } else { None } } else { None };
            if blocked80.is_some() { hit = None; }
            // gun75: Damage_Max at the muzzle -> Damage_Min at Range_Max (linear, GUESSED) when the table has a Damage_Min
            let fall_d = if crate::sr2_gun102::on() { (end - m).length() } else { end_t }; // gun102: falloff by muzzle distance (was camera ray length, ~3 m more)
            let base_dmg = if crate::sr2_weap75::on() && st.dmg_min > 0. { st.dmg + (st.dmg_min - st.dmg) * (fall_d / st.range.max(1.)).clamp(0., 1.) } else { st.dmg };
            let dealt = base_dmg * tw("dmg_dealt_mult", 1.0);
            if let Some((_, n, veh)) = hit.as_ref() {
                w.hits += 1;
                if *veh {
                    let hp79 = io.and_then(|io| io.borrow().vehicles.get(n).and_then(|v| crate::sr2_gun79::hp79(&v.kind))); // gun79: retail Max_Hitpoints, full damage
                    let hp = w.veh_hp.entry(n.clone()).or_insert(hp79.unwrap_or(1500.)); // GUESSED vehicle hit points (retail vehicles.xtbl not decoded)
                    *hp -= dealt * if hp79.is_some() { 1.0 } else { 0.25 }; // GUESSED: bullets do a quarter to vehicles
                    if *hp <= 0. && !w.destroyed.contains(n) { log::info!("combat70: player gunfire DESTROYED vehicle {n}"); w.destroyed.push(n.clone()); }
                } else {
                    flesh = true;
                    ph102.push(format!("{n} {dealt:.0} @{fall_d:.1}m")); // gun102
                    crate::sr2_rag91::shot91(n, &st.name, aim_dir); // rag91: retail Ragdoll_Force_Shoot push if this shot kills
                    crate::sr2_combat::damage66(n, dealt, crate::sr2_combat::PLAYER);
                }
            }
            let to = (end - m).normalize_or_zero();
            if k == 0 { w.fx.push(Fx { a: m, b: m + to * 0.35, age: 0., flash: true }); }
            let len = (end - m).length();
            let r3 = w.rand();
            let s0 = 0.6 + r3 * (len - 3.2).max(0.);
            let tracer = !crate::sr2_weap75::muzz76_on() || pellets > 1 || w.shots % st.tracer_freq.max(1) == 0; // gun76: retail Tracer_Frequency (GUESSED: every Nth shot)
            let end_t = if crate::sr2_gun79::on() { let h = match hit.as_ref() { Some((_, _, true)) => crate::sr2_gun79::Hit79::Vehicle, Some(_) => crate::sr2_gun79::Hit79::Flesh, None if wall.is_some() => crate::sr2_gun79::Hit79::World, None => crate::sr2_gun79::Hit79::Miss }; crate::sr2_gun79::bullet79(m, cam_pos, dir, end_t, h, tracer, &st.hit_wall79, &st.flesh79, blocked80) } else { end_t }; // gun79: tracer streak + impact / splash
            let end = blocked80.unwrap_or(cam_pos + dir * end_t); // muzzle80
            if len > 1.0 && tracer && !crate::sr2_gun79::on() { w.fx.push(Fx { a: m + to * s0.min(len), b: m + to * (s0 + 2.5).min(len), age: 0., flash: false }); }
            if first.is_none() { first = Some((hit, end_t, end)); }
        }
        let (hit, end_t, end) = first.unwrap_or((None, 0., m));
        if pellets > 1 && crate::sr2_gun102::on() { log::info!("gun102: {} shot {} pellets {pellets} cone {:.1} (half {:.1}) flesh hits {} {:?}", st.name, w.shots, st.cone, crate::sr2_gun102::cone_half102(st.cone), ph102.len(), ph102); }
        if log83() { w.pend83 = Some((m, end, w.shots)); } // aim83
        if crate::sr2_gun103::on() { crate::sr2_gun79::set_kick103(crate::sr2_gun103::kick103(st.rag103)); } // gun103: per-weapon camera kick (GUESSED scale)
        if !crate::sr2_gun79::fire_sound79(&st.fire, &st.release79, m, st.refire) { crate::sr2_sfx61::cue61(&st.fire, Some(g(m))); } // gun79: fire loop held while shooting + release tail
        // gun103: retail 'eject brass' clip trigger (pump: frame 22 of gml1_sg_rd_fire = the rack) / 'brass during reload only'
        let fclip103 = crate::sr2_move82::crouch_fire103(&st.group).unwrap_or_else(|| set_of(&st)[1].clone());
        let rate103 = if st.auto { w.clips.get(&set_of(&st)[1]).map_or(1.0, |c| (c.duration() / st.refire.max(0.05)).max(1.0)) } else { 1.0 };
        if !crate::sr2_gun103::shot103(&st.name, &st.brass79, &fclip103, rate103, st.brass_reload103) {
            crate::sr2_gun79::brass79(m, w.aim, &st.brass79, feet.y + 0.02); // gun79: shell casing
        }
        crate::sr2_audio67::shot69(st.group.eq_ignore_ascii_case("shotgun") || pellets > 1, m, end, end, flesh);
        crate::sr2_civ67::gunshot67(m);
        let ammo = w.gun.as_ref().map_or(0, |g| g.ammo);
        log::info!("combat70: player fires {} spread {spread:.2} pellets {pellets} -> {} at {end_t:.1} m (ammo {ammo}, shots {} hits {})", st.name, hit.as_ref().map_or("miss".to_string(), |h| format!("HIT {}{}", h.1, if h.2 { " (vehicle)" } else { "" })), w.shots, w.hits);
        if crate::sr2_gun79::log80() && let Some(gp) = w.grip76 { let bar = (m - gp).normalize_or_zero(); let sh = (end - m).normalize_or_zero(); log::info!("muzzle80: barrel-vs-shot angle {:.1} deg (barrel {bar:.2} shot {sh:.2})", bar.dot(sh).clamp(-1., 1.).acos().to_degrees()); }
        if crate::sr2_gun79::log80() { log::info!("muzzle80: fire m {m:.2} raw {:?} moved {moved80:.2} m-feet {:.2} cam {cam_pos:.2} m-cam {:.2} aim {:.2} end {end:.2}", w.muzzle, m - feet, (m - cam_pos).length(), w.aim); }
        log::info!("gun76: muzzle {:?} grip dist {:.2} m, muzzle-feet {:.2?} (from hand {})", m, w.grip76.map_or(-1., |g| g.distance(m)), m - feet, w.muzzle.is_some());
        if log81() { let sh = (end - m).normalize_or_zero(); let cr = w.aim_pt81.map_or(-1., |p| { let v = p - cam_pos; let k = v.dot(w.aim); (v - w.aim * k).length() }); log::info!("aim81: fire aimed {} barrel-vs-shot {:.1} deg m-feet {:.2} end-crosshair-ray {:.2} m end_t {end_t:.1} riding {riding81}", w.aimed81, w.barrel81.dot(sh).clamp(-1., 1.).acos().to_degrees(), m - feet, { let v = end - cam_pos; let k = v.dot(w.aim); (v - w.aim * k).length() }); let _ = cr; }
    });
}

/// sr2_combat::player_frame57: aim / fire / reload pose and facing = aim while combat ready. True = facing changed.
pub(crate) fn pose70(rig: &sr_anim::Rig, facing: &mut f32, local: &mut Vec<(Quat, Vec3)>, speed: f32) -> bool {
    if !on() { return false; }
    with(|w| {
        let Some(gn) = w.gun.as_ref() else { return false };
        // gun75: load the clips of the held weapon's anim group on demand (WEAP75 = retail GML1.xtbl group states)
        let cs = set_of(&gn.st);
        let refire82 = gn.st.refire; // move82
        let group83 = gn.st.group.clone(); // move83
        let auto102 = gn.st.auto; // gun102
        if w.clips_rx.is_none() {
            let miss: Vec<String> = cs.iter().filter(|n| !w.clips.contains_key(*n) && !w.clips_tried.contains(*n)).cloned().collect();
            if !miss.is_empty() {
                for n in &miss { w.clips_tried.insert(n.clone()); }
                let (tx, rx) = std::sync::mpsc::channel();
                w.clips_rx = Some(rx);
                let rig = rig.clone();
                let _ = std::thread::Builder::new().name("gun70clips".into()).spawn(move || {
                    let mut m = HashMap::new();
                    if let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() && let Ok(v) = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")) {
                        for n in &miss { if let Some(e) = v.find(&format!("{n}.anim_pc")) && let Ok(d) = v.read(e) && let Ok(c) = Sr2Clip::parse(n, &d, &rig) { m.insert(n.clone(), c); } else { log::warn!("combat70: clip {n} MISSING"); } }
                    }
                    let _ = tx.send(m);
                });
            }
        }
        let ready = w.ready > 0. || w.reload > 0. || w.rmb;
        w.aimed81 = ready; // aim81
        let mut turned = false;
        let base = std::mem::take(local);
        if crate::sr2_move82::on() { // move82: layered ready / fire / ready-locomotion pose (was one full-body clip per frame, fire clip restarted every shot)
            if ready { let want = (-w.aim.x).atan2(-w.aim.z); if w.aim.length_squared() > 0.5 && (want - *facing).abs() > 1e-3 { *facing = want; turned = true; } }
            *local = crate::sr2_move82::pose82(rig, &crate::sr2_move82::G82 { ready, reload: w.reload, fire_t: w.fire_t, refire: refire82, anim_t: w.anim_t, vel: w.vel, cs: &cs, group: &group83, gun_clips: &w.clips, semi102: !auto102 }, *facing, base, speed, crate::sr2_peds::mirror51());
            return turned;
        }
        let mut pose = base.clone();
        if ready {
            let want = (-w.aim.x).atan2(-w.aim.z);
            if w.aim.length_squared() > 0.5 && (want - *facing).abs() > 1e-3 { *facing = want; turned = true; }
            let moving = speed > 0.4;
            let ci = if w.reload > 0. { 2 } else if moving {
                // run-and-gun clip by the move direction relative to the aim (engine: +rel = left, GUESSED as police67)
                let face = std::f32::consts::PI + *facing; // body forward yaw (engine)
                let rel = { let a = w.vel.x.atan2(w.vel.z) - face; (a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI };
                let a = rel.abs();
                if a < std::f32::consts::FRAC_PI_4 { 3 } else if a > 3. * std::f32::consts::FRAC_PI_4 { 4 } else if rel > 0. { 5 } else { 6 }
            } else if w.clips.get(&cs[1]).is_some_and(|c| w.fire_t < c.duration()) { 1 } else { 0 };
            let (ci, c) = match w.clips.get(&cs[ci]) { Some(c) => (ci, Some(c)), None => (0, w.clips.get(&cs[0])) };
            if let Some(c) = c {
                let dur = c.duration().max(1e-3);
                let t = if ci == 1 { w.fire_t.min(dur * 0.999) } else if ci == 2 { (dur - w.reload.min(dur)).clamp(0., dur * 0.999) } else { w.anim_t % dur };
                pose = c.sample_local_trs(rig, t);
            }
        } else if speed < 0.3 && let Some(c) = w.clips.get(&cs[7]) {
            let p = c.sample_local_trs(rig, w.anim_t % c.duration().max(1e-3));
            pose = sr_anim::sr2_pose::blend_local(&base, &p, 1.0);
        }
        *local = pose;
        turned
    })
}

/// yacht86f: retail character_set_combat_ready(player, true, secs): held gun stays in the ready stance for `secs` (0 = drop).
pub(crate) fn combat_ready86(secs: f32) { if !on() { return; } with(|w| { if w.gun.is_some() { w.ready = if secs <= 0. { 0. } else { w.ready.max(secs) }; } }); }
/// yacht86f: right mouse (fine aim) held.
pub(crate) fn rmb86() -> bool { on() && with(|w| w.rmb) }
/// move84 QA: smoothed walker velocity (frame70).
pub(crate) fn vel84() -> Vec3 { with(|w| w.vel) }
/// move82: aim yaw (body facing, 0 = -Z) while the held gun is ready (LMB / RMB held, shot recently, reloading) -> loco67 strafes.
pub(crate) fn aim_yaw82() -> Option<f32> {
    if !on() { return None; }
    with(|w| { w.gun.as_ref()?; let r = w.ready > 0. || w.reload > 0. || w.rmb || w.lmb; (r && w.aim.length_squared() > 0.5).then(|| (-w.aim.x).atan2(-w.aim.z)) })
}

/// sr2_marker66 particle pass: muzzle flash + tracer cards (GUESSED look, as npc67).
pub(crate) fn cards70() -> Vec<sr_render::ParticleCard> {
    if !on() { return Vec::new(); }
    with(|w| {
        // gun76: retail Muzzle_Effect / Tracer_Effect bitmaps when loaded (look numbers GUESSED: the effect_pc particle params are not decoded)
        let (ft, tt) = w.tex76.as_ref().map_or((None, None), |t| (t.1.clone(), t.2.clone()));
        let seed = w.shots;
        let t83 = tint83(); // aim83 QA: colour by source
        let fs103 = w.gun.as_ref().map_or(1.0, |g| crate::sr2_gun103::flash_scale103(&g.st.muzzle_fx)); // gun103: retail flash emitter size per Muzzle_Effect
        w.fx.iter().map(|f| {
            if t83 { return sr_render::ParticleCard { pos: f.a, axis: f.b - f.a, size: if f.flash { 0.14 } else { 0.03 }, colour: if f.flash { [0.2, 4.0, 0.2, 1.0] } else { [0.2, 3.0, 3.0, 1.0] }, additive: true, soft: true, uv: [0., 0., 1., 1.], ..Default::default() }; }
            if f.flash {
                if let Some(t) = ft.as_ref() {
                    let rot = (seed as f32 * 2.399) % std::f32::consts::TAU;
                    return sr_render::ParticleCard { pos: f.a + (f.b - f.a) * 0.4, axis: Vec3::ZERO, size: 0.16 * fs103, rotation: rot, colour: [2.2, 1.8, 1.4, 1.0], texture: Some(t.clone()), additive: true, soft: false, uv: [0., 0., 1., 1.], ..Default::default() };
                }
                sr_render::ParticleCard { pos: f.a, axis: f.b - f.a, size: 0.14 * fs103, colour: [4.0, 2.6, 1.0, 1.0], additive: true, soft: true, uv: [0., 0., 1., 1.], ..Default::default() }
            } else if let Some(t) = tt.as_ref() {
                sr_render::ParticleCard { pos: f.a, axis: f.b - f.a, size: 0.03, colour: [2.0, 1.8, 1.4, 0.9], texture: Some(t.clone()), additive: true, soft: false, swap_uv: true, uv: [0., 0., 1., 1.], ..Default::default() }
            } else { sr_render::ParticleCard { pos: f.a, axis: f.b - f.a, size: 0.018, colour: [3.0, 2.4, 1.2, 0.8], additive: true, soft: true, uv: [0., 0., 1., 1.], ..Default::default() } }
        }).chain(crate::sr2_gun79::cards79()).collect() // gun79: tracers, impacts, splashes, brass, explosions
    })
}

/// gun76: bitmaps named inside a retail effect file (effect_pc + g_effect_pc in meshes.vpp_pc), as sr2_marker66::effect_bitmaps.
fn effect_bitmaps76(stem: &str) -> Vec<String> {
    let mut out = Vec::new();
    for ext in ["effect_pc", "g_effect_pc"] {
        let Some(d) = crate::sr2_assets::mesh_file(&format!("{stem}.{ext}")) else { continue };
        let mut cur = Vec::new();
        for &b in d.iter().chain(std::iter::once(&0u8)) {
            if (0x20..0x7f).contains(&b) { cur.push(b); continue; }
            if cur.len() >= 5 {
                let s = String::from_utf8_lossy(&cur).to_string();
                let l = s.to_ascii_lowercase();
                if (l.ends_with(".tga") || l.ends_with(".dds")) && !out.contains(&s) { out.push(s); }
            }
            cur.clear();
        }
    }
    out
}
/// gun76: load the held weapon's retail muzzle flash / tracer bitmaps once per weapon (MUZZ76).
fn tex76(renderer: &mut sr_render::Renderer, weapon: &str, muzzle: &str, tracer: &str) {
    if !crate::sr2_weap75::muzz76_on() { return; }
    if with(|w| w.tex76.as_ref().is_some_and(|t| t.0 == weapon)) { return; }
    thread_local! { static CACHE: RefCell<HashMap<String, Option<String>>> = RefCell::new(HashMap::new()); }
    let mut load = |stem: &str| -> Option<String> {
        if let Some(v) = CACHE.with(|c| c.borrow().get(stem).cloned()) { return v; }
        let bs = effect_bitmaps76(stem);
        let mut got = None;
        for b in &bs { if crate::sr2_assets::ensure_gpu(renderer, b, &[stem]).is_some() { got = Some(crate::sr2_assets::key(b)); break; } }
        log::info!("gun76: effect {stem} bitmaps {bs:?} -> {got:?}");
        CACHE.with(|c| c.borrow_mut().insert(stem.to_string(), got.clone()));
        got
    };
    let f = load(muzzle);
    let t = load(tracer);
    with(|w| w.tex76 = Some((weapon.to_string(), f, t)));
}

/// sr2_map HUD: reticle (screen centre, GUESSED look) + ammo (top right, retail HUD weapon corner, GUESSED layout).
pub(crate) fn draw70(out: &mut Vec<sr_ui::UiQuad>, font: &sr_ui::FontAtlas, sw: f32, sh: f32) {
    if !on() { return; }
    if crate::sr2_weap75::hud77_on() { return; } // gun77 HUD77: retail hud.lua weapon icon / ammo / reticule instead of our list + text
    crate::sr2_weap75::hud75(out, font, sw, sh); // gun75: weapon list after a switch / pickup
    with(|w| {
        let Some(gn) = w.gun.as_ref() else { return };
        let (cx, cy) = (sw * 0.5, sh * 0.5);
        let k = (sh / 1080.).max(0.5);
        let gap = (6. + 30. * w.heat) * k;
        let (l, t) = (9. * k, 2. * k);
        let col = [1., 1., 1., 0.85];
        out.push(sr_ui::UiQuad::solid(cx - gap - l, cy - t * 0.5, l, t, col));
        out.push(sr_ui::UiQuad::solid(cx + gap, cy - t * 0.5, l, t, col));
        out.push(sr_ui::UiQuad::solid(cx - t * 0.5, cy - gap - l, t, l, col));
        out.push(sr_ui::UiQuad::solid(cx - t * 0.5, cy + gap, t, l, col));
        let res = gn.reserve.map_or("--".to_string(), |r| r.to_string());
        let s = if w.reload > 0. { format!("{}  RELOADING", gn.st.name) } else { format!("{}  {} | {}", gn.st.name, gn.ammo, res) };
        sr_ui::text(out, font, &s, sw * 0.97, sh * 0.16, (sh * 0.024).max(12.), [1., 1., 1., 0.95], sr_ui::Align::Right);
    })
}

/// Player weapon prop at the rig tag r-hand (as npc67 Weap67). Lives in Sr2PlayerChar (sr2_player.rs, 3 hook lines // combat70).
#[derive(Default)]
pub(crate) struct Hand70 {
    rx: Option<std::sync::mpsc::Receiver<(String, Option<crate::sr2_peds::CpuBody>)>>,
    loading: Option<String>,
    bodies: HashMap<String, crate::sr2_peds::GpuBody>,
    inst: Option<(String, Mat4, Vec<Vec<Mat4>>)>,
}

impl Hand70 {
    pub(crate) fn update(&mut self, renderer: &mut sr_render::Renderer, rig: &sr_anim::Rig, global: &[Mat4], transform: Mat4, mirror: bool) {
        self.inst = None;
        if !on() { return; }
        let Some((m, mz, wname, fxs)) = with(|w| w.gun.as_ref().map(|g| { let (m, mz) = mesh_of(&g.st); (m, mz, g.st.name.clone(), (g.st.muzzle_fx.clone(), g.st.tracer_fx.clone())) })) else { with(|w| { w.muzzle = None; w.grip76 = None; }); return };
        tex76(renderer, &wname, &fxs.0, &fxs.1); // gun76: retail muzzle / tracer effect bitmaps
        if !self.bodies.contains_key(m) && self.loading.as_deref() != Some(m) {
            let (tx, rx) = std::sync::mpsc::channel();
            let rig = rig.clone();
            let mm = m.to_string();
            let _ = std::thread::Builder::new().name("gun70mesh".into()).spawn(move || {
                let b = crate::sr2_peds::load_named_body(&rig, &mm, "", 1).or_else(|| { log::warn!("combat70: mesh {mm} MISSING - cs_ak47"); crate::sr2_peds::load_named_body(&rig, "cs_ak47", "", 1) });
                let _ = tx.send((mm, b));
            });
            self.rx = Some(rx);
            self.loading = Some(m.to_string());
        }
        let got = self.rx.as_ref().and_then(|rx| rx.try_recv().ok());
        if let Some((n, b)) = got {
            match b.and_then(|b| crate::sr2_peds::upload_body(renderer, b)) {
                Some(gb) => { log::info!("combat70: weapon mesh {n} loaded"); self.bodies.insert(n, gb); }
                None => log::warn!("combat70: weapon mesh {n} MISSING"),
            }
            self.rx = None;
        }
        let Some(pal) = hand_pal71("player", rig, global, mirror, m) else { return }; // combat71: shared hand placement
        let mut wm = transform * pal * Mat4::from_translation(if mirror { Vec3::new(-mz.x, mz.y, mz.z) } else { mz });
        // gun76 MUZZ76: the retail item mesh muzzle_flash tag (item frame = grip origin, barrel +Z) instead of the GUESSED cs_* offsets
        let item = transform * pal * grip72m(m, mirror).inverse();
        if let Some(p) = crate::sr2_weap75::muzzle76(&wname) { wm = item * Mat4::from_translation(if mirror { Vec3::new(-p.x, p.y, p.z) } else { p }); }
        with(|w| {
            let nm = wm.w_axis.truncate();
            // gun77: the flash rides the muzzle (a shot from the lowered pose was spawned at last frame's hip muzzle, 9583 c_16)
            if crate::sr2_weap75::muzz76_on() && let Some(old) = w.muzzle { let d = nm - old; if d.length() < 3.0 { for f in w.fx.iter_mut().filter(|f| f.flash) { f.a += d; f.b += d; } } }
            if aim82_on() && let Some(old) = w.muzzle { crate::sr2_gun79::ride82(nm - old); } // aim82: young tracers start at the drawn muzzle
            if crate::sr2_gun79::log80() && w.fire_t < 0.3 { log::info!("muzzle80: render muzzle {nm:.2} xform {:.2} feet {:.2} xform-feet {:.2} nm-feet {:.2}", transform.w_axis.truncate(), w.feet, transform.w_axis.truncate() - w.feet, nm - w.feet); }
            w.muzzle = Some(nm); w.grip76 = Some(item.w_axis.truncate());
            w.barrel81 = item.transform_vector3(Vec3::Z).normalize_or_zero(); // aim81
            if let Some((m0, e0, n0)) = w.pend83.take() { let d = m0 - nm; let sh = (e0 - nm).normalize_or_zero(); let cr = w.aim_pt81.map_or(-1., |p| w.barrel81.dot((p - nm).normalize_or_zero()).clamp(-1., 1.).acos().to_degrees()); log::info!("aim83: shot {n0} fire-origin minus drawn-muzzle {:.3} m [{:.2} {:.2} {:.2}] barrel-vs-shot(drawn) {:.1} deg barrel-vs-crosshair {cr:.1} deg drawn-m-feet {:.2} vel {:.1}", d.length(), d.x, d.y, d.z, w.barrel81.dot(sh).clamp(-1., 1.).acos().to_degrees(), nm - w.feet, w.vel.length()); } // aim83
            if log83() && w.aimed81 { thread_local! { static T83: std::cell::Cell<u32> = const { std::cell::Cell::new(0) }; } let k = T83.with(|t| { let k = t.get() + 1; t.set(k); k }); if k % 20 == 1 && let Some(p) = w.aim_pt81 { log::info!("aim83: aimed barrel-vs-crosshair {:.1} deg vel {:.1} (frame {k})", w.barrel81.dot((p - nm).normalize_or_zero()).clamp(-1., 1.).acos().to_degrees(), w.vel.length()); } }
        });
        let Some(body) = self.bodies.get(m) else { return };
        let pals = body.lods[0].iter().map(|p| vec![pal; p.slots.len()]).collect();
        self.inst = Some((m.to_string(), transform, pals));
    }

    pub(crate) fn push<'a>(&'a self, out: &mut Vec<sr_render::EntityInstance<'a>>) {
        let Some((m, t, pals)) = &self.inst else { return };
        let Some(b) = self.bodies.get(m) else { return };
        for (p, pal) in b.lods[0].iter().zip(pals) {
            out.push(sr_render::EntityInstance { model: &p.model, transform: *t, palette: Some(pal), paint: [1.0; 3] });
        }
    }
}

/// aim81 (session 81, user: "the gun effects STILL don't come from the gun on the boat, the bullets spawn a few cm under the gun ->
/// not towards the crosshair"). STILWATER_AIM81 (=0 old). Causes found (10025 log): (1) the first shot of every burst fired from the
/// LOWERED gun's muzzle (pose70 raises the gun only on the frame after the press) - 0.55 m off and 14 cm under the gun drawn when the
/// tracer shows; (2) tracers were world-fixed while the yacht moves ~15 m/s, so their tails fell behind the gun; (3) the aim clip
/// holds the barrel 14-36 deg off the crosshair line. Fix: fire waits for the raised pose (frame70), tracers ride with the boat
/// (sr2_gun79 carry81) and the upper body (Spine1 subtree) turns so the drawn barrel (item +Z, muzzle_flash tag) points at the
/// crosshair point (camera ray hit / sea / far point) - aim81() below, called by sr2_player before the gun and skin palette.
/// aim82: STILWATER_AIM82 (default OFF until verified on the user boat path; =1 on) - young tracers ride the drawn muzzle (sr2_gun79 ride82).
pub(crate) fn aim82_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| { let on = on() && std::env::var("STILWATER_AIM82").map_or(true, |v| v.trim() != "0"); log::info!("flags85: aim82 {} (STILWATER_AIM82=0 off)", if on { "on" } else { "off" }); on }) // flags85: default ON (was env ==1 only; aim82 10203, in PLAY_S82..S84)
}
/// aim83 (session 83): STILWATER_AIM83 (=0 old). (1) aim81's upper-body aim turn is spread over the whole spine chain (Spine..Spine1..)
/// with a 90 deg cap and 4 passes (was Spine1 only, 45 deg, 2 passes: strafing A/D left the drawn barrel ~27 deg off the shot line,
/// move82 10303); (2) a shot waits (max GATE83_T s) while the drawn barrel is > GATE83 deg off the muzzle -> crosshair line.
/// STILWATER_AIM83_LOG=1 logs every shot's fire origin vs the muzzle drawn in the next render. STILWATER_AIM83_TINT=1 (QA only)
/// colours every gun effect by its source (player flash green, player tracer cyan, player impacts magenta, npc67 shots blue).
pub(crate) fn aim83_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| aim81_on() && std::env::var("STILWATER_AIM83").map_or(true, |v| v.trim() != "0"))
}
pub(crate) fn log83() -> bool { static L: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *L.get_or_init(|| std::env::var("STILWATER_AIM83_LOG").is_ok_and(|v| v.trim() == "1")) }
pub(crate) fn tint83() -> bool { static L: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *L.get_or_init(|| std::env::var("STILWATER_AIM83_TINT").is_ok_and(|v| v.trim() == "1")) }
const GATE83: f32 = 25.0; // GUESSED
const GATE83_T: f32 = 0.15; // GUESSED
pub(crate) fn aim81_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on() && std::env::var("STILWATER_AIM81").map_or(true, |v| v.trim() != "0"))
}
/// aim81: the shot ray goes through the DRAWN reticule. HUD77 draws the retail reticule at the hud doc's 'reticules' anchor
/// y = 292 of 720 (VERIFIED, log 10101; LOOKED a_on_24: reticule 69 px above the screen centre, bullets hit the centre = the
/// user's "bullets not going towards the crosshair"). The camera forward is the screen centre, so the aim ray is turned up by
/// the reticule's offset: dir = fwd + up * ndc_y * tan(fov_y / 2). draw70's own reticule (HUD77 off) is at the centre = fwd.
pub(crate) fn ret_dir81(fwd: Vec3, fov_y_deg: f32) -> Vec3 {
    let f = fwd.normalize_or_zero();
    if !aim81_on() || !crate::sr2_weap75::hud77_on() || f == Vec3::ZERO { return fwd; }
    let Some(ry) = crate::sr2_hud59::rety81() else { return fwd };
    let ndc = (1.0 - 2.0 * (ry as f32 / 720.0)).clamp(-0.9, 0.9);
    let right = f.cross(Vec3::Y).normalize_or_zero();
    let up = right.cross(f).normalize_or_zero();
    if up == Vec3::ZERO { return fwd; }
    (f + up * ndc * (fov_y_deg.to_radians() * 0.5).tan()).normalize_or_zero()
}
fn log81() -> bool { static L: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *L.get_or_init(|| std::env::var("STILWATER_AIM81_LOG").is_ok_and(|v| v.trim() == "1")) }
/// aim81: turn the Spine1 subtree of the posed global matrices so the held barrel points at the crosshair point (max 45 deg, GUESSED).
pub(crate) fn aim81(rig: &sr_anim::Rig, g: &mut [Mat4], transform: Mat4, mirror: bool) {
    if !aim81_on() { return; }
    let Some((item, wname, pt)) = with(|w| { if !w.aimed81 { return None; } let gn = w.gun.as_ref()?; Some((mesh_of(&gn.st).0, gn.st.name.clone(), w.aim_pt81?)) }) else { return };
    let Some(sp) = rig.find("Spine1").or_else(|| rig.bones.iter().position(|b| b.name.to_ascii_lowercase().contains("spine"))) else { return };
    let s = Mat4::from_scale(Vec3::new(-1., 1., 1.));
    let p = transform.inverse().transform_point3(pt);
    let pu = if mirror { Vec3::new(-p.x, p.y, p.z) } else { p }; // crosshair point in the unmirrored rig space
    let tag = crate::sr2_weap75::muzzle76(&wname).unwrap_or(Vec3::new(0., 0.05, 0.6));
    let under = |root: usize| -> Vec<bool> { (0..rig.bones.len()).map(|b| { let mut c = Some(b); let mut n = 0; while let Some(i) = c { if i == root { return true; } n += 1; if n > 64 { break; } c = rig.bones.get(i).and_then(|x| x.parent); } false }).collect() };
    let inside: Vec<bool> = under(sp);
    // aim83: the spine chain = every 'spine*' bone that is an ancestor of Spine1, Spine1 itself, or under it (root -> tip order)
    let chain83: Vec<(usize, Vec<bool>)> = if aim83_on() {
        let mut v: Vec<(usize, usize)> = (0..rig.bones.len()).filter(|&b| rig.bones[b].name.to_ascii_lowercase().starts_with("spine") && (inside[b] || under(b)[sp])).map(|b| { let mut d = 0; let mut c = rig.bones[b].parent; while let Some(i) = c { d += 1; if d > 64 { break; } c = rig.bones[i].parent; } (d, b) }).collect();
        v.sort();
        v.into_iter().map(|(_, b)| (b, under(b))).collect()
    } else { Vec::new() };
    let lim = if aim83_on() { 90f32 } else { 45f32 }.to_radians();
    let mut total = 0.0f32;
    for _ in 0..if aim83_on() { 4 } else { 2 } {
        let Some(pal) = hand_pal71("aim81", rig, g, mirror, item) else { return };
        let u = (if mirror { s * pal * s } else { pal }) * grip72(item).inverse(); // item frame: grip origin, barrel +Z
        let mz = u.transform_point3(tag);
        let bar = u.transform_vector3(Vec3::Z).normalize_or_zero();
        let want = pu - mz;
        if want.length() < 2.0 || bar == Vec3::ZERO { return; }
        let (axis, ang) = Quat::from_rotation_arc(bar, want.normalize()).to_axis_angle();
        let ang = ang.min(lim - total);
        if ang < 0.002 || !axis.is_finite() { break; }
        total += ang;
        if !chain83.is_empty() {
            // aim83: equal share per spine bone (same axis -> the barrel direction turns by the full angle)
            let part = ang / chain83.len() as f32;
            for (b, ins) in &chain83 {
                let c = g.get(*b).map_or(Vec3::ZERO, |m| m.w_axis.truncate());
                let r = Mat4::from_translation(c) * Mat4::from_quat(Quat::from_axis_angle(axis, part)) * Mat4::from_translation(-c);
                for (m, &k) in g.iter_mut().zip(ins) { if k { *m = r * *m; } }
            }
            continue;
        }
        let c = g.get(sp).map_or(Vec3::ZERO, |m| m.w_axis.truncate());
        let r = Mat4::from_translation(c) * Mat4::from_quat(Quat::from_axis_angle(axis, ang)) * Mat4::from_translation(-c);
        for (m, &k) in g.iter_mut().zip(&inside) { if k { *m = r * *m; } }
    }
    if log81() { thread_local! { static T: std::cell::Cell<u32> = const { std::cell::Cell::new(0) }; } let n = T.with(|t| { let n = t.get() + 1; t.set(n); n }); if n % 30 == 1 { log::info!("aim81: spine turn {:.1} deg (bone {}, aim83 chain {:?})", total.to_degrees(), rig.bones[sp].name, chain83.iter().map(|c| rig.bones[c.0].name.as_str()).collect::<Vec<_>>()); } }
}

/// combat71 (session 71): STILWATER_HAND71 (default ON, =0 old) - where a held weapon prop sits, shared by EVERY SR2 holder
/// (player Hand70, police Weap67, sr2_combat melee NPCs). User s71 shots 2/3: batons on the floor / floating beside the cop.
/// Old path: the animated R-HandProp bone (clip keys) * tag r-hand rotation^T. The SR2 ped clips' prop-bone keys put the item
/// off the palm (cut32 found 10-18 cm in cutscenes; in-game clips worse). New path (= cut32 hv5, VERIFIED for cutscene props):
/// the prop bone sits at its BIND offset under the animated hand bone; long two-handed items (shotgun / rifles) keep the clip
/// keys (the key carries mesh-centre -> grip, cut32 GUESSED split) unless the keyed bone strays > 0.30 m from the hand (GUESSED).
/// Returns the prop's model-space matrix (mirror applied as the body palette does).
pub(crate) fn hand71_on() -> bool {
    static ON: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_HAND71").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(1)) != 0
}
pub(crate) fn long71(item: &str) -> bool {
    let i = item.to_ascii_lowercase();
    ["ak47", "shotgun", "m16", "rifle", "sniper", "rpg", "spas", "ar50", "ar200", "t3k", "bat", "12_gauge", "twelve_gauge"].iter().any(|k| i.contains(k))
}
/// combat72 (session 72): STILWATER_GRIP72 (default ON, =0 = combat71 HAND71 placement) - the held cs_* prop meshes are the
/// cutscene copies of the retail weapon items, authored in another frame. Retail item smeshes (items_3d.xtbl: nightstick =
/// p_tonfa.smeshx, pump_action_shotgun = p_shotgun, ak47 = p_ak47, AR200 = p_ar200, beretta = p_beretta) have their origin AT
/// THE GRIP (tag weapon_handle = identity at 0, VERIFIED smesh_pc tag dump), barrel +Z, and the game attaches that origin to
/// the rig tag r-hand. The cs_* meshes: cs_nightstick verts at Y 0.32..1.10 = the tonfa 0.4 m off its grip and turned 45 deg.
/// Matrix = cs_* raw vertex frame -> retail item frame, rigid ICP fit of the g_cmesh_pc vs g_smesh_pc vertex buffers
/// (combat72 probe + _engine_scratch/s72/combat72_tools/icp.py): nightstick / shotgun / ar200 VERIFIED exact (median 0.0 mm),
/// ak47 median 1 mm (cs mesh has extra parts), cs_pistol (beretta_hi) vs p_beretta median 6 mm (different LOD, GUESSED-ish).
pub(crate) fn grip72_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| hand71_on() && std::env::var("STILWATER_GRIP72").map_or(true, |v| v.trim() != "0"))
}
pub(crate) fn grip72(item: &str) -> Mat4 {
    if !grip72_on() { return Mat4::IDENTITY; }
    // rows of R (p = R * cs + t)
    let (r, t): ([[f32; 3]; 3], [f32; 3]) = match item.to_ascii_lowercase().as_str() {
        "cs_nightstick" => ([[0.7086, 0., 0.7056], [0., 1., 0.], [-0.7056, 0., 0.7086]], [0.0040, -0.3891, 0.1308]),
        "cs_shotgun" => ([[0.9943, 0.1067, 0.], [-0.1067, 0.9943, 0.], [0., 0., 1.]], [0.0264, 0.0923, 0.2774]),
        "cs_ak47" => ([[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]], [-0.0090, -0.4821, 0.2245]),
        "cs_ar200" => ([[0.9917, 0.1284, 0.], [-0.1284, 0.9917, 0.], [0., 0., 1.]], [-0.0233, -0.4318, 0.2179]),
        "cs_pistol" => ([[0.9790, 0.2037, -0.0121], [-0.2040, 0.9776, -0.0516], [0.0013, 0.0530, 0.9986]], [0.0104, 0.0228, 0.0300]),
        _ => return Mat4::IDENTITY,
    };
    let m3 = glam::Mat3::from_cols(Vec3::new(r[0][0], r[1][0], r[2][0]), Vec3::new(r[0][1], r[1][1], r[2][1]), Vec3::new(r[0][2], r[1][2], r[2][2]));
    let q = Quat::from_mat3(&m3).normalize();
    Mat4::from_rotation_translation(q, Vec3::from(t))
}
/// combat72: grip72 in the (possibly mirrored) palette space of the loaded mesh.
fn grip72m(item: &str, mirror: bool) -> Mat4 { let c = grip72(item); if mirror { let s = Mat4::from_scale(Vec3::new(-1., 1., 1.)); s * c * s } else { c } }
pub(crate) fn hand_pal71(who: &str, rig: &sr_anim::Rig, global: &[Mat4], mirror: bool, item: &str) -> Option<Mat4> {
    let tag = rig.tags.iter().find(|t| t.name.eq_ignore_ascii_case("r-hand"));
    let bone = tag.map(|t| t.bone).or_else(|| rig.find("R-HandProp"))?;
    let mut gb = *global.get(bone)?;
    let parent = rig.bones.get(bone).and_then(|b| b.parent);
    let mut how = "clip";
    if let Some(p) = parent && let Some(gp) = global.get(p).copied() {
        let bind = rig.bones[bone].local_offset;
        let keyed = gb.w_axis.truncate().distance(gp.w_axis.truncate());
        if hand71_on() && (grip72_on() || !long71(item) || keyed > 0.30 || !gb.is_finite()) { gb = gp * Mat4::from_translation(bind); how = if grip72_on() { "grip72" } else { "bind" }; } // combat72: GRIP72 = every item at the bind prop bone, mesh moved to its retail grip
        log71(who, item, rig, global, bone, p, keyed, bind.length(), how);
    }
    let tag_m = tag.map_or(Mat4::IDENTITY, |t| Mat4::from_translation(t.translation) * Mat4::from_mat3(t.rotation.transpose()));
    let h = gb * tag_m * grip72(item); // combat72: cs_* mesh frame -> retail item frame (origin = grip)
    let s = Mat4::from_scale(Vec3::new(-1., 1., 1.));
    let pal = if mirror { s * h * s } else { h };
    pal.is_finite().then_some(pal)
}
/// combat71: STILWATER_HAND71_LOG=1 evidence (per holder every 2 s): keyed prop-bone distance from the hand vs its bind offset.
fn log71(who: &str, item: &str, rig: &sr_anim::Rig, global: &[Mat4], bone: usize, p: usize, keyed: f32, bind: f32, how: &str) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("STILWATER_HAND71_LOG").is_ok_and(|v| v.trim() == "1")) { return; }
    thread_local! { static T: RefCell<HashMap<String, std::time::Instant>> = RefCell::new(HashMap::new()); }
    let due = T.with(|t| { let mut t = t.borrow_mut(); let now = std::time::Instant::now(); match t.get(who) { Some(x) if now.duration_since(*x).as_secs_f32() < 2.0 => false, _ => { t.insert(who.to_string(), now); true } } });
    if !due { return; }
    let rh = global.get(p).map(|m| m.w_axis.truncate());
    let pel = rig.bones.iter().position(|b| b.name.eq_ignore_ascii_case("pelvis") || b.name.eq_ignore_ascii_case("bip01 pelvis")).and_then(|b| global.get(b)).map(|m| m.w_axis.truncate());
    log::info!("combat71 hand: {who} {item} {how} prop bone {} parent {} keyed {keyed:.3} m bind {bind:.3} m | prop {:.2?} rhand {:.2?} pelvis {:.2?}",
        rig.bones[bone].name, rig.bones[p].name, global[bone].w_axis.truncate(), rh, pel);
}

/// combat71: STILWATER_DROP71 (default ON with HAND71, =0 = the dead keep holding it): a holder who dies drops the held prop.
/// Retail SR2 NPCs let go of their weapon when they die (it falls and lies on the ground as a pickup). GUESSED physics: the prop
/// leaves the hand with the hand's last motion + a small random push, falls with gravity to the holder's feet height, bounces once
/// and settles lying flat (long axis = prop Z kept horizontal). No world collision beyond the floor plane (GUESSED).
pub(crate) fn drop71_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| hand71_on() && std::env::var("STILWATER_DROP71").map_or(true, |v| v.trim() != "0"))
}
struct Drop71 { m: Mat4, vel: Vec3, spin: Vec3, floor: f32, t: std::time::Instant, landed: bool, item: String }
thread_local! {
    static LAST71: RefCell<HashMap<String, (Mat4, Vec3, std::time::Instant)>> = RefCell::new(HashMap::new());
    static DROPS71: RefCell<HashMap<String, Drop71>> = RefCell::new(HashMap::new());
}

/// combat71: one call per holder per frame (police Weap67, player Hand70). Returns (instance transform, prop palette matrix):
/// alive = (transform, hand_pal71), dead = the dropped prop in world space (palette identity).
pub(crate) fn place71(who: &str, item: &str, rig: &sr_anim::Rig, global: &[Mat4], transform: Mat4, mirror: bool, dead: bool) -> Option<(Mat4, Mat4)> {
    let now = std::time::Instant::now();
    if dead && TAKEN75.with(|t| t.borrow().contains(who)) { return None; } // gun75: picked up by the player
    if !dead && TAKEN75.with(|t| !t.borrow().is_empty()) { TAKEN75.with(|t| { t.borrow_mut().remove(who); }); }
    if dead && drop71_on() {
        let have = DROPS71.with(|d| d.borrow().contains_key(who));
        if !have {
            let (m0, v0) = LAST71.with(|l| l.borrow().get(who).map(|x| (x.0, x.1))).or_else(|| hand_pal71(who, rig, global, mirror, item).map(|p| (transform * p, Vec3::ZERO)))?;
            let h = sr_formats::sr2_charmesh::sr2_name_crc(who);
            let push = Vec3::new((h & 0xff) as f32 / 255. - 0.5, 0.6, ((h >> 8) & 0xff) as f32 / 255. - 0.5) * 1.2; // GUESSED
            let spin = Vec3::new(((h >> 16) & 0xff) as f32 / 255. - 0.5, ((h >> 24) & 0xff) as f32 / 255. - 0.5, 0.3) * 9.; // GUESSED rad/s
            let m0 = m0 * grip72m(item, mirror).inverse(); // combat72: simulate the grip frame (cs_nightstick origin is 0.4 m off the baton)
            let floor = transform.w_axis.y.min(m0.w_axis.y - 0.05) + 0.03;
            log::info!("combat71: {who} drops {item} at {:.2?} (floor {floor:.2})", m0.w_axis.truncate());
            let n103 = crate::sr2_npc102::on103(); // npc103: limited hand velocity (no fling over the head), slower spin
            if n103 { crate::sr2_npc102::drop_new103(who); }
            let (vel, spin) = if n103 { (crate::sr2_npc102::drop_v103(v0, push), spin * 0.6) } else { (v0.clamp_length_max(4.) + push, spin) };
            DROPS71.with(|d| { d.borrow_mut().insert(who.to_string(), Drop71 { m: m0, vel, spin, floor, t: now, landed: false, item: item.to_string() }); });
        }
        return DROPS71.with(|d| {
            let mut d = d.borrow_mut();
            let x = d.get_mut(who)?;
            let dt = now.duration_since(x.t).as_secs_f32().min(0.1);
            x.t = now;
            if crate::sr2_npc102::on103() { crate::sr2_npc102::drop_step103(who, &x.item, &mut x.m, &mut x.vel, &mut x.spin, x.floor, &mut x.landed, dt); return Some((x.m * grip72m(&x.item, mirror), Mat4::IDENTITY)); } // npc103: game clock, end-point floor contact, topple flat
            let (sc, mut q, mut p) = x.m.to_scale_rotation_translation();
            if !x.landed || x.vel.length_squared() > 1e-4 {
                x.vel.y -= 9.81 * dt;
                p += x.vel * dt;
                q = (Quat::from_scaled_axis(x.spin * dt) * q).normalize();
                if p.y < x.floor {
                    p.y = x.floor;
                    if x.vel.y < -1.5 { x.vel = Vec3::new(x.vel.x * 0.35, -x.vel.y * 0.25, x.vel.z * 0.35); x.spin *= 0.4; } // GUESSED bounce
                    else { x.vel = Vec3::ZERO; x.spin = Vec3::ZERO; x.landed = true; }
                }
            }
            if x.landed {
                // lie flat: rotate the prop's long axis (Z) onto the floor plane
                let z = q * if grip72_on() && x.item.to_ascii_lowercase().contains("nightstick") { Vec3::Y } else { Vec3::Z }; // combat72: tonfa shaft = item Y
                let flat = Vec3::new(z.x, 0., z.z);
                if flat.length_squared() > 1e-4 { let r = Quat::from_rotation_arc(z, flat.normalize()); q = Quat::IDENTITY.slerp(r, (dt * 8.).min(1.)) * q; }
            }
            x.m = Mat4::from_scale_rotation_translation(sc, q, p);
            Some((x.m * grip72m(&x.item, mirror), Mat4::IDENTITY))
        });
    }
    if !dead { DROPS71.with(|d| { d.borrow_mut().remove(who); }); }
    let pal = hand_pal71(who, rig, global, mirror, item)?;
    let wm = transform * pal;
    LAST71.with(|l| {
        let mut l = l.borrow_mut();
        let v = l.get(who).map_or(Vec3::ZERO, |(m, _, t)| { let s = now.duration_since(*t).as_secs_f32(); if s > 1e-3 && s < 0.2 { (wm.w_axis.truncate() - m.w_axis.truncate()) / s } else { Vec3::ZERO } });
        l.insert(who.to_string(), (wm, v, now));
    });
    Some((transform, pal))
}
/// combat71: drop every remembered prop (mission reset / unload).
pub(crate) fn clear71() { DROPS71.with(|d| d.borrow_mut().clear()); LAST71.with(|l| l.borrow_mut().clear()); TAKEN75.with(|t| t.borrow_mut().clear()); }

/// coord72: offline probe (cargo test -p stilwater coord72_props -- --ignored --nocapture): held prop mesh frames vs the
/// r-hand tag in the retail 1h / pistol ready poses (why the nightstick sits sideways / off the fist, user s71+s72).
/// combat72: offline probe (cargo test -p stilwater combat72_slice -- --ignored --nocapture): prop mesh slices along each axis
/// (where the grip / side handle of the nightstick is) + is the retail in-game p_tonfa mesh readable.
#[cfg(test)]
mod combat72_probe {
    use glam::Vec3;
    #[test]
    #[ignore]
    fn combat72_slice() {
        let Some(rig) = crate::sr2_peds::load_rig2() else { println!("combat72: no rig"); return };
        for m in ["cs_nightstick", "cs_pistol", "cs_shotgun"] {
            let Some(b) = crate::sr2_peds::load_named_body(&rig, m, "", 1) else { println!("combat72 {m} MISSING"); continue };
            let pts: Vec<Vec3> = b.lods[0].iter().flat_map(|p| p.verts.iter().map(|v| Vec3::from(v.position))).collect();
            let c = pts.iter().fold(Vec3::ZERO, |a, p| a + *p) / pts.len().max(1) as f32;
            println!("combat72 {m}: {} verts centroid {c:.3?}", pts.len());
            for ax in 0..3usize {
                let (lo, hi) = pts.iter().fold((1e9f32, -1e9f32), |(l, h), p| (l.min(p[ax]), h.max(p[ax])));
                let n = 16;
                for i in 0..n {
                    let a = lo + (hi - lo) * i as f32 / n as f32; let bb = lo + (hi - lo) * (i + 1) as f32 / n as f32;
                    let sl: Vec<&Vec3> = pts.iter().filter(|p| p[ax] >= a && (p[ax] < bb || i == n - 1)).collect();
                    if sl.is_empty() { continue; }
                    let (mut l, mut h) = (Vec3::splat(1e9), Vec3::splat(-1e9));
                    for p in &sl { l = l.min(**p); h = h.max(**p); }
                    println!("combat72 {m} ax{ax} [{a:.3},{bb:.3}] n {:4} lo {l:.3?} hi {h:.3?}", sl.len());
                }
            }
        }
        if let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() {
            for f in ["p_tonfa.smesh_pc", "p_tonfa.gsmesh_pc", "p_tonfa.g_smesh_pc", "cs_nightstick.cmesh_pc", "cs_nightstick.rig_pc", "sr2_onebone_rig.rig_pc", "p_pistol.smesh_pc", "p_shotgun.smesh_pc", "p_shotgun.g_smesh_pc", "cs_nightstick.g_cmesh_pc", "cs_pistol.cmesh_pc", "cs_pistol.g_cmesh_pc", "p_beretta.smesh_pc", "p_beretta.g_smesh_pc", "cut_beretta.smesh_pc", "cut_beretta.g_smesh_pc", "p_dblb_shotgun.smesh_pc", "p_dblb_shotgun.g_smesh_pc"] {
                let d = inst.read(f);
                println!("combat72 file {f}: {:?}", d.as_ref().map(|d| d.len()));
                if let Some(d) = d { let n = d.len().min(64); println!("combat72 file {f} head {:02x?}", &d[..n]); let _ = std::fs::create_dir_all(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../_engine_scratch/s72/combat72")); let _ = std::fs::write(format!("{}/../../../_engine_scratch/s72/combat72/{f}", env!("CARGO_MANIFEST_DIR")), &d); }
            }
        }
    }
}

#[cfg(test)]
mod coord72_probe {
    use glam::{Mat4, Vec3};
    #[test]
    #[ignore]
    fn coord72_props() {
        let Some(rig) = crate::sr2_peds::load_rig2() else { println!("coord72: no rig"); return };
        for t in &rig.tags { println!("coord72 tag {} bone {} ({}) t {:?} rot {:?}", t.name, t.bone, rig.bones.get(t.bone).map_or("?", |b| b.name.as_str()), t.translation, t.rotation); }
        for (i, b) in rig.bones.iter().enumerate() { if b.name.starts_with("R-") || b.name.starts_with("r-") { println!("coord72 bone {i} {} parent {:?} off {:?}", b.name, b.parent.map(|p| rig.bones[p].name.clone()), b.local_offset); } }
        let mut axes = Vec::new();
        for m in ["cs_nightstick", "cs_pistol", "cs_shotgun"] {
            let Some(b) = crate::sr2_peds::load_named_body(&rig, m, "", 1) else { println!("coord72 {m} MISSING"); continue };
            let pts: Vec<Vec3> = b.lods[0].iter().flat_map(|p| p.verts.iter().map(|v| Vec3::from(v.position))).collect();
            let joints: std::collections::BTreeSet<u8> = b.lods[0].iter().flat_map(|p| p.verts.iter().flat_map(|v| v.joints)).collect();
            let (mut lo, mut hi) = (Vec3::splat(1e9), Vec3::splat(-1e9));
            for p in &pts { lo = lo.min(*p); hi = hi.max(*p); }
            let ext = hi - lo;
            let ax = if ext.x >= ext.y && ext.x >= ext.z { Vec3::X } else if ext.y >= ext.z { Vec3::Y } else { Vec3::Z };
            println!("coord72 mesh {m}: {} verts, bbox {lo:.3?}..{hi:.3?} ext {ext:.3?} long axis {ax:?} joints {joints:?} slots {:?}", pts.len(), b.lods[0].iter().map(|p| p.verts.len()).collect::<Vec<_>>());
            axes.push((m, ax, lo.dot(ax), hi.dot(ax)));
        }
        let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() else { return };
        let Ok(v) = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")) else { return };
        let hand = rig.find("R-Hand");
        let fore = rig.bones.iter().position(|b| b.name.eq_ignore_ascii_case("R-Forearm"));
        for clip in ["gml1_1h_rd", "gml1_1h_rd_run", "gml1_1h_rd_attk_a", "gml1_ps_rd", "gml1_ak_rd"] {
            let Some(e) = v.find(&format!("{clip}.anim_pc")) else { println!("coord72 clip {clip} MISSING"); continue };
            let Ok(d) = v.read(e) else { continue };
            let Ok(c) = sr_anim::sr2_pose::Sr2Clip::parse(clip, &d, &rig) else { continue };
            for k in [0.0f32, 0.5] {
                let t = c.duration() * k;
                let g = sr_anim::sr2_pose::global_from_local(&rig, &c.sample_local_trs(&rig, t));
                let hp = hand.map(|h| g[h].w_axis.truncate());
                let fd = match (fore, hand) { (Some(f), Some(h)) => (g[h].w_axis.truncate() - g[f].w_axis.truncate()).normalize_or_zero(), _ => Vec3::ZERO };
                let hx = hand.map(|h| (g[h].x_axis.truncate(), g[h].y_axis.truncate(), g[h].z_axis.truncate()));
                println!("coord72 {clip} t {t:.2}: hand {hp:.2?} forearm->hand {fd:.2?} hand axes {hx:.2?}");
                for (m, ax, a0, a1) in &axes {
                    let Some(pal) = super::hand_pal71("probe", &rig, &g, false, m) else { continue };
                    let o = pal.transform_point3(Vec3::ZERO);
                    let e0 = pal.transform_point3(*ax * *a0);
                    let e1 = pal.transform_point3(*ax * *a1);
                    let dir = (e1 - e0).normalize_or_zero();
                    println!("coord72   {m}: origin {o:.2?} ends {e0:.2?} / {e1:.2?} axis {dir:.2?} (dot forearm {:.2}) origin-hand {:.3} m", dir.dot(fd), hp.map_or(0., |h| h.distance(o)));
                    let _ = Mat4::IDENTITY;
                }
            }
        }
    }
}
