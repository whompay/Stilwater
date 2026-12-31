// SPDX-License-Identifier: Apache-2.0
//! sr2map64: Saints Row 2 pause map + GPS, 1:1 with retail SR2 PC where the data allows.
//! - Roads: the RETAIL SR2 traffic lanes of sr2_city.city_pc (chunks3.vpp_pc, layout from sr2city58.md) become a
//!   stilwater_traffic2::LaneGraph, so the SR1 lane-graph GPS (mission/gps.rs) routes on SR2 streets.
//! - Pause map: retail pause_map.vint_doc + pause_map.lua on sr2_vint (frame, header, filters, button tips); the map
//!   itself (engine side in retail: 'map_mode' = pause_map) is drawn here from ui_map_world_city + retail map_* icons.
//! Switch: STILWATER_SR2MAP64 (=0 = old: no SR2 pause map, no GPS).

use glam::{Vec2, Vec3};
use std::sync::{Arc, OnceLock};
use stilwater_traffic2::{LaneEdge, LaneGraph, LaneNode};

pub(crate) fn on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(on_raw146); } on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn on_raw146() -> bool { std::env::var("STILWATER_SR2MAP64").map_or(true, |v| v.trim() != "0") }

// ------------------------------------------------------------------------------------------------
// Retail SR2 road lanes (sr2_city.city_pc). VERIFIED layout: sr2city58.md (lanes section at 0x13ac0).

/// One retail lane: flags + polyline in ENGINE space (x = -retail x).
#[derive(Clone, Debug)]
pub(crate) struct Lane { pub flags: u32, pub pts: Vec<Vec3> }

fn u32_at(d: &[u8], o: usize) -> Option<u32> { Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?)) }
fn f32_at(d: &[u8], o: usize) -> Option<f32> { Some(f32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?)) }
fn v3_at(d: &[u8], o: usize) -> Option<Vec3> { Some(Vec3::new(-f32_at(d, o)?, f32_at(d, o + 4)?, f32_at(d, o + 8)?)) }

/// Parse every lane of sr2_city.city_pc. Directory = (count, offset) pairs at base 0x13ac4; the 4 arrays used are
/// found by their retail offsets (lanes +0xb1c04, points +0x88, in-handles +0x56b0c, out-handles +0x84388).
pub(crate) fn parse_lanes(d: &[u8]) -> Option<Vec<Lane>> {
    if u32_at(d, 0)? != 0xBBC1_7EEE { return None; }
    let base = 0x13ac4usize;
    let mut dir = Vec::new();
    for i in 0..40 { let (c, o) = (u32_at(d, base + i * 8)?, u32_at(d, base + i * 8 + 4)?); dir.push((c as usize, o as usize)); }
    let find = |off: usize| dir.iter().find(|(_, o)| *o == off).copied();
    let (nl, la) = find(0xb1c04)?;
    let (np, pb) = find(0x88)?;
    let (nh, cb) = find(0x56b0c)?;
    let (_, db) = find(0x84388)?;
    let (la, pb, cb, db) = (base + la, base + pb, base + cb, base + db);
    let mut out = Vec::with_capacity(nl);
    for i in 0..nl {
        let r = la + i * 60;
        let (po, ho, n, flags) = (u32_at(d, r)? as usize / 12, u32_at(d, r + 8)? as usize / 12, u32_at(d, r + 12)? as usize, u32_at(d, r + 16)?);
        if n < 2 || po + n > np || ho + n - 1 > nh { continue; }
        let mut pts = vec![v3_at(d, pb + po * 12)?];
        for k in 0..n - 1 {
            let (p0, p3) = (v3_at(d, pb + (po + k) * 12)?, v3_at(d, pb + (po + k + 1) * 12)?);
            let (p1, p2) = (v3_at(d, db + (ho + k) * 12)?, v3_at(d, cb + (ho + k) * 12)?);
            let len = p0.distance(p1) + p1.distance(p2) + p2.distance(p3);
            let steps = ((len / 4.0).ceil() as usize).clamp(1, 32);
            for s in 1..=steps {
                let t = s as f32 / steps as f32;
                let u = 1.0 - t;
                pts.push(p0 * (u * u * u) + p1 * (3.0 * u * u * t) + p2 * (3.0 * u * t * t) + p3 * (t * t * t));
            }
        }
        out.push(Lane { flags, pts });
    }
    Some(out)
}

/// Road lanes for cars (GPS): flag 0x400 surface roads / 0x100 alleys (sr2city58 plot p4, GUESSED meaning).
fn gps_lane(flags: u32) -> bool { flags & 0x500 != 0 }

/// Lanes -> directed graph (lane end joins the lane whose start is within 0.35 m).
pub(crate) fn build_graph(lanes: &[Lane]) -> LaneGraph {
    let mut g = LaneGraph::default();
    let mut cells: std::collections::HashMap<(i32, i32), Vec<usize>> = Default::default();
    let mut node = |g: &mut LaneGraph, p: Vec3| -> usize {
        let c = ((p.x / 1.0).floor() as i32, (p.z / 1.0).floor() as i32);
        for dx in -1..=1 { for dz in -1..=1 {
            if let Some(v) = cells.get(&(c.0 + dx, c.1 + dz)) { for &n in v { if g.nodes[n].position.distance(p) < 0.35 { return n; } } }
        } }
        let id = g.nodes.len();
        g.nodes.push(LaneNode { id, position: p, width: 3.5, lanes: 1, junction: false });
        cells.entry(c).or_default().push(id);
        id
    };
    for l in lanes.iter().filter(|l| gps_lane(l.flags)) {
        let (a, b) = (node(&mut g, l.pts[0]), node(&mut g, *l.pts.last().unwrap()));
        let id = g.edges.len();
        g.edges.push(LaneEdge { id, from: a, to: b, polyline: l.pts.clone(), width: 3.5, lanes: 1, speed_mps: if l.flags & 0x10 != 0 { 20.0 } else { 10.0 }, bidirectional: false });
    }
    g
}

static ROADS: OnceLock<Option<Arc<LaneGraph>>> = OnceLock::new();
static ROADS_STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The SR2 road graph once the loader thread finished (None while loading / when it failed).
pub(crate) fn roads() -> Option<Arc<LaneGraph>> {
    if !ROADS_STARTED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        let _ = std::thread::Builder::new().name("sr2map64 roads".into()).spawn(|| {
            let t = std::time::Instant::now();
            let g = sr_formats::sr2_tables::Sr2Install::find_default().and_then(|i| i.read("sr2_city.city_pc")).and_then(|d| parse_lanes(&d)).map(|l| Arc::new(build_graph(&l)));
            log::info!("sr2map64: SR2 road graph {} ({} ms)", g.as_ref().map_or("FAILED".to_string(), |g| format!("{} nodes {} lanes", g.nodes.len(), g.edges.len())), t.elapsed().as_millis());
            let _ = ROADS.set(g);
        });
    }
    ROADS.get().cloned().flatten()
}

// ------------------------------------------------------------------------------------------------
// Map projection: ui_map_world_city.tga 2048 px; same fit as the HUD radar (sr2_hud59 MAP_*, GUESSED, sr2hud60.md).
pub(crate) const MAP_TEX: f32 = 2048.0;
pub(crate) const MAP_PX_PER_M: f32 = 0.347826;
pub(crate) const MAP_C: [f32; 2] = [1256.35, 1121.39];
/// engine pos -> map texture px
pub(crate) fn map_px(e: Vec3) -> Vec2 { Vec2::new(MAP_C[0] - MAP_PX_PER_M * (-e.x), MAP_C[1] + MAP_PX_PER_M * e.z) }
/// map texture px -> engine (x, z)
pub(crate) fn map_world(p: Vec2) -> Vec2 { Vec2::new((p.x - MAP_C[0]) / MAP_PX_PER_M, (p.y - MAP_C[1]) / MAP_PX_PER_M) }

// ------------------------------------------------------------------------------------------------
// map64: SR2 pause map (M) + GPS. The frame/header/filters/button tips are the RETAIL pause_map.vint_doc objects
// (loaded objects-only into the HUD vint host: the retail pause_map.lua unloads the doc after ~11 frames without the
// engine's pause-menu natives, sr2map64_dump), positioned by us; the map itself (retail: engine 'map_mode' pause_map)
// is ui_map_world_city in the doc's map clip (map_grp anchor 258,63 + clip 770x575, VERIFIED doc values).
// Controls (PC, GUESSED where retail binds differ): M / Esc close, WASD pan, Up/Down or E/Q zoom, Left/Right filters,
// Enter set/remove waypoint at the cursor (screen centre of the map).

use std::cell::RefCell;
use std::collections::HashSet;
use winit::keyboard::KeyCode;

/// map viewport in 1280x720 doc space (map_grp anchor + pause_map 'Other' size 758x575, VERIFIED doc values)
const VIEW: [f32; 4] = [258.0, 63.0, 758.0, 575.0];
const FILTERS: [&str; 7] = ["all", "cribs", "stores", "activities", "strongholds", "missions", "none"];
/// route colour (GUESSED: the doc's own highlight blue, line_1_txt tint)
const ROUTE: [f32; 4] = [0.298, 0.584, 0.929, 1.0];

#[derive(Default)]
struct St {
    open: bool,
    doc: u32,
    /// map centre in map texture px, zoom = doc px per map px
    centre: Vec2,
    zoom: f32,
    filter: usize,
    waypoint: Option<Vec3>,
    gps: crate::mission::gps::Gps,
    target: Option<Vec3>,
    player: Vec3,
    heading: f32,
    held: HashSet<KeyCode>,
    dirty: bool,
    /// map98: the map is shown as the SR2 pause menu's MAP tab (world frozen, keys from gamesel56 while paused)
    pause98: bool,
    /// map98: keys held while the pause-tab map is up (the app's held set is cleared while paused)
    held98: HashSet<KeyCode>,
}

thread_local! { static ST: RefCell<St> = RefCell::new(St { zoom: 1.0, ..Default::default() }); }

pub(crate) fn is_open() -> bool { on() && ST.with(|s| { let s = s.borrow(); s.open || s.pause98 }) }

/// hud99: the M map (not the pause MAP tab) is open.
pub(crate) fn m_open99() -> bool { on() && ST.with(|s| { let s = s.borrow(); s.open && !s.pause98 }) }

/// hud99: STILWATER_HUD99 (default ON, =0 old): the open M map grabs the mouse so it pans with it (app.rs mouse98 hook
/// only acts while captured); story64 start-marker square + 'name  N m' label hidden while the retail HUD is up
/// (retail hud.lua has no screen-space mission label; the start shows on the radar / map instead).
pub(crate) fn hud99() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| { let v = std::env::var("STILWATER_HUD99").map_or(true, |v| v.trim() != "0"); log::info!("hud99: {}", if v { "on" } else { "off" }); v })
}

/// map98: STILWATER_MAP98 (default ON, =0 = map64 behaviour: pan keys swallowed, no POI icons, no pause MAP tab).
pub(crate) fn map98() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MAP98").map_or(true, |v| v.trim() != "0"))
}

/// map98: keys that pan / zoom the open map. They must reach the app's held-key set (map64 swallowed them in key(), so
/// app.rs never inserted them -> the map could not be moved; USER report s98).
pub(crate) fn pan_key98(code: KeyCode) -> bool {
    map98() && matches!(code, KeyCode::KeyW | KeyCode::KeyA | KeyCode::KeyS | KeyCode::KeyD | KeyCode::KeyQ | KeyCode::KeyE | KeyCode::ArrowUp | KeyCode::ArrowDown | KeyCode::PageUp | KeyCode::PageDown)
}

/// map98: pan / zoom from a held-key set (shared by the M map and the pause MAP tab). `tabs` = Q/E belong to the pause tabs.
fn pan98(s: &mut St, keys: &HashSet<KeyCode>, dt: f32, tabs: bool) {
    let k = |c| keys.contains(&c);
    let ax = (k(KeyCode::KeyD) as i32 - k(KeyCode::KeyA) as i32) as f32;
    let az = (k(KeyCode::KeyS) as i32 - k(KeyCode::KeyW) as i32) as f32;
    let zin = (k(KeyCode::ArrowUp) || k(KeyCode::PageUp) || (!tabs && k(KeyCode::KeyE))) as i32 - (k(KeyCode::ArrowDown) || k(KeyCode::PageDown) || (!tabs && k(KeyCode::KeyQ))) as i32;
    // pan speed: 320 doc px/s on screen (SR1 retail pan value, GUESSED for SR2), zoom x2 per 0.7 s
    let z = s.zoom;
    s.centre += Vec2::new(ax, az) * (320.0 / z) * dt;
    s.centre = s.centre.clamp(Vec2::ZERO, Vec2::splat(MAP_TEX));
    let zmin = VIEW[3] / MAP_TEX;
    if zin != 0 { s.zoom = (z * 2f32.powf(zin as f32 * dt / 0.7)).clamp(zmin, 3.0); }
}

/// map98c: mouse on the open map. `drag` = left button held (pause MAP tab: the menu cursor is free, so only a drag pans
/// and the map follows the hand); otherwise (M map, mouse captured by the game) the view moves with the mouse like the
/// pad stick. Speeds GUESSED (1 screen px = 1 doc px). True = used.
pub(crate) fn mouse98(dx: f32, dy: f32, drag: bool) -> bool {
    if !map98() || !is_open() { return false; }
    ST.with(|s| {
        let mut s = s.borrow_mut();
        let k = if drag { -1.0 } else { 1.0 } / s.zoom.max(1e-3);
        s.centre = (s.centre + Vec2::new(dx, dy) * k).clamp(Vec2::ZERO, Vec2::splat(MAP_TEX));
    });
    true
}

thread_local! { static DRAG98: std::cell::Cell<Option<Vec2>> = const { std::cell::Cell::new(None) }; static SIZE98: std::cell::Cell<(f32, f32)> = const { std::cell::Cell::new((1280.0, 720.0)) }; }
/// map98c: pause MAP tab mouse drag: press (Some(pos)) / release (None) from the frontend; drag_move98 pans. Screen px are
/// turned into doc px by the 1280x720 fit scale.
pub(crate) fn drag98(at: Option<[f32; 2]>) { DRAG98.with(|d| d.set(at.map(Vec2::from))); }
pub(crate) fn drag_move98(x: f32, y: f32) -> bool {
    let (w, h) = SIZE98.with(|c| c.get());
    let Some(last) = DRAG98.with(|d| d.get()) else { return false };
    if !ST.with(|s| s.borrow().pause98) { DRAG98.with(|d| d.set(None)); return false; }
    let (s, _, _) = xf(w, h);
    let d = (Vec2::new(x, y) - last) / s.max(1e-3);
    DRAG98.with(|c| c.set(Some(Vec2::new(x, y))));
    mouse98(d.x, d.y, true)
}

/// map98: mouse wheel on the open map = zoom (one notch = x1.25, GUESSED). True = used.
pub(crate) fn wheel98(steps: f32) -> bool {
    if !map98() || !is_open() { return false; }
    ST.with(|s| { let mut s = s.borrow_mut(); let zmin = VIEW[3] / MAP_TEX; s.zoom = (s.zoom * 1.25f32.powf(steps)).clamp(zmin, 3.0); });
    true
}

/// map98: the SR2 pause menu shows / leaves its MAP tab (called every frame by gamesel56 while an SR2 game runs).
/// Retail SR2 swaps pause menu <-> pause_map (pause_menu.lua pause_menu_swap / pause_map.lua 'pause' event); the map
/// is the same retail pause_map screen as M.
pub(crate) fn set_pause98(on: bool) {
    if !map98() { return; }
    ST.with(|s| {
        let mut s = s.borrow_mut();
        if s.pause98 == on { return; }
        s.pause98 = on;
        s.held98.clear();
        s.dirty = true;
        if on && !s.open { s.centre = map_px(s.player); s.zoom = 1.0; }
        log::info!("map98: pause MAP tab {}", if on { "SHOWN (retail pause_map)" } else { "left" });
    });
}

/// map98: a key while the pause MAP tab is up (gamesel56 paused branch, before the frontend). True = used by the map;
/// Esc / Q / E / Tab stay with the pause menu (resume, tabs).
pub(crate) fn pause_key98(code: KeyCode, pressed: bool) -> bool {
    if !map98() || !ST.with(|s| s.borrow().pause98) { return false; }
    ST.with(|s| {
        let mut s = s.borrow_mut();
        if matches!(code, KeyCode::KeyW | KeyCode::KeyA | KeyCode::KeyS | KeyCode::KeyD | KeyCode::ArrowUp | KeyCode::ArrowDown | KeyCode::PageUp | KeyCode::PageDown) {
            if pressed { s.held98.insert(code); } else { s.held98.remove(&code); }
            return true;
        }
        if !pressed { return false; }
        match code {
            KeyCode::ArrowLeft => { s.filter = (s.filter + FILTERS.len() - 1) % FILTERS.len(); s.dirty = true; log::info!("map98: pause map filter {}", FILTERS[s.filter]); true }
            KeyCode::ArrowRight => { s.filter = (s.filter + 1) % FILTERS.len(); s.dirty = true; log::info!("map98: pause map filter {}", FILTERS[s.filter]); true }
            KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space => { waypoint98(&mut s); true }
            _ => false,
        }
    })
}

fn waypoint98(s: &mut St) {
    let w = map_world(s.centre);
    let p = Vec3::new(w.x, s.player.y, w.y);
    if s.waypoint.is_some_and(|q| (map_px(q) - s.centre).length() * s.zoom < 12.0) { s.waypoint = None; log::info!("map64 sr2: waypoint REMOVED"); }
    else { s.waypoint = Some(p); log::info!("map64 sr2: waypoint SET engine ({:.1},{:.1})", p.x, p.z); }
    s.dirty = true;
}

/// map98: pause MAP tab pan / zoom each frame (gamesel56_ui; the SR2 update is frozen while paused).
pub(crate) fn pause_tick98(dt: f32) {
    if !map98() { return; }
    ST.with(|s| { let mut s = s.borrow_mut(); if !s.pause98 { return; } let keys = s.held98.clone(); pan98(&mut s, &keys, dt, true); });
}

// ------------------------------------------------------------------------------------------------
// map98: map / radar icons from RETAIL city objects (the retail engine fills the pause map + radar from these; the
// icon CHOICE per object is GUESSED from the retail bitmap names in pause_map.lua Find_nearest_items_to_populate).

#[derive(Clone, Debug)]
pub(crate) struct Poi { pub pos: Vec3, pub icon: &'static str, pub cat: &'static str, pub name: String }

/// store trigger action (shops_sr2_city.cts 'Trigger action') -> retail map bitmap. GUESSED mapping (names).
fn store_icon98(action: &str, name: &str) -> Option<&'static str> {
    let n = name.to_ascii_lowercase();
    Some(match action {
        "weapon store" | "melee weapon store" => "map_store_gun",
        "clothing store" => "map_store_clothing_low",
        "jewelry store" => "map_store_jewelry",
        "tattoo parlor" => "map_store_tattoo",
        "music store" => "map_store_music",
        "plastic surgeon" => "map_store_surgeon",
        "car dealership" => "map_store_cardealer_low",
        "forgive and forget" | "forgive & forget" => "map_store_forgive",
        "mechanic" | "rim jobs" => "map_store_mechanic",
        "freckle bitches" | "charred hard burgers" | "company of gyros" | "hot coffee" | "phuc mi phuc yue" | "liquor store" => "map_store_food",
        _ if n.contains("forgive") => "map_store_forgive",
        _ if n.contains("rim") || n.contains("mech") => "map_store_mechanic",
        _ => return None,
    })
}

static POIS: OnceLock<Vec<Poi>> = OnceLock::new();
static POIS_STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// stores + cribs (loaded once on a thread). Mission starts come live from sr2_story64 (they change with progress).
pub(crate) fn pois98() -> &'static [Poi] {
    if !POIS_STARTED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        let _ = std::thread::Builder::new().name("map98 pois".into()).spawn(|| { let _ = POIS.set(load_pois98()); });
    }
    POIS.get().map_or(&[], |v| v.as_slice())
}

fn load_pois98() -> Vec<Poi> {
    let t = std::time::Instant::now();
    let mut out = Vec::new();
    let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { return out };
    let eng = |p: Vec3| Vec3::new(-p.x, p.y, p.z); // retail -> engine (x mirrored)
    let mut kinds: std::collections::BTreeMap<String, usize> = Default::default();
    if let Some(d) = inst.read("shops_sr2_city.cts") && let Ok(c) = sr_cutscene::parse(&d) {
        let navs: std::collections::HashMap<String, Vec3> = c.scene().navpoints.into_iter().filter_map(|p| Some((p.name.to_ascii_lowercase(), p.position?))).collect();
        let mut seen: Vec<(Vec3, &str)> = Vec::new();
        for o in c.objects_named("Trigger") {
            let Some(name) = o.name.clone() else { continue };
            let act = o.field("Trigger action").and_then(|d| d.value.as_text()).unwrap_or("").to_ascii_lowercase();
            *kinds.entry(act.clone()).or_default() += 1;
            let Some(icon) = store_icon98(&act, &name) else { continue };
            let k = name.to_ascii_lowercase();
            let nav = o.field("Start nav").and_then(|d| d.value.as_text()).map(|n| n.to_ascii_lowercase()).unwrap_or_else(|| k.clone());
            let Some(&p) = navs.get(&nav).or_else(|| navs.get(&k)) else { continue };
            // one icon per store: several counters of a store sit within a few m (GUESSED 25 m merge)
            if seen.iter().any(|(q, i)| *i == icon && q.distance(p) < 25.0) { continue; }
            seen.push((p, icon));
            out.push(Poi { pos: eng(p), icon, cat: "stores", name: k });
        }
    }
    if let Some(d) = inst.read("cribs_sr2_city.cts") && let Ok(c) = sr_cutscene::parse(&d) {
        // crib icon object names from cribs.xtbl <CribIcon> (cribs_sr2_city_$SHQ ...), positioned by the cts nav / object of that name
        let names: Vec<String> = inst.read("cribs.xtbl").map(|x| String::from_utf8_lossy(&x).split("<CribIcon>").skip(1).filter_map(|r| r.split("</CribIcon>").next()).map(|n| n.trim().to_ascii_lowercase()).collect()).unwrap_or_default();
        let navs: std::collections::HashMap<String, Vec3> = c.scene().navpoints.into_iter().filter_map(|p| Some((p.name.to_ascii_lowercase(), p.position?))).collect();
        for n in &names {
            if let Some(&p) = navs.get(n) { out.push(Poi { pos: eng(p), icon: "map_other_crib", cat: "cribs", name: n.clone() }); }
            else { log::info!("map98: crib icon {n}: no nav of that name in cribs_sr2_city.cts"); }
        }
    }
    let mut cats: std::collections::BTreeMap<&str, usize> = Default::default();
    for p in &out { *cats.entry(p.icon).or_default() += 1; }
    log::info!("map98: {} map icons from retail city objects {cats:?} ({} ms); store trigger actions {kinds:?}", out.len(), t.elapsed().as_millis());
    out
}

/// mission start icon by retail team (sr2_city_missions.xtbl <Team>), GUESSED from the bitmap names map_start_mission_*.
fn mission_icon98(team: &str) -> &'static str {
    let t = team.to_ascii_lowercase();
    if t.contains("ronin") { "map_start_mission_rn" } else if t.contains("brother") { "map_start_mission_bh" } else if t.contains("samedi") { "map_start_mission_ss" } else if t.contains("ultor") { "map_start_mission_ul" } else { "map_start_mission_3ss" }
}

/// every icon shown now (stores, cribs, available mission starts) with its filter category.
pub(crate) fn icons98() -> Vec<Poi> {
    let mut v: Vec<Poi> = pois98().to_vec();
    for m in crate::sr2_story64::available64() { if let Some(p) = m.pos { v.push(Poi { pos: Vec3::new(-p.x, p.y, p.z), icon: mission_icon98(&m.team), cat: "missions", name: m.id.clone() }); } }
    v
}

/// all icon bitmaps (preloaded with the HUD textures before the upload).
pub(crate) const ICONS98: [&str; 16] = ["map_store_food", "map_store_clothing_low", "map_store_cardealer_low", "map_store_music", "map_store_mechanic", "map_store_jewelry", "map_store_tattoo", "map_store_gun", "map_store_forgive", "map_store_surgeon",
    "map_other_crib", "map_start_mission_3ss", "map_start_mission_bh", "map_start_mission_rn", "map_start_mission_ss", "map_start_mission_ul"];

fn quad98(ui: &mut crate::sr2_vint::Ui, name: &str, x: f32, y: f32, k: f32) -> Option<sr_ui::UiQuad> {
    let img = ui.image(name)?;
    let (bw, bh) = (img.rect[2] * k, img.rect[3] * k);
    let uv = [img.rect[0] / img.atlas[0], img.rect[1] / img.atlas[1], (img.rect[0] + img.rect[2]) / img.atlas[0], (img.rect[1] + img.rect[3]) / img.atlas[1]];
    Some(sr_ui::UiQuad { texture: Some(img.tex.clone()), uv: sr_ui::rect_uv(uv), ..sr_ui::UiQuad::solid(x - bw * 0.5, y - bh * 0.5, bw, bh, [1.0; 4]) })
}

/// map98: radar icons (stores / cribs / mission starts inside the radar disc; retail SR2 minimap shows nearby
/// store + mission icons; size 0.6 of the bitmap and no rim clamp are GUESSED).
pub(crate) fn radar_pois98(ui: &mut crate::sr2_vint::Ui, out: &mut Vec<sr_ui::UiQuad>, to_v: &dyn Fn(Vec3) -> Vec2, cx: f32, cy: f32, r: f32, s: f32) {
    if !on() || !map98() { return; }
    let all = icons98();
    let (mut n, mut near, mut noimg) = (0, f32::MAX, 0);
    for p in &all {
        let v = to_v(p.pos);
        near = near.min(v.length());
        if v.length() > 0.88 { continue; }
        if let Some(q) = quad98(ui, p.icon, cx + v.x * r, cy + v.y * r, s * 0.6) { out.push(q); n += 1; } else { noimg += 1; }
    }
    // map98c: why the radar showed no icon (12462): log what it sees every ~4 s
    static T: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    let mut t = T.lock().unwrap_or_else(|e| e.into_inner());
    if t.is_none_or(|t| t.elapsed().as_secs_f32() > 4.0) { *t = Some(std::time::Instant::now()); log::info!("map98c radar icons: {} known, {n} drawn, {noimg} no image, nearest {near:.2} radar radii; missions {:?}", all.len(), all.iter().filter(|p| p.cat == "missions").map(|p| (p.name.as_str(), p.icon, p.pos.x as i32, p.pos.z as i32)).collect::<Vec<_>>()); }
}


/// Key press from sr2_map::key. True = used (map open, or M opened it).
pub(crate) fn key(code: KeyCode) -> bool {
    if !on() { return false; }
    ST.with(|s| {
        let mut s = s.borrow_mut();
        if !s.open {
            if code != KeyCode::KeyM { return false; }
            s.open = true;
            s.centre = map_px(s.player);
            s.zoom = 1.0;
            s.dirty = true;
            log::info!("map64 sr2: pause map OPEN at map px ({:.0},{:.0})", s.centre.x, s.centre.y);
            return true;
        }
        match code {
            KeyCode::KeyM | KeyCode::Escape => { s.open = false; s.dirty = true; log::info!("map64 sr2: pause map CLOSED"); }
            KeyCode::ArrowLeft => { s.filter = (s.filter + FILTERS.len() - 1) % FILTERS.len(); s.dirty = true; log::info!("map64 sr2: filter {}", FILTERS[s.filter]); }
            KeyCode::ArrowRight => { s.filter = (s.filter + 1) % FILTERS.len(); s.dirty = true; log::info!("map64 sr2: filter {}", FILTERS[s.filter]); }
            KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space => {
                let w = map_world(s.centre);
                let p = Vec3::new(w.x, s.player.y, w.y);
                // retail: A on the waypoint removes it (same as SR1); 'near' = 12 map px at the current zoom (GUESSED)
                if s.waypoint.is_some_and(|q| (map_px(q) - s.centre).length() * s.zoom < 12.0) { s.waypoint = None; log::info!("map64 sr2: waypoint REMOVED"); }
                else { s.waypoint = Some(p); log::info!("map64 sr2: waypoint SET engine ({:.1},{:.1})", p.x, p.z); }
                s.dirty = true;
            }
            _ => return true, // map is modal: swallow everything else
        }
        true
    })
}

/// Each SR2 frame from sr2_map::update: while the map is open the held keys drive pan/zoom and the game gets none.
/// Returns true when the map is open (caller hands the game an empty key set).
pub(crate) fn held(keys: &HashSet<KeyCode>, dt: f32) -> bool {
    if !is_open() { return false; }
    ST.with(|s| {
        let mut s = s.borrow_mut();
        if s.pause98 { return; } // map98: paused -> pause_tick98
        pan98(&mut s, keys, dt, false);
        s.held = keys.clone();
    });
    true
}

/// GPS: called by Hud60::frame with the player and the mission blips (engine space). Route = waypoint, else the
/// nearest mission marker (retail SR2 routes to the objective blip; GUESSED nearest).
pub(crate) fn gps_frame(player: Vec3, cam_fwd: Vec3, blips: &[(Vec3, bool)]) {
    if !on() { return; }
    let g = roads();
    ST.with(|s| {
        let mut s = s.borrow_mut();
        s.player = player;
        s.heading = cam_fwd.x.atan2(-cam_fwd.z); // UiQuad rotation: clockwise from up, screen y = +z
        if s.waypoint.is_some_and(|w| Vec2::new(w.x - player.x, w.z - player.z).length() < 15.0) { s.waypoint = None; log::info!("map64 sr2: waypoint reached"); }
        let mission = blips.iter().map(|b| b.0).min_by(|a, b| a.distance(player).total_cmp(&b.distance(player)));
        let target = s.waypoint.or(mission);
        if target.map(|t| t.round()) != s.target.map(|t| t.round()) { s.target = target; if let Some(t) = target { log::info!("map64 sr2: GPS target ({:.1},{:.1}) {}", t.x, t.z, if s.waypoint.is_some() { "waypoint" } else { "mission" }); } }
        let mission_flag = s.waypoint.is_none();
        let _ = mission_flag;
        let n0 = s.gps.dots.len();
        s.gps.update(g.as_deref(), player, target.map(|t| (t, false)));
        if s.gps.dots.len() != n0 { log::info!("map64 sr2: GPS route {} dots (graph {}) from ({:.0},{:.0})", s.gps.dots.len(), g.is_some(), player.x, player.z); }
    });
}

/// Route dots (engine space) for the radar.
/// trainer184 QA: set the waypoint like the map does.
pub(crate) fn qa_waypoint184(p: Vec3) { ST.with(|s| { let mut s = s.borrow_mut(); s.waypoint = Some(p); s.dirty = true; }); }
pub(crate) fn route() -> Arc<[Vec3]> { ST.with(|s| s.borrow().gps.dots.clone()) }

/// Radar: route dots inside the disc. `to_v` maps engine pos -> radar unit vector (len 1 = rim).
pub(crate) fn radar_route(out: &mut Vec<sr_ui::UiQuad>, to_v: &dyn Fn(Vec3) -> Vec2, cx: f32, cy: f32, r: f32, s: f32) {
    if !on() { return; }
    let dots = route();
    let mut last: Option<Vec2> = None;
    for p in dots.iter() {
        let v = to_v(*p);
        if v.length() > 0.93 { last = None; continue; }
        let q = Vec2::new(cx + v.x * r, cy + v.y * r);
        if last.is_some_and(|l| l.distance(q) < 6.0 * s) { continue; }
        last = Some(q);
        let d = 4.5 * s;
        out.push(sr_ui::UiQuad { mask: sr_ui::UiMask::Circle, ..sr_ui::UiQuad::solid(q.x - d * 0.5, q.y - d * 0.5, d, d, ROUTE) });
    }
}

/// Doc-space -> window transform (same as sr2_vint render: 1280x720 letterboxed).
fn xf(w: f32, h: f32) -> (f32, f32, f32) { let s = (w / 1280.0).min(h / 720.0); (s, (w - 1280.0 * s) * 0.5, (h - 720.0 * s) * 0.5) }

/// Pause map draw, from Hud60::draw (before the vint docs render). `ui` = the HUD host's Ui (images + pause_map doc).
pub(crate) fn draw(ui: &mut crate::sr2_vint::Ui, out: &mut Vec<sr_ui::UiQuad>, w: f32, h: f32, blips: &[(Vec3, bool)]) {
    use crate::sr2_vint::PV;
    let open = is_open();
    ST.with(|st| {
        let mut st = st.borrow_mut();
        // doc objects (no Lua): load once, show/hide with the map
        if open && st.doc == 0 {
            st.doc = ui.load_doc_objects("pause_map").unwrap_or(0);
            log::info!("map64 sr2: pause_map doc objects {}", st.doc);
            st.dirty = true;
            // map64: no Lua drives this doc -> its anims (map_open/map_close/highlight) must not run on their own
            // (they slid the frame off screen one frame after the open, job 7385 s2a_13), bitmaps whose image is
            // not in the PC pegs are hidden instead of drawn as white boxes.
            if st.doc != 0 {
                let root = ui.docs.get(st.doc as usize - 1).map_or(0, |d| d.root);
                let mut all = Vec::new();
                let mut stack = vec![root];
                while let Some(h) = stack.pop() { if let Some(o) = ui.obj(h) { all.push(h); stack.extend(o.children.iter().copied()); } }
                let (mut anims, mut missing) = (0, Vec::new());
                for h in all {
                    let Some(o) = ui.obj(h).cloned() else { continue };
                    if matches!(o.kind, crate::sr2_vint::Kind::Anim | crate::sr2_vint::Kind::Tween) { ui.destroy(h); anims += 1; continue; }
                    if let Some(PV::S(img)) = o.props.get(&crate::sr2_vint::p::IMAGE) && ui.image(img).is_none() { ui.set_prop(h, "visible", PV::B(false)); missing.push(img.clone()); }
                }
                let info = ui.find("info", 0, st.doc); ui.set_prop(info, "visible", PV::B(false));
                log::info!("map64 sr2: pause_map doc: {anims} anim objects removed, images missing (hidden) {missing:?}");
            }
        }
        if st.dirty && st.doc != 0 {
            st.dirty = false;
            ui.set_doc_visible("pause_map", open);
            ui.set_doc_visible("hud", !open);
            ui.set_doc_visible("hud_msg", !open);
            let f = |ui: &crate::sr2_vint::Ui, n: &str| ui.find(n, 0, st.doc);
            // cursor at the viewport centre (map clip space), info box hidden
            let c = f(ui, "cursor"); ui.set_prop(c, "anchor", PV::V2([VIEW[2] * 0.5, VIEW[3] * 0.5]));
            let filt_tag = format!("PAUSE_MAP_FILTER_{}", FILTERS[st.filter].to_ascii_uppercase());
            let has = ui.strings.contains_key(&crate::sr2_vint::vcrc(&filt_tag));
            let ft = f(ui, "filter_text"); ui.set_prop(ft, "text_tag", PV::S(if has { filt_tag } else { FILTERS[st.filter].to_ascii_uppercase() }));
            for (i, n) in FILTERS.iter().enumerate() {
                let o = f(ui, n);
                // selected filter white, others the doc grey (GUESSED: retail Lua highlight colour)
                ui.set_prop(o, "tint", PV::V3(if i == st.filter { [1.0, 1.0, 1.0] } else { [0.631, 0.655, 0.678] }));
            }
            let sel = f(ui, "select_text"); ui.set_prop(sel, "text_tag", PV::S(if st.waypoint.is_some() { "REMOVE WAYPOINT".into() } else { "SET WAYPOINT".into() }));
            // header: SR2 district/hood names are not parsed yet (GUESSED placeholder = the city name)
            let d = f(ui, "district_text"); ui.set_prop(d, "text_tag", PV::S("Stilwater".into()));
            let hd = f(ui, "hood_text"); ui.set_prop(hd, "text_tag", PV::S(String::new()));
        }
        if !open { return; }
        SIZE98.with(|c| c.set((w, h))); // map98c: drag scale
        let (s, ox, oy) = xf(w, h);
        let sx = |x: f32| ox + x * s;
        let sy = |y: f32| oy + y * s;
        // dim the game (retail pause map sits over a darkened frozen frame; 0.65 = the doc's bg_header alpha, GUESSED)
        out.push(sr_ui::UiQuad::solid(0.0, 0.0, w, h, [0.0, 0.0, 0.0, 0.65]));
        let (vx, vy, vw, vh) = (VIEW[0], VIEW[1], VIEW[2], VIEW[3]);
        out.push(sr_ui::UiQuad::solid(sx(vx), sy(vy), vw * s, vh * s, [0.0, 0.0, 0.0, 1.0]));
        let z = st.zoom;
        // map px shown: centre +- half view / zoom; clamp to the texture and shrink the screen rect to match
        let (mut u0, mut v0) = (st.centre.x - vw * 0.5 / z, st.centre.y - vh * 0.5 / z);
        let (mut u1, mut v1) = (st.centre.x + vw * 0.5 / z, st.centre.y + vh * 0.5 / z);
        let to_doc = |m: Vec2| Vec2::new(vx + vw * 0.5 + (m.x - st.centre.x) * z, vy + vh * 0.5 + (m.y - st.centre.y) * z);
        u0 = u0.max(0.0); v0 = v0.max(0.0); u1 = u1.min(MAP_TEX); v1 = v1.min(MAP_TEX);
        if let Some(img) = ui.image("ui_map_world_city") && u1 > u0 && v1 > v0 {
            let a = to_doc(Vec2::new(u0, v0));
            let b = to_doc(Vec2::new(u1, v1));
            let uv = [u0 / MAP_TEX, v0 / MAP_TEX, u1 / MAP_TEX, v1 / MAP_TEX];
            out.push(sr_ui::UiQuad { texture: Some(img.tex.clone()), uv: sr_ui::rect_uv(uv), ..sr_ui::UiQuad::solid(sx(a.x), sy(a.y), (b.x - a.x) * s, (b.y - a.y) * s, [1.0; 4]) });
        }
        let inside = |d: Vec2| d.x >= vx && d.y >= vy && d.x <= vx + vw && d.y <= vy + vh;
        // route
        let mut last: Option<Vec2> = None;
        for p in st.gps.dots.iter() {
            let d = to_doc(map_px(*p));
            if !inside(d) { last = None; continue; }
            if last.is_some_and(|l| l.distance(d) < 7.0) { continue; }
            last = Some(d);
            let r = 5.0 * s;
            out.push(sr_ui::UiQuad { mask: sr_ui::UiMask::Circle, ..sr_ui::UiQuad::solid(sx(d.x) - r * 0.5, sy(d.y) - r * 0.5, r, r, ROUTE) });
        }
        let icon = |ui: &mut crate::sr2_vint::Ui, out: &mut Vec<sr_ui::UiQuad>, names: &[&str], d: Vec2, k: f32, rot: f32| -> bool {
            if !inside(d) { return true; }
            for n in names {
                if let Some(img) = ui.image(n) {
                    let (bw, bh) = (img.rect[2] * s * k, img.rect[3] * s * k);
                    let uv = [img.rect[0] / img.atlas[0], img.rect[1] / img.atlas[1], (img.rect[0] + img.rect[2]) / img.atlas[0], (img.rect[1] + img.rect[3]) / img.atlas[1]];
                    out.push(sr_ui::UiQuad { texture: Some(img.tex.clone()), uv: sr_ui::rect_uv(uv), ..sr_ui::UiQuad::solid(sx(d.x) - bw * 0.5, sy(d.y) - bh * 0.5, bw, bh, [1.0; 4]) }.rotated(rot));
                    return true;
                }
            }
            false
        };
        // map98: retail city icons (stores / cribs / mission starts) by filter; icons scale a little with zoom (GUESSED)
        if map98() {
            let f = FILTERS[st.filter];
            let k = (0.75 + 0.25 * z).clamp(0.75, 1.25);
            for p in icons98() {
                if !(f == "all" || f == p.cat) { continue; }
                let d = to_doc(map_px(p.pos));
                // map98c: only between the doc's translucent header (68 doc px) and footer (41 doc px) bars, 10 px in from the
                // edges (measured on 12462 a_06; icons under the bars / over the frame looked broken - retail clip GUESSED)
                if !(d.x >= vx + 10.0 && d.x <= vx + vw - 10.0 && d.y >= vy + 78.0 && d.y <= vy + vh - 51.0) { continue; }
                if let Some(q) = quad98(ui, p.icon, sx(d.x), sy(d.y), s * k) { out.push(q); }
            }
        }
        // mission blips (filter none hides them; missions / all show)
        if matches!(FILTERS[st.filter], "all" | "missions") {
            for (p, kill) in blips { icon(ui, out, if *kill { &["map_act_kill"] } else { &["map_act_location"] }, to_doc(map_px(*p)), 1.0, 0.0); }
        }
        let n_wp = out.len(); // map98c: the waypoint tint below must only touch a quad the waypoint pushed
        if let Some(wp) = st.waypoint {
            let d = to_doc(map_px(wp));
            if !icon(ui, out, &["map_other_waypoint", "map_waypoint", "ui_hud_map_waypoint"], d, 1.0, 0.0) && inside(d) {
                // (the found icon is a white disc meant to be tinted: re-tint the last quad)
                let r = 12.0 * s;
                out.push(sr_ui::UiQuad { mask: sr_ui::UiMask::Circle, ..sr_ui::UiQuad::solid(sx(d.x) - r * 0.5, sy(d.y) - r * 0.5, r, r, ROUTE) });
            }
        }
        if st.waypoint.is_some() && (!map98() || out.len() > n_wp) && let Some(q) = out.last_mut() && q.texture.is_some() && q.colour == [1.0; 4] { q.colour = ROUTE; } // map64: waypoint disc tint (GUESSED colour)
        let pl = to_doc(map_px(st.player));
        icon(ui, out, &["map_blip_player1_ico"], pl, 1.0, st.heading);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// map98: dump the retail city object files (stores / cribs / mission starts / hitman) and probe the map_* icon bitmaps.
    #[test]
    #[ignore]
    fn map98_dump() {
        let dir = std::path::PathBuf::from("../../../_engine_scratch/s98/map98");
        let _ = std::fs::create_dir_all(&dir);
        let inst = Arc::new(sr_formats::sr2_tables::Sr2Install::find_default().expect("sr2 install"));
        for f in ["shops_sr2_city.cts", "cribs_sr2_city.cts", "mission_start_sr2_city.cts", "hitman_sr2_city.cts", "sr2_city.cts", "sr2_city_activities.xtbl", "cribs.xtbl", "pause_map.lua", "hud.lua", "pause_menu.lua", "bitmap_sheets.xtbl", "pause_menu.vint_doc", "cellphone.lua", "Controls_text.xtbl", "activity_types.xtbl"] {
            if let Some(b) = inst.read(f) { let _ = std::fs::write(dir.join(f), &b); println!("map98 wrote {f} {} bytes", b.len()); } else { println!("map98 MISSING {f}"); }
        }
        let host = crate::sr2_vint::VintHost::new(inst.clone()).expect("vint");
        let _ = host.load("pause_map");
        let mut u = host.ui.borrow_mut();
        for n in ["map_store_food", "map_store_clothing_low", "map_store_clothing_high", "map_store_cardealer_low", "map_store_music", "map_store_mechanic", "map_store_jewelry", "map_store_tattoo", "map_store_gun", "map_store_forgive", "map_store_surgeon", "map_store_liquor", "map_store_melee",
            "map_other_crib", "map_other_crib_purchase", "map_other_waypoint", "map_other_train", "map_other_hidden_mission", "map_start_mission_3ss", "map_start_mission_bh", "map_start_mission_rn", "map_start_mission_ss", "map_start_mission_ul",
            "map_act_location", "map_act_kill", "map_blip_player1_ico", "ui_menu_gps_cursor", "ui_menu_cell_xl_n", "ui_menu_cell_xl_s", "ui_menu_cell_xl_e", "ui_menu_cell_xl_w", "ui_map_world_city"] {
            match u.image(n) { Some(i) => println!("map98 img {n}: rect {:?} atlas {:?}", i.rect, i.atlas), None => println!("map98 img {n}: MISSING") }
        }
    }

    /// sr2map64: dump retail data: lane stats + plot over the map, pause_map vint tree.
    #[test]
    #[ignore]
    fn sr2map64_dump() {
        let _ = env_logger::builder().is_test(true).filter_level(log::LevelFilter::Info).try_init();
        let dir = std::path::PathBuf::from("../../_engine_scratch/s64/sr2map64");
        let _ = std::fs::create_dir_all(&dir);
        let inst = Arc::new(sr_formats::sr2_tables::Sr2Install::find_default().expect("sr2 install"));
        let d = inst.read("sr2_city.city_pc").expect("city_pc");
        let _ = std::fs::write(dir.join("sr2_city.city_pc"), &d);
        let base = 0x13ac4usize;
        for i in 0..40 { println!("sr2map64 dir {i}: count {} off {:#x}", u32_at(&d, base + i * 8).unwrap(), u32_at(&d, base + i * 8 + 4).unwrap()); }
        let lanes = parse_lanes(&d).expect("lanes");
        let mut hist: std::collections::BTreeMap<u32, usize> = Default::default();
        for l in &lanes { *hist.entry(l.flags).or_default() += 1; }
        println!("sr2map64 lanes {} flags {hist:?}", lanes.len());
        let g = build_graph(&lanes);
        let dead = (0..g.nodes.len()).filter(|&n| !g.edges.iter().any(|e| e.from == n)).count();
        println!("sr2map64 graph nodes {} edges {} dead-end nodes {dead}", g.nodes.len(), g.edges.len());
        // plot: map 1024 + lanes (gps lanes green, others red)
        let host = crate::sr2_vint::VintHost::new(inst.clone()).expect("vint");
        {
            let mut u = host.ui.borrow_mut();
            let _ = u.image("ui_map_world_city");
            if let Some(t) = u.tex.get("ui_map_world_city") {
                let (w, k) = (t.w as usize, 2usize);
                let ow = w / k;
                let mut o = vec![0u8; ow * ow * 4];
                for y in 0..ow { for x in 0..ow { let s = ((y * k) * w + x * k) * 4; o[(y * ow + x) * 4..][..4].copy_from_slice(&t.rgba[s..s + 4]); o[(y * ow + x) * 4 + 3] = 255; } }
                for l in &lanes { for p in &l.pts { let m = map_px(*p) / k as f32; let (x, y) = (m.x as i64, m.y as i64); if x >= 0 && y >= 0 && (x as usize) < ow && (y as usize) < ow { let i = (y as usize * ow + x as usize) * 4; o[i..i + 3].copy_from_slice(if gps_lane(l.flags) { &[0, 255, 0] } else { &[255, 0, 0] }); } } }
                let _ = sr_render::save_png(&dir.join("lanes_on_map.png"), ow as u32, ow as u32, &o);
            }
        }
        // pause_map doc tree (right after load = before any tween end event, then after 60 frames)
        use crate::sr2_vint::p;
        fn walk(u: &crate::sr2_vint::Ui, h: u32, d: usize, out: &mut String) {
            let Some(o) = u.obj(h) else { return };
            let g = |k: u32| o.props.get(&k).map(|v| format!("{v:?}")).unwrap_or_default();
            out.push_str(&format!("{}{} [{:?}] vis={} img={} anc={} off={} sc={} a={} tint={} dep={} src={} txt={} ts={} ao={} clip={}\n", "  ".repeat(d), o.name, o.kind, g(p::VISIBLE), g(p::IMAGE), g(p::ANCHOR), g(p::OFFSET), g(p::SCALE), g(p::ALPHA), g(p::TINT), g(p::DEPTH), g(p::SOURCE_SE), g(p::TEXT_TAG), g(p::TEXT_SCALE), g(p::AUTO_OFFSET), g(p::CLIP_SIZE)));
            for &c in &o.children { walk(u, c, d + 1, out); }
        }
        let dump = |host: &crate::sr2_vint::VintHost, file: &str| {
            let u = host.ui.borrow();
            let mut out = String::new();
            for dc in u.docs.iter() { out.push_str(&format!("DOC {} alive {}\n", dc.name, dc.alive)); walk(&u, dc.root, 1, &mut out); }
            let _ = std::fs::write(dir.join(file), &out);
            println!("sr2map64 {file}: {} lines", out.lines().count());
        };
        for f in ["pause_map.lua", "pause_map.vint_doc", "hud.lua", "vint_lib.lua"] { if let Some(b) = inst.read(f) { let _ = std::fs::write(dir.join(f), &b); println!("sr2map64 wrote {f} {} bytes", b.len()); } } // map64: retail sources for reading
        let doc = host.load("pause_map");
        println!("sr2map64 pause_map doc {doc}");
        dump(&host, "pause_map_tree0.txt");
        for i in 0..60 { host.frame(1.0 / 60.0); if host.ui.borrow().doc_find("pause_map") == 0 { println!("sr2map64 pause_map doc gone after frame {i}"); break; } }
        dump(&host, "pause_map_tree.txt");
        println!("sr2map64 stubs {:?}", host.host.stubbed());
        for e in host.host.errors().iter().take(20) { println!("sr2map64 ERR {e}"); }
    }
}
