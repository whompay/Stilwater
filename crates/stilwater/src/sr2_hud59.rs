// SPDX-License-Identifier: Apache-2.0
//! sr2ui59: the retail SR2 HUD in SR2 mode: hud.vint_doc (+ hud.lua, hud_gsi.lua, hud_mayhem.lua, ...) and
//! hud_msg.vint_doc (help text + cutscene subtitles) run on the vint runtime. The game feeds the retail data
//! items (sr2_local_player_status, _status_infrequent, _weapons, _respect) and the hud_messages data group.
//! Switch: STILWATER_SR2HUD59=0 = old text overlays.
//!
//! VERIFIED: data item element order (hud.lua comments + vint_dataitem_get unpacking), region numbers
//! (hud_msg.lua "has to match hud_message.h"). GUESSED: the minimap (sr2_map object) is not drawn yet
//! (black disc), sprint % from the run state.

use crate::sr2_vint::{DV, VintHost};
use std::sync::Arc;

pub(crate) fn on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(on_raw146); } on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn on_raw146() -> bool { std::env::var("STILWATER_SR2HUD59").map_or(true, |v| v.trim() != "0") }
/// sr2hud60: HUD polish + in-game hook, default ON (verified front12 6907). STILWATER_SR2HUD60=0 = old debug overlays.
pub(crate) fn on60() -> bool { std::env::var("STILWATER_SR2HUD60").map_or(true, |v| v.trim() != "0") }

const REGION_HELP: f64 = 1.0;
const REGION_SUBTITLES: f64 = 3.0;

/// What the HUD shows this frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct HudIn {
    pub health_pct: f32,
    pub sprint_pct: f32,
    pub sprinting: bool,
    pub cash: i64,
    /// show the gameplay HUD (false in cutscenes / creator)
    pub show: bool,
    pub help: Option<String>,
    pub subtitle: Option<String>,
    /// door65: action prompt (help region, own slot)
    pub prompt: Option<String>,
}

pub(crate) struct Hud59 {
    pub vint: VintHost,
    help: Option<(String, u32)>,
    sub: Option<(String, u32)>,
    prompt65: Option<(String, u32)>, // door65
    last_show: Option<bool>,
    noto67: Option<(u32, f32)>, // esc67: (sr2_notoriety police row handle, last level sent)
}

thread_local! { static POLICE67: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) }; } // esc67
thread_local! { static GANG103: std::cell::RefCell<Vec<(&'static str, u32, f32)>> = const { std::cell::RefCell::new(Vec::new()) }; } // mis103: gang sr2_notoriety rows (team, handle, last level)
thread_local! { static RETY77: std::cell::Cell<Option<f64>> = const { std::cell::Cell::new(None) }; } // gun77 HUD77: doc reticule anchor y
/// aim81: the retail hud doc's reticule anchor y (720-high doc space; 292 VERIFIED log 10101), None = hud doc not loaded.
pub(crate) fn rety81() -> Option<f64> { RETY77.with(|c| c.get()) }

impl Hud59 {
    pub(crate) fn open() -> Option<Hud59> {
        let inst = Arc::new(sr_formats::sr2_tables::Sr2Install::find_default()?);
        let vint = VintHost::new(inst).map_err(|e| log::warn!("sr2ui59 hud: {e:#}")).ok()?;
        let a = vint.load("hud");
        let b = vint.load("hud_msg");
        log::info!("sr2ui59 hud: hud doc {a}, hud_msg doc {b}, stubs {:?}", vint.host.stubbed());
        if a == 0 && b == 0 { return None; }
        // gun77 HUD77: the doc's reticule anchor y BEFORE the first weapon item (its last value moves the reticule to that y)
        let ry77 = { let u = vint.ui.borrow(); let h = u.find("reticules", 0, 0); u.obj(h).and_then(|o| match o.props.get(&crate::sr2_vint::vcrc("anchor")) { Some(crate::sr2_vint::PV::V2(a)) => Some(a[1] as f64), _ => None }) };
        log::info!("gun77 hud: reticules anchor y {ry77:?}");
        RETY77.with(|c| c.set(ry77));
        if let Some(v) = ry77.and_then(crate::sr2_weap75::hud_item77) { vint.set_item("sr2_local_player_weapons", v); } else {
        // static items once: fists, no respect gained yet, nobody's turf
        vint.set_item("sr2_local_player_weapons", vec![DV::S("ui_hud_inv_w_fist".into()), DV::N(-1.0), DV::N(0.0), DV::B(true), DV::B(false), DV::B(true), DV::B(true), DV::B(false), DV::B(true), DV::B(false), DV::S(String::new()), DV::S("WPNCAT_MELEE".into()), DV::N(0.0), DV::N(0.0), DV::N(0.0), DV::N(0.0)]); }
        vint.set_item("sr2_local_player_respect", vec![DV::N(0.0), DV::N(100.0), DV::N(0.0)]);
        if on60() {
            // sr2hud60: mask=true bitmaps are stencil masks (reticule ring masks = the stray black box at the top
            // centre); bg_map = the black minimap mask disc, replaced by the radar map (Hud60::radar).
            {
                let mut u = vint.ui.borrow_mut();
                let mk = crate::sr2_vint::vcrc("mask");
                let hide: Vec<u32> = u.objs.iter().enumerate().filter(|(_, o)| o.alive && (o.props.get(&mk).is_some_and(|v| matches!(v, crate::sr2_vint::PV::B(true))) || o.name == "bg_map")).map(|(i, _)| i as u32).collect();
                for i in hide { u.set_prop(i, "visible", crate::sr2_vint::PV::B(false)); }
            }
            // sr2hud60: retail game inserts one sr2_notoriety row per team (team_name, noto_level, noto_icon); level 0 ->
            // hud_noto_change hides the icons + meter arcs (else the doc's full yellow half rings show). Team list = the
            // Hud_noto_data tables in hud.lua (VERIFIED names); that the game inserts all of them at 0 is GUESSED.
            GANG103.with(|v| v.borrow_mut().clear()); // mis103
            for t in ["police", "ultor", "brotherhood", "ronin", "samedi"] { let h = vint.group_insert("sr2_notoriety", vec![DV::S(t.into()), DV::N(0.0), DV::S(String::new())]); if t == "police" { POLICE67.with(|c| c.set(Some(h))); } else if let Some(g) = crate::sr2_mis103::TEAMS.iter().find(|g| **g == t) { GANG103.with(|v| v.borrow_mut().push((*g, h, 0.0))); } /* mis103 */ } // esc67: keep the police row
            // sr2hud60: no homies: (slot, head_img_name, hlth_pct, revive_time, slot_visible) per hud_player_followers_change
            let rows86: Vec<u32> = (1..=3).map(|slot| vint.group_insert("sr2_local_player_followers", vec![DV::N(slot as f64), DV::Nil, DV::N(0.0), DV::N(0.0), DV::B(false)])).collect();
            crate::sr2_buddy86::rows86(rows86); // buddy86d: party members fill these rows (retail head + health arc)
        }
        let noto67 = POLICE67.with(|c| c.take()).map(|h| (h, 0.0)); // esc67
        Some(Hud59 { vint, help: None, sub: None, prompt65: None, last_show: None, noto67 })
    }

    fn msg(&mut self, which: u8, text: Option<&str>) {
        let wrapped83 = if which == 1 { text.map(|t| crate::sr2_cutscene::wrap_sub83(&mut self.vint.ui.borrow_mut(), t)) } else { None }; // cut83: retail subtitles.cpp pre-wraps
        let text = if which == 1 { wrapped83.as_deref() } else { text }; // cut83
        let (slot, region) = match which { 0 => (&mut self.help, REGION_HELP), 2 => (&mut self.prompt65, REGION_HELP), _ => (&mut self.sub, REGION_SUBTITLES) }; // door65: 2 = prompt
        match (slot.as_ref(), text) {
            (Some((t, _)), Some(n)) if t == n => {}
            (cur, new) => {
                if which == 0 && (cur.is_some() || new.is_some()) { log::info!("obj102 hud: help region {:?} -> {:?}", cur.map(|c| c.0.as_str()), new); } // obj102: when the help text really reaches the HUD
                if let Some((_, h)) = cur { let h = *h; *slot = None; self.vint.group_remove(h); }
                if let Some(n) = new.filter(|n| !n.trim().is_empty()) {
                    // region_index, priority, text, fade_time, audio_type, audio_id
                    let h = self.vint.group_insert("hud_messages", vec![DV::N(region), DV::N(1.0), DV::S(n.to_string()), DV::N(0.0), DV::N(0.0), DV::N(-1.0)]);
                    let slot = match which { 0 => &mut self.help, 2 => &mut self.prompt65, _ => &mut self.sub }; // door65
                    *slot = Some((n.to_string(), h));
                }
            }
        }
    }

    pub(crate) fn frame(&mut self, dt: f32, st: &HudIn) {
        if self.last_show != Some(st.show) {
            self.vint.ui.borrow_mut().set_doc_visible("hud", st.show);
            self.last_show = Some(st.show);
        }
        if st.show {
            // sprint_enabled, health_pct, sprint_pct, is_sprinting, orientation
            self.vint.set_item("sr2_local_player_status", vec![DV::B(true), DV::N(st.health_pct.clamp(0.0, 1.0) as f64), DV::N(st.sprint_pct.clamp(0.0, 1.0) as f64), DV::B(st.sprinting), DV::N(0.0)]);
            // cash, max_followers, inventory_disabled, vehicle_logo, radio_station, cruise_control_active
            self.vint.set_item("sr2_local_player_status_infrequent", vec![DV::N(st.cash as f64), DV::N(0.0), DV::B(false), DV::Nil, crate::sr2_radio181::hud181().map_or(DV::Nil, DV::S) /* radio181 */, DV::B(false)]);
        }
        if st.show { // gun77 HUD77: held gun -> retail weapon icon / ammo / reticule (sr2_weap75::hud_item77)
            let ry = RETY77.with(|c| c.get());
            if let Some(ry) = ry && let Some(v) = crate::sr2_weap75::hud_item77(ry) { self.vint.set_item("sr2_local_player_weapons", v); }
        }
        crate::sr2_wheel82::frame82(&self.vint, st.show); // wheel82: retail radial weapon menu (Q)
        self.msg(0, st.help.as_deref());
        self.msg(1, st.subtitle.as_deref());
        self.msg(2, st.prompt.as_deref()); // door65
        // esc67: police notoriety meter (retail hud_noto_change: floor = stars, fraction = meter arc)
        if let (Some((h, last)), Some(l)) = (self.noto67, crate::sr2_esc67::hud_police()) && (l - last).abs() > 0.004 {
            self.vint.group_update(h, vec![DV::S("police".into()), DV::N(l as f64), DV::S(String::new())]);
            if l.floor() != last.floor() { log::info!("esc67 hud: police notoriety {last:.2} -> {l:.2}"); }
            self.noto67 = Some((h, l));
        }
        // mis103: gang notoriety rows (retail hud.lua Hud_noto_data.gangs brotherhood/ronin/samedi; ultor in the police group)
        if let Some(rows) = crate::sr2_mis103::hud103() {
            GANG103.with(|v| for (team, h, last) in v.borrow_mut().iter_mut() {
                let Some(&(_, l)) = rows.iter().find(|r| r.0 == *team) else { continue };
                if (l - *last).abs() > 0.004 {
                    self.vint.group_update(*h, vec![DV::S((*team).into()), DV::N(l as f64), DV::S(String::new())]);
                    if l.floor() != last.floor() { log::info!("mis103 hud: {team} notoriety {last:.2} -> {l:.2}"); }
                    *last = l;
                }
            });
        }
        self.vint.frame(dt);
    }

    pub(crate) fn draw(&self, out: &mut Vec<sr_ui::UiQuad>, w: f32, h: f32) { self.vint.render(out, w, h); }
    pub(crate) fn upload(&self, renderer: &mut sr_render::Renderer) { self.vint.ui.borrow_mut().upload(renderer); }
}

// ------------------------------------------------------------------------------------------------
// sr2hud60: the retail HUD in game (sr2_map draw_ui when no creator is open).

thread_local! { static ACTIVE60: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
/// sr2hud60: the retail HUD drew this frame -> our debug overlays (mission objective box, help line, red/teal
/// squares, combat bar) stay off.
pub(crate) fn active60() -> bool { ACTIVE60.with(|c| c.get()) }

/// Radar: ui_map_world_city.tga (2048 px) covers the city; map px = MAP_C + MAP_S * retail (x, z).
/// GUESSED fit (test sr2hud60_mapfit: mission navpoints on land pixels), see sr2hud60.md.
const MAP_PX_PER_M: [f32; 2] = [MAP_SX, MAP_SZ];
const MAP_SX: f32 = -0.347826; // 2.875 m per map px (11.5 m per px at 512: 95.5% of 2900 parking/shop/race navs on land)
const MAP_SZ: f32 = 0.347826;
const MAP_C: [f32; 2] = [1256.35, 1121.39];
const MAP_SWAP: bool = false;
/// radar radius in metres (GUESSED, retail value lives in the exe)
const RADAR_RANGE_M: f32 = 110.0;
/// radar disc in the 1280x720 HUD space: map_grp anchor (97,666) + game_map anchor (103,-109); radius = bg_map
/// 140 * 1.0214 / 2 (hud.vint_doc VERIFIED)
const RADAR_C: [f32; 2] = [200.0, 557.0];
const RADAR_R: f32 = 71.5;

/// What sr2_map hands the HUD each frame.
pub(crate) struct Feed60<'a> {
    /// gameplay HUD (no cutscene, no creator)
    pub show: bool,
    /// any HUD at all (false while the creator is open)
    pub any: bool,
    pub mission: Option<&'a crate::sr2_mission::Sr2Mission>,
    pub cut_subtitle: Option<String>,
    /// player feet + camera, engine space (x = -retail x)
    pub player: glam::Vec3,
    pub cam_fwd: glam::Vec3,
    pub sprinting: bool,
}

#[derive(Default)]
pub(crate) struct Hud60 {
    hud: Option<Hud59>,
    tried: bool,
    drawn: bool,
    player: glam::Vec3,
    fwd: glam::Vec2,
    /// (engine pos, kill)
    blips: Vec<(glam::Vec3, bool)>,
    sprint: f32,
    /// dialog61: retail dialog_box (open_vint_dialog) open in the HUD vint host
    dlg61: Dlg61,
    /// ui62: tutorial popups + completion screen
    ui62: Ui62,
}

// ------------------------------------------------------------------------------------------------
// dialog61: mission choice dialogs (tss01 'Choose your path', every open_vint_dialog) on the RETAIL
// dialog_box.vint_doc + dialog_box.lua (same runtime as the creator exit dialog). The engine side opens it with
// dialog_box_open(header, body, {[0]=o1,[1]=o2}, cb, 0) (VERIFIED signature dialog_box.lua:177) and the Lua callback
// (idx, action) with action DIALOG_ACTION_CLOSE = 2 (VERIFIED dialog_box.lua:22) hands the pick back to the mission
// (io.dialog_result). That retail open_vint_dialog_do goes through dialog_box is GUESSED (the native lives in the exe;
// tss01's body/options are a dialog_box-shaped header/body/2 options set). STILWATER_DLG61=0 = old debug box.
pub(crate) fn dlg61_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(dlg61_on_raw146); } dlg61_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn dlg61_on_raw146() -> bool { std::env::var("STILWATER_DLG61").map_or(true, |v| v.trim() != "0") }
thread_local! { static DLG61_SHOWN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
/// dialog61: the retail dialog box is showing the mission dialog -> sr2_mission skips its debug box.
pub(crate) fn dlg61_shown() -> bool { DLG61_SHOWN.with(|c| c.get()) }

#[derive(Default)]
struct Dlg61 {
    /// dialog_box doc handle (0 = not loaded / failed)
    doc: u32,
    tried: bool,
    open: bool,
    /// seconds since it opened (QA timeline)
    t: f32,
    /// STILWATER_DLG61_QA="secs:event,..." (secs after the dialog opened; nav_up/nav_down/select)
    qa: Vec<(f32, String)>,
}

impl Hud60 {
    /// dialog61: mission dialog <-> retail dialog_box. Called from frame() with the HUD open.
    fn dialog61(&mut self, dt: f32, m: Option<&crate::sr2_mission::Sr2Mission>) {
        let (Some(hud), Some(m)) = (self.hud.as_mut(), m) else { DLG61_SHOWN.with(|c| c.set(false)); return };
        let d = &mut self.dlg61;
        let want = { let s = m.io.borrow(); s.dialog.clone().filter(|_| s.dialog_result < 0) };
        let lua = hud.vint.host.lua();
        match (want, d.open) {
            (Some(txt), false) => {
                if !d.tried {
                    d.tried = true;
                    d.doc = hud.vint.load("dialog_box");
                    let _ = lua.load("function stilwater_dlg61_cb(idx, action) if action == 2 or action == 1 then Stilwater_dlg61_result = idx end end").exec();
                    d.qa = std::env::var("STILWATER_DLG61_QA").unwrap_or_default().split(',').filter_map(|p| { let (t, e) = p.split_once(':')?; Some((t.trim().parse().ok()?, e.trim().to_string())) }).collect();
                    log::info!("dialog61: dialog_box doc {} qa {:?}", d.doc, d.qa);
                }
                if d.doc == 0 { DLG61_SHOWN.with(|c| c.set(false)); return; }
                let _ = lua.globals().set("Stilwater_dlg61_result", mlua::Value::Nil);
                let opts = lua.create_table().ok();
                if let Some(t) = opts.as_ref() { for (i, o) in txt[2..].iter().enumerate() { if !o.trim().is_empty() { let _ = t.raw_set(i as i64, o.as_str()); } } }
                let s = |x: &str| lua.create_string(x).map(mlua::Value::String).unwrap_or(mlua::Value::Nil);
                let args = vec![s(&txt[0]), s(&txt[1]), opts.map(mlua::Value::Table).unwrap_or(mlua::Value::Nil), s("stilwater_dlg61_cb"), mlua::Value::Integer(0)];
                let ok = crate::sr2_vint::call_global(&hud.vint.host, "dialog_box_open", args);
                log::info!("dialog61: retail dialog_box_open {:?} -> {ok}", txt);
                d.open = ok;
                d.t = 0.0;
            }
            (None, true) => {
                // answered elsewhere (autopilot / digit keys): force close
                crate::sr2_vint::call_global(&hud.vint.host, "dialog_box_close", vec![mlua::Value::Boolean(true)]);
                d.open = false;
                log::info!("dialog61: dialog answered outside the retail box -> closed");
            }
            (Some(_), true) => {
                let t0 = d.t;
                d.t += dt;
                let evs: Vec<String> = d.qa.iter().filter(|(t, _)| *t > t0 && *t <= d.t).map(|(_, e)| e.clone()).collect();
                for e in evs { log::info!("dialog61 qa: {e} at {:.1}s", d.t); hud.vint.input(&e); }
                if let Ok(mlua::Value::Integer(i)) = lua.globals().get::<mlua::Value>("Stilwater_dlg61_result") {
                    let mut s = m.io.borrow_mut();
                    s.dialog_result = i as i32;
                    s.dialog_sel = i as i32;
                    s.dialog = None;
                    d.open = false;
                    log::info!("dialog61: retail dialog choice {i}");
                } else if let Ok(mlua::Value::Number(n)) = lua.globals().get::<mlua::Value>("Stilwater_dlg61_result") {
                    let mut s = m.io.borrow_mut();
                    s.dialog_result = n as i32;
                    s.dialog_sel = n as i32;
                    s.dialog = None;
                    d.open = false;
                    log::info!("dialog61: retail dialog choice {n}");
                }
            }
            (None, false) => {}
        }
        DLG61_SHOWN.with(|c| c.set(d.open));
    }

    /// dialog61: keys while the retail dialog is open (sr2_map key() routes here first). True = used.
    pub(crate) fn key(&mut self, code: winit::keyboard::KeyCode) -> bool {
        use winit::keyboard::KeyCode as K;
        if !self.dlg61.open { return self.hud.as_ref().is_some_and(|h| ui62_on() && ui62_key(h, &self.ui62, code)); } // ui62
        let Some(hud) = self.hud.as_ref() else { return false };
        let ev = match code {
            K::ArrowUp | K::KeyW => "nav_up",
            K::ArrowDown | K::KeyS => "nav_down",
            K::Enter | K::NumpadEnter | K::KeyE | K::Space => "select",
            _ => return false,
        };
        log::info!("dialog61: key {code:?} -> {ev}");
        hud.vint.input(ev);
        true
    }
}

// ------------------------------------------------------------------------------------------------
// ui62: retail mission UI on the same vint host as the HUD:
//  - tutorial_start(tag) -> tutorial.vint_doc + tutorial.lua popup. Engine side (GUESSED, lives in the exe):
//    tutorial_open() asks vint_dataresponder_request("tutorial_responder", "tutorial_update"); we answer with
//    (true, header_tag, body_tag, type) per queued window, (false) when none is left (tutorial_close). The Lua closes a
//    window on its "pause" input and asks for the next one (VERIFIED tutorial.lua).
//  - mission_end_success/failure -> completion.vint_doc + completion.lua: completion_init asks
//    ("completion_populate", "completion_initialize"); we answer completion_initialize(SUCCESS_MISSION 0 /
//    FAILURE_MISSION 3, 0 unlocks, ...) with the argument order of completion_init_mission_success/_failure (VERIFIED
//    completion.lua). Rewards (cash/respect) GUESSED 0 for tss01.
// STILWATER_UI62=0 = old help line / MISSION COMPLETE banner.
pub(crate) fn ui62_on() -> bool { std::env::var("STILWATER_UI62").map_or(true, |v| v.trim() != "0") && on() && on60() }

thread_local! {
    static TUT62_Q: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    static END62: std::cell::RefCell<Option<(bool, String, String)>> = const { std::cell::RefCell::new(None) };
    static HUDHIDE62: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static UI62_OPEN: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
    static COMPLETION62_RESULT: std::cell::Cell<i64> = const { std::cell::Cell::new(-1) };
}

/// ui62: the mission asked for a tutorial (tss01 tutorial_start(tag)). True = the retail popup takes it (no help line).
pub(crate) fn tutorial62(tag: &str) -> bool {
    if !ui62_on() { return false; }
    TUT62_Q.with(|q| q.borrow_mut().push(tag.to_string()));
    true
}

/// load88: mission-end / failure-screen requests and modal flags (thread-locals outlive the map). // load88
pub(crate) fn reset_globals88() {
    END62.with(|e| *e.borrow_mut() = None);
    FAIL67.with(|c| c.set((0.0, false)));
    TUT62_Q.with(|q| q.borrow_mut().clear());
    HUDHIDE62.with(|c| c.set(false));
    COMPLETION62_RESULT.with(|c| c.set(-1));
    UI62_OPEN.with(|c| c.set(0));
    DLG61_SHOWN.with(|c| c.set(false));
}

impl Hud60 {
    /// trainer184: a retail SR2 HUD font ("header" / "body") for engine-drawn text; its texture is uploaded with the HUD's.
    pub(crate) fn font184(&self, name: &str) -> Option<sr_ui::FontAtlas> {
        let mut u = self.hud.as_ref()?.vint.ui.try_borrow_mut().ok()?;
        let f = u.font(name)?;
        let mut a = sr_ui::FontAtlas::new(f.font.clone(), f.size[0] as u32, f.size[1] as u32);
        a.texture = f.tex.clone();
        Some(a)
    }
    /// load88: close the mission UI on the HUD vint host (completion / failure screen, tutorial popup, dialog box) without
    /// running its callbacks (no retry / exit), and drop the pending mission-end request. // load88
    pub(crate) fn teardown88(&mut self) {
        let (comp, tut, dlg) = (self.ui62.comp_open, self.ui62.tut_open, self.dlg61.open);
        if let Some(hud) = self.hud.as_mut() {
            if dlg { crate::sr2_vint::call_global(&hud.vint.host, "dialog_box_close", vec![mlua::Value::Boolean(true)]); }
            for n in ["completion", "tutorial"] { let d = hud.vint.ui.borrow().doc_find(n); if d != 0 { hud.vint.ui.borrow_mut().unload_doc(d); } }
        }
        let u = &mut self.ui62;
        u.comp_open = false; u.comp_args = None; u.comp_doc = 0;
        u.tut_open = false; u.tut_queue.clear(); u.tut_doc = 0; u.tut_tried = false; u.tut_t = 0.0;
        self.dlg61.open = false;
        reset_globals88();
        log::info!("load88: mission UI closed (completion {comp}, tutorial {tut}, dialog {dlg})");
    }
}

/// ui62: mission ended (success / failure with the retail failure string tag). True = retail completion screen shows it.
pub(crate) fn mission_end62(success: bool, mission: &str, failure_tag: &str) -> bool {
    if !ui62_on() { return false; }
    END62.with(|e| *e.borrow_mut() = Some((success, mission.to_string(), failure_tag.to_string())));
    true
}

/// coord62b: STILWATER_TUTCLOSE62 (default ON, =0 old): unload tutorial.vint_doc when its last window closes.
fn tut_unload62() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(tut_unload62_raw146); } tut_unload62_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn tut_unload62_raw146() -> bool { std::env::var("STILWATER_TUTCLOSE62").map_or(true, |v| v.trim() != "0") }

/// look66 PAUSE66 (default ON, =0 old): the retail tutorial popup is modal (tutorial.lua subscribes "pause" +
/// "all_unassigned" input at priority 50 until the player closes it); retail freezes the game world while it is up
/// (user s66 item 4; the freeze itself lives in the exe = GUESSED from retail play). Completion screen not included.
pub(crate) fn pause66() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let p = *ON.get_or_init(|| std::env::var("STILWATER_PAUSE66").map_or(true, |v| v.trim() != "0") /* look66: default ON, verified job 7803 */) && (ui62_open() & 1 != 0 || modal67()); // ui67: + dialog / completion screen
    static WAS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if WAS.swap(p, std::sync::atomic::Ordering::Relaxed) != p { log::info!("look66 PAUSE66: world {}", if p { if ui62_open() & 1 != 0 { "FROZEN (tutorial popup)" } else if dlg61_shown() { "FROZEN (dialog box)" } else { "FROZEN (completion screen)" } } else { "running" }); }
    p
}

/// ui67 PAUSE67 (default ON, =0 = PAUSE66 only; also off with STILWATER_PAUSE66=0): EVERY blocking retail prompt is modal.
/// Retail (VERIFIED lua): tutorial.lua subscribes "pause" + "all_unassigned" (prio 50), dialog_box.lua nav/select/pause/back
/// + "all_unassigned" (prio 125/200), completion.lua select/back/alt_select/map + "all_unassigned": while one is up every
/// other input (move, attack, action keys) is swallowed. The world freeze itself lives in the exe (GUESSED from retail play).
/// HUD help lines / objective text (hud_msg.lua) take no input = not modal.
pub(crate) fn pause67_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PAUSE67").map_or(true, |v| v.trim() != "0") && std::env::var("STILWATER_PAUSE66").map_or(true, |v| v.trim() != "0"))
}
/// ui67: a blocking retail prompt (tutorial popup, dialog box, completion screen) is up -> world frozen + player input blocked.
pub(crate) fn modal67() -> bool { pause67_on() && (ui62_open() != 0 || dlg61_shown()) }

/// ui67: world step while a blocking prompt is up = 0 (NPCs, cops, civilians, mission movers, combat); mission Lua keeps the real dt.
pub(crate) fn world_dt67(dt: f32) -> f32 { if pause67_on() && pause66() { 0.0 } else { dt } }

/// ui67 FAIL67 (default ON, =0 old banner + 6 s auto retry): player death in a mission -> the retail completion failure
/// screen with MISSION_FAILURE_DIED_TEXT 'You died.' (key crc VERIFIED static_US.le_strings 0xb426b986).
pub(crate) fn fail67_on() -> bool { std::env::var("STILWATER_FAIL67").map_or(true, |v| v.trim() != "0") && ui62_on() }
thread_local! {
    /// ui67: (seconds left before the failure screen shows, no checkpoint reached yet)
    static FAIL67: std::cell::Cell<(f32, bool)> = const { std::cell::Cell::new((0.0, false)) };
}
/// ui67: mission failure -> retail completion screen after `delay` s. `no_checkpoint` = completion.lua param8 (the Lua comment:
/// completion_coop_disconnected 'is also called in Single Player if the checkpoint hasn't been reached' -> tss01 shows only
/// RETRY FROM MISSION START). True = the retail screen takes it.
pub(crate) fn mission_fail67(mission: &str, failure_tag: &str, no_checkpoint: bool, delay: f32) -> bool {
    if !fail67_on() { return false; }
    FAIL67.with(|c| c.set((delay, no_checkpoint)));
    log::info!("ui67 FAIL67: mission {mission} failed ({failure_tag}) -> retail failure screen in {delay:.1} s (checkpoint reached {})", !no_checkpoint);
    mission_end62(false, mission, failure_tag)
}

/// look69: retail mission reward for the completion screen: common.vpp_pc sr2_city_missions.xtbl <Mission><Name>id ...
/// <MissionStronghold><CashReward> (tss01 = 2000, VERIFIED dump _engine_scratch/s64/story64/x) and <Level_Number> (tss01 = 1).
/// GUESSED: the outer CashReward is the one shown (tss01 also has <Rewards><CashReward>500 - meaning unknown).
/// STILWATER_REWARD69=0 = old (cash 0, mission number 1). Returns (mission_number, cash).
pub(crate) fn mission_reward69(id: &str) -> (f64, f64) {
    static TABLE: std::sync::OnceLock<std::collections::HashMap<String, (f64, f64)>> = std::sync::OnceLock::new();
    if std::env::var("STILWATER_REWARD69").is_ok_and(|v| v.trim() == "0") { return (1.0, 0.0); }
    let t = TABLE.get_or_init(|| {
        let mut out = std::collections::HashMap::new();
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { return out };
        let Some(x) = inst.read("sr2_city_missions.xtbl") else { return out };
        let x = String::from_utf8_lossy(&x).to_string();
        let tag = |m: &str, t: &str| -> Option<String> { let (o, c) = (format!("<{t}>"), format!("</{t}>")); m.find(&o).and_then(|i| { let r = &m[i + o.len()..]; r.find(&c).map(|j| r[..j].trim().to_string()) }) };
        for part in x.split("<Mission>").skip(1) {
            let m = part.split("</Mission>").next().unwrap_or("");
            let Some(id) = tag(m, "Name") else { continue };
            // outer CashReward = the first one before <Rewards>
            let head = m.split("<Rewards>").next().unwrap_or(m);
            let cash = tag(head, "CashReward").and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
            let lvl = tag(m, "Level_Number").and_then(|v| v.parse::<f64>().ok()).unwrap_or(1.0);
            out.insert(id.to_ascii_lowercase(), (lvl, cash));
        }
        log::info!("look69: {} retail mission rewards (tss01 {:?})", out.len(), out.get("tss01"));
        out
    });
    t.get(&id.to_ascii_lowercase()).copied().unwrap_or((1.0, 0.0))
}

/// ui62: bit 1 = tutorial popup open, bit 2 = completion screen open.
pub(crate) fn ui62_open() -> u8 { UI62_OPEN.with(|c| c.get()) }

/// ui62: completion screen button result (completion_call_callback: 0 restart, 1 restart from checkpoint, 2 exit,
/// 3 continue; VERIFIED constants completion.lua), -1 = none yet. Taking it resets it.
pub(crate) fn take_completion62() -> i64 { COMPLETION62_RESULT.with(|c| c.replace(-1)) }

/// tutorial_start tag -> windows (header tag, body tag, tutorial type). Header TUT_TITLE_<TAG>, body TUT_<TAG> or
/// TUT_<TAG>_1.. (names VERIFIED in tutorial.xtbl; the tag -> name mapping lives in the exe = GUESSED). Types = the
/// Tutorial_special_cases keys of tutorial.lua matched by their comments (health/sprint 90, minimap 92, radial 74).
fn tut62_windows(strings: &std::collections::HashMap<u32, String>, tag: &str) -> Vec<(String, String, f64)> {
    let has = |t: &str| strings.contains_key(&crate::sr2_vint::vcrc(t));
    let up = tag.to_ascii_uppercase();
    let ty = match tag { "health_sprint_meter" => 90.0, "minimap" => 92.0, "combat_weapons" => 74.0, "respect_meter" => 89.0, "hud_text" => 95.0, "notoriety_gang" if crate::sr2_mis103::on() => 2.0, "notoriety_police" if crate::sr2_mis103::on() => 3.0, _ => 0.0 }; // mis103: tutorial.lua Tutorial_special_cases [2] = --Gang Notoriety, [3] = --Cop Notoriety (VERIFIED comments)
    let header = [format!("TUT_TITLE_{up}"), format!("TUT_TITLE_{}", up.trim_end_matches("_GAME"))].into_iter().find(|t| has(t)).unwrap_or_else(|| format!("TUT_TITLE_{up}"));
    let bodies: Vec<String> = match tag {
        "combat" => vec!["TUT_COMBAT_MELEE_1".into(), "TUT_COMBAT_MELEE_2".into()],
        "autosave" => vec!["TUT_AUTOSAVE_GAME".into()],
        // mis103: retail tutorial.xtbl bodies TUT_HUD_NOTORIETY_GANG_1/_2, TUT_HUD_NOTORIETY_POLICE_1 (VERIFIED names; were looked up as TUT_NOTORIETY_GANG -> no popup)
        "notoriety_gang" if crate::sr2_mis103::on() => vec!["TUT_HUD_NOTORIETY_GANG_1".into(), "TUT_HUD_NOTORIETY_GANG_2".into()],
        "notoriety_police" if crate::sr2_mis103::on() => vec!["TUT_HUD_NOTORIETY_POLICE_1".into()],
        _ if has(&format!("TUT_{up}")) => vec![format!("TUT_{up}")],
        _ => (1..=4).map(|i| format!("TUT_{up}_{i}")).filter(|t| has(t)).collect(),
    };
    let bodies: Vec<String> = bodies.into_iter().filter(|b| has(b)).collect();
    if bodies.is_empty() || !has(&header) { log::info!("ui62: tutorial {tag}: no retail strings (header {header} {})", has(&header)); }
    bodies.into_iter().map(|b| (header.clone(), b, ty)).collect()
}

#[derive(Default)]
pub(crate) struct Ui62 {
    /// QA: STILWATER_UI62_QA="secs:fail|success|tut=<tag>|<input event>,..." on the HUD clock (game verification only)
    qa: Option<Vec<(f32, String)>>,
    qa_t: f32,
    natives: bool,
    tut_doc: u32,
    tut_tried: bool,
    tut_queue: std::collections::VecDeque<(String, String, f64)>,
    tut_open: bool,
    /// seconds the current window is up
    tut_t: f32,
    comp_doc: u32,
    comp_args: Option<Vec<DV>>,
    comp_open: bool,
}

/// ui62: one frame of the mission UI on the HUD's vint host (also used by the headless test).
/// `gameplay` = no cutscene: a success screen waits for the end cutscene (mission_end_success(name, cutscene)) to finish
/// (order GUESSED).
pub(crate) fn ui62_frame(hud: &mut Hud59, u: &mut Ui62, dt: f32, gameplay: bool) {
    {
        let qa = u.qa.get_or_insert_with(|| std::env::var("STILWATER_UI62_QA").unwrap_or_default().split(',').filter_map(|p| { let (t, e) = p.split_once(':')?; Some((t.trim().parse().ok()?, e.trim().to_string())) }).collect());
        let t0 = u.qa_t;
        u.qa_t += dt;
        let evs: Vec<String> = qa.iter().filter(|(t, _)| *t > t0 && *t <= t0 + dt).map(|(_, e)| e.clone()).collect();
        for e in evs {
            log::info!("ui62 qa: {e} at {:.1}s", u.qa_t);
            match e.as_str() {
                "fail" => { mission_end62(false, "tss01", "msn_tss01_carlos_died"); }
                "success" => { mission_end62(true, "tss01", ""); }
                x if x.starts_with("tut=") => { tutorial62(&x[4..]); }
                x => { hud.vint.input(x); }
            }
        }
    }
    if !u.natives {
        u.natives = true;
        let _ = hud.vint.host.register("hud_hide", |_, a| { let on = matches!(a.get(0), Some(mlua::Value::Boolean(true))); HUDHIDE62.with(|c| c.set(on)); log::info!("ui62: hud_hide({on})"); Ok(mlua::MultiValue::new()) });
        let _ = hud.vint.host.register("completion_call_callback", |_, a| { let r = match a.get(0) { Some(mlua::Value::Integer(i)) => *i, Some(mlua::Value::Number(n)) => *n as i64, _ => -1 }; COMPLETION62_RESULT.with(|c| c.set(r)); log::info!("ui62: completion_call_callback({r})"); Ok(mlua::MultiValue::new()) });
        let _ = hud.vint.host.register("Completion_is_coop", |_, _| Ok(mlua::MultiValue::from_iter([mlua::Value::Boolean(false)])));
    }
    // new tutorials
    let tags: Vec<String> = TUT62_Q.with(|q| std::mem::take(&mut *q.borrow_mut()));
    for tag in tags {
        let w = tut62_windows(&hud.vint.ui.borrow().strings, &tag);
        log::info!("ui62: tutorial_start({tag}) -> {w:?}");
        u.tut_queue.extend(w);
    }
    if !u.tut_open && !u.tut_queue.is_empty() {
        if !u.tut_tried { u.tut_tried = true; u.tut_doc = hud.vint.load("tutorial"); log::info!("ui62: tutorial doc {}", u.tut_doc); }
        if u.tut_doc != 0 { u.tut_open = true; u.tut_t = 0.0; hud.vint.call("tutorial_open", &[]); } else { u.tut_queue.clear(); }
    }
    if u.tut_open { u.tut_t += dt; }
    // mission end
    let wait67 = FAIL67.with(|c| { let (t, n) = c.get(); if t > 0.0 { c.set((t - dt, n)); } t > 0.0 }); // ui67: death -> screen after the delay
    if let Some((ok, mission, why)) = END62.with(|e| { let mut e = e.borrow_mut(); if e.as_ref().is_some_and(|x| (!x.0 && !wait67) || (x.0 && gameplay)) { e.take() } else { None } }) {
        let m = mission.to_ascii_lowercase();
        // completion_initialize(type, unlocks, mission_number, team, mission_name, ...): mission_number/name GUESSED
        // (tss01 = mission 1 of the Saints); name = msn_<mission>_display_name (VERIFIED crc: msn_tss01_display_name = 'Jailbreak')
        let name = { let st = &hud.vint.ui.borrow().strings; [format!("msn_{m}_display_name"), format!("{m}_name"), m.clone()].into_iter().find(|t| st.contains_key(&crate::sr2_vint::vcrc(t))).unwrap_or(m.to_ascii_uppercase()) };
        let args = if ok {
            // success: mission_number, team, mission_name, cash_reward, image_base, cur_respect, props_to_unlock, cash_per_day, hoods_owned, hoods_total, hood_name
            let (lvl, cash) = mission_reward69(&m); // look69: retail sr2_city_missions.xtbl Level_Number + CashReward
            vec![DV::N(0.0), DV::N(0.0), DV::N(lvl), DV::N(0.0), DV::S(name), DV::N(cash), DV::S(m.clone()), DV::N(0.0), DV::N(1.0), DV::N(0.0), DV::N(0.0), DV::N(0.0), DV::Nil]
        } else {
            // failure: mission_number, team, mission_name, failure_text, image_base (+ param8 coop_disconnected)
            vec![DV::N(3.0), DV::N(0.0), DV::N(mission_reward69(&m).0), DV::N(0.0), DV::S(name), DV::S(why), DV::S(m.clone()), DV::B(fail67_on() && FAIL67.with(|c| c.replace((0.0, false)).1))] // ui67: param8 = no checkpoint reached
        };
        log::info!("ui62: mission end {} -> completion {args:?}", if ok { "SUCCESS" } else { "FAILURE" });
        let old = hud.vint.ui.borrow().doc_find("completion");
        if old != 0 { hud.vint.ui.borrow_mut().unload_doc(old); }
        u.comp_args = Some(args);
        u.comp_doc = hud.vint.load("completion");
        u.comp_open = u.comp_doc != 0;
        log::info!("ui62: completion doc {}", u.comp_doc);
    }
    // answer data responders (answers may queue new requests: loop a few times)
    for _ in 0..4 {
        let reqs = hud.vint.take_requests();
        if reqs.is_empty() { break; }
        for (r, f, a) in reqs {
            match r.as_str() {
                "tutorial_responder" => match u.tut_queue.pop_front() {
                    Some((h, b, t)) => { log::info!("ui62: {f}(true, {h}, {b}, {t})"); u.tut_t = 0.0; hud.vint.call(&f, &[DV::B(true), DV::S(h), DV::S(b), DV::N(t)]); }
                    None => { log::info!("ui62: {f}(false) -> tutorial closed"); u.tut_open = false; hud.vint.call(&f, &[DV::B(false)]); if tut_unload62() { let d = hud.vint.ui.borrow().doc_find("tutorial"); if d != 0 { hud.vint.ui.borrow_mut().unload_doc(d); } u.tut_doc = 0; u.tut_tried = false; log::info!("ui62: tutorial doc unloaded (TUTCLOSE62)"); } } // coord62b: tutorial_close() only hides safe_frame; window/background (alpha-faded, outside it) stayed on screen -> unload the doc, reload on the next tutorial
                },
                "completion_populate" => match u.comp_args.take() {
                    Some(args) => { hud.vint.call(&f, &args); }
                    None => log::info!("ui62: completion_populate {f} {a:?}: no more screens"),
                },
                _ => log::info!("ui62: unanswered responder {r} {f} {a:?}"),
            }
        }
    }
    if u.comp_open && hud.vint.ui.borrow().doc_find("completion") == 0 { u.comp_open = false; log::info!("ui62: completion screen closed"); }
    UI62_OPEN.with(|c| c.set(u.tut_open as u8 | (u.comp_open as u8) << 1));
}

/// ui62: keys for the tutorial popup / completion screen (PC mapping GUESSED: Enter/Space/E select, Esc/Backspace back,
/// R alt_select; tutorial "pause" = Esc, also Enter/Space). True = used.
pub(crate) fn ui62_key(hud: &Hud59, u: &Ui62, code: winit::keyboard::KeyCode) -> bool {
    use winit::keyboard::KeyCode as K;
    if u.comp_open {
        // PC: select = Enter (get_a_button ui_ctrl_PC_btn_enter), alt_select = Space (get_x_button = the Space Bar key
        // icon), back = Esc (get_b_button ui_ctrl_PC_key_esc) - VERIFIED vint_lib.lua + key icons
        let ev = match code { K::Enter | K::NumpadEnter | K::KeyE => "select", K::Escape | K::Backspace => "back", K::Space => "alt_select", _ => return false };
        log::info!("ui62: completion key {code:?} -> {ev}");
        hud.vint.input(ev);
        return true;
    }
    if u.tut_open && u.tut_t > 0.5 && (matches!(code, K::Escape) || (!pause67_on() && matches!(code, K::Enter | K::NumpadEnter | K::Space | K::Backspace))) { // ui67: retail 'Press [Esc] to continue' = "pause" only
        log::info!("ui62: tutorial key {code:?} -> pause");
        hud.vint.input("pause");
        return true;
    }
    false
}

/// Cutscene letterbox bars only (subtitles come from hud_msg while the retail HUD is on).
pub(crate) fn letterbox60(out: &mut Vec<sr_ui::UiQuad>, w: f32, h: f32) {
    let bar = h * crate::cutscene::runtime::LETTERBOX;
    out.push(sr_ui::UiQuad::solid(0.0, 0.0, w, bar, [0.0, 0.0, 0.0, 1.0]));
    out.push(sr_ui::UiQuad::solid(0.0, h - bar, w, bar, [0.0, 0.0, 0.0, 1.0]));
}

fn map_uv(e: glam::Vec3) -> [f32; 2] {
    let (rx, rz) = (-e.x, e.z);
    let (a, b) = if MAP_SWAP { (rz, rx) } else { (rx, rz) };
    [(MAP_C[0] + MAP_PX_PER_M[0] * a) / 2048.0, (MAP_C[1] + MAP_PX_PER_M[1] * b) / 2048.0]
}

impl Hud60 {
    pub(crate) fn frame(&mut self, renderer: &mut sr_render::Renderer, dt: f32, f: &Feed60) {
        let want = on60() && on() && f.any;
        ACTIVE60.with(|c| c.set(want && f.show));
        self.drawn = false;
        if !want { return; }
        if !self.tried { self.tried = true; self.hud = Hud59::open(); log::info!("sr2hud60: retail HUD {}", if self.hud.is_some() { "open" } else { "FAILED" }); }
        let Some(hud) = self.hud.as_mut() else { ACTIVE60.with(|c| c.set(false)); return };
        let (hp, max) = (crate::sr2_combat::health(crate::sr2_combat::PLAYER), crate::sr2_combat::max_health(crate::sr2_combat::PLAYER));
        let health_pct = match (hp, max) { (Some(h), Some(m)) if m > 0.0 => (h / m).clamp(0.0, 1.0), _ => 1.0 };
        // sprint: drains while sprinting, refills (GUESSED rates; retail values are exe constants)
        self.sprint = if f.sprinting { (self.sprint - dt / 8.0).max(0.0) } else { (self.sprint + dt / 4.0).min(1.0) };
        let sp67 = crate::sr2_player::sprint_meter67(); // move67: retail metered sprint (metered_sprint.xtbl) drives the meter
        if let Some((m, _)) = sp67 { self.sprint = m; }
        let sprinting67 = sp67.map_or(f.sprinting, |m| m.1); // move67
        let (mut help, mut sub) = (None, f.cut_subtitle.clone());
        self.blips.clear();
        if let Some(m) = f.mission {
            let s = m.io.borrow();
            // objective: retail mission_help_table(tag, objective=true) is shown as a help message (HUD_REGION_HELP),
            // our s.help carries it; no separate objective line in the retail HUD (GUESSED from hud_msg.lua regions)
            help = s.help.as_ref().map(|h| h.0.clone());
            if sub.is_none() { sub = s.subtitle.as_ref().map(|t| t.0.clone()); }
            for (n, kill) in s.markers.iter() { if let Some(p) = s.pos_of(n) { self.blips.push((glam::Vec3::new(-p.x, p.y, p.z), *kill)); } }
        }
        let show = f.show && !(ui62_on() && HUDHIDE62.with(|c| c.get())); // ui62: completion_init hud_hide(true)
        let prompt = if show { let ui = hud.vint.ui.borrow(); crate::sr2_door65::prompt_text(&ui.strings).or_else(|| crate::sr2_prompt95::store95(&ui.strings)).or_else(crate::sr2_store67::prompt94) } else { None }; // door65: prompt; prompt94: store prompt; prompt95: retail store string
        if f.mission.is_none() && help.is_none() && prompt.is_none() { help = crate::sr2_story64::next95(); } // prompt95: 'Next mission' line in the retail help region
        let st = HudIn { health_pct, sprint_pct: if self.sprint == 0.0 && !sprinting67 { 0.0 } else { self.sprint }, sprinting: sprinting67, /* move67 */ cash: crate::sr2_shop87::cash87() /* shop87 */, show, help: if show { help } else { None }, subtitle: sub.filter(|_| crate::tweak70::subtitles71()), /* settings71: Display > Subtitles */ prompt };
        hud.frame(dt, &st);
        crate::sr2_buddy86::hud86(&hud.vint, f.mission); // buddy86d: HUD follower slots (Carlos in tss01)
        crate::sr2_yacht86::hud(&hud.vint, f.mission); // yacht86f: retail GSI damage meter (tss01 yacht health)
        if dlg61_on() { self.dialog61(dt, f.mission); } // dialog61
        if ui62_on() && let Some(h) = self.hud.as_mut() { ui62_frame(h, &mut self.ui62, dt, f.show); } // ui62
        let Some(hud) = self.hud.as_mut() else { return };
        self.player = f.player;
        crate::sr2_map64::gps_frame(f.player, f.cam_fwd, &self.blips); // map64: SR2 GPS (waypoint / mission marker) on the retail lanes
        crate::sr2_marker66::cam67(f.cam_fwd); // look67: camera forward for the 3D kill arrow (back faces)
        crate::sr2_marker66::frame(renderer, f.player + glam::Vec3::Y * 1.6, &self.blips); // look66: MARKER66 in-world objective markers
        let fw = glam::Vec2::new(f.cam_fwd.x, f.cam_fwd.z);
        self.fwd = if fw.length() > 1e-3 { fw.normalize() } else { glam::Vec2::new(0.0, 1.0) };
        if f.show {
            let mut u = hud.vint.ui.borrow_mut();
            for n in ["ui_map_world_city", "map_act_kill", "map_act_location", "map_blip_player1_ico"] { let _ = u.image(n); }
            if crate::sr2_map64::map98() { for n in crate::sr2_map64::ICONS98 { let _ = u.image(n); } } // map98: retail map / radar icons
        }
        hud.upload(renderer);
        self.drawn = true;
    }

    pub(crate) fn on_now(&self) -> bool { self.drawn && self.hud.is_some() }

    /// map98: the SR2 pause menu MAP tab: retail pause_map screen only (the HUD itself is hidden while paused).
    pub(crate) fn draw_pause98(&self, renderer: &mut sr_render::Renderer, out: &mut Vec<sr_ui::UiQuad>, w: f32, h: f32) -> bool {
        let Some(hud) = self.hud.as_ref() else { return false };
        crate::sr2_map64::draw(&mut hud.vint.ui.borrow_mut(), out, w, h, &self.blips);
        hud.upload(renderer); // doc / icon textures requested while paused (frame() is not running)
        hud.draw(out, w, h);
        true
    }

    /// Draw the HUD (radar map first, then the retail docs). Returns false when the retail HUD is off.
    pub(crate) fn draw(&self, out: &mut Vec<sr_ui::UiQuad>, w: f32, h: f32) -> bool {
        let Some(hud) = self.hud.as_ref().filter(|_| self.drawn) else { return false };
        if active60() && !crate::sr2_map64::is_open() { self.radar(hud, out, w, h); }
        crate::sr2_map64::draw(&mut hud.vint.ui.borrow_mut(), out, w, h, &self.blips); // map64: SR2 pause map under the retail pause_map frame
        hud.draw(out, w, h);
        true
    }

    fn radar(&self, hud: &Hud59, out: &mut Vec<sr_ui::UiQuad>, w: f32, h: f32) {
        if MAP_SX == 0.0 { return; }
        let s = (w / 1280.0).min(h / 720.0);
        let (ox, oy) = ((w - 1280.0 * s) * 0.5, (h - 720.0 * s) * 0.5);
        let (cx, cy, r) = (ox + RADAR_C[0] * s, oy + RADAR_C[1] * s, RADAR_R * s);
        let mut u = hud.vint.ui.borrow_mut();
        // radar up = camera forward (horizontal); right = forward rotated 90 deg clockwise seen from above
        // settings71: Display > Mini Map View Static = map north up (the world axis that points up on ui_map_world_city);
        // Minimap Zoom row scales the range.
        let rot71 = crate::tweak70::minimap_rotate71();
        let f = if rot71 { self.fwd } else {
            let p0 = map_uv(self.player);
            [glam::Vec2::X, -glam::Vec2::X, glam::Vec2::Y, -glam::Vec2::Y].into_iter().min_by(|a, b| {
                let v = |d: glam::Vec2| map_uv(self.player + glam::Vec3::new(d.x, 0.0, d.y) * 100.0)[1] - p0[1];
                v(*a).total_cmp(&v(*b))
            }).unwrap_or(glam::Vec2::Y)
        };
        let rr71 = crate::tweak70::radar_range71(RADAR_RANGE_M); // settings71: Minimap Zoom
        let rt = glam::Vec2::new(-f.y, f.x);
        let world = |lx: f32, ly: f32| -> glam::Vec3 { let d = rt * (lx * rr71) + f * (-ly * rr71); self.player + glam::Vec3::new(d.x, 0.0, d.y) };
        if let Some(img) = u.image("ui_map_world_city") {
            let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(a, b)| map_uv(world(a, b)));
            out.push(sr_ui::UiQuad { texture: Some(img.tex.clone()), uv: corners, mask: sr_ui::UiMask::Circle, ..sr_ui::UiQuad::solid(cx - r, cy - r, 2.0 * r, 2.0 * r, [0.8, 0.8, 0.8, 1.0]) });
        }
        crate::sr2_map64::radar_route(out, &|p: glam::Vec3| { let d = glam::Vec2::new(p.x - self.player.x, p.z - self.player.z); glam::Vec2::new(d.dot(rt), -d.dot(f)) / rr71 }, cx, cy, r, s); // map64: GPS route
        crate::sr2_map64::radar_pois98(&mut u, out, &|p: glam::Vec3| { let d = glam::Vec2::new(p.x - self.player.x, p.z - self.player.z); glam::Vec2::new(d.dot(rt), -d.dot(f)) / rr71 }, cx, cy, r, s); // map98: store / crib / mission icons
        // waypoint blips (retail map_act_* bitmaps), clamped to the rim
        for (p, kill) in &self.blips {
            let d = glam::Vec2::new(p.x - self.player.x, p.z - self.player.z);
            let mut v = glam::Vec2::new(d.dot(rt), -d.dot(f)) / rr71;
            if v.length() > 0.9 { v = v.normalize() * 0.9; }
            let Some(img) = u.image(if *kill { "map_act_kill" } else { "map_act_location" }) else { continue };
            let (bw, bh) = (img.rect[2] * s * 0.75, img.rect[3] * s * 0.75);
            let uv = [img.rect[0] / img.atlas[0], img.rect[1] / img.atlas[1], (img.rect[0] + img.rect[2]) / img.atlas[0], (img.rect[1] + img.rect[3]) / img.atlas[1]];
            out.push(sr_ui::UiQuad { texture: Some(img.tex.clone()), uv: sr_ui::rect_uv(uv), ..sr_ui::UiQuad::solid(cx + v.x * r - bw * 0.5, cy + v.y * r - bh * 0.5, bw, bh, [1.0; 4]) });
        }
        if let Some(img) = u.image("map_blip_player1_ico") {
            let (bw, bh) = (img.rect[2] * s * 0.75, img.rect[3] * s * 0.75);
            let uv = [img.rect[0] / img.atlas[0], img.rect[1] / img.atlas[1], (img.rect[0] + img.rect[2]) / img.atlas[0], (img.rect[1] + img.rect[3]) / img.atlas[1]];
            let rot = if rot71 { 0.0 } else { self.fwd.dot(rt).atan2(self.fwd.dot(f)) }; // settings71: static map - the arrow turns
            out.push(sr_ui::UiQuad { texture: Some(img.tex.clone()), uv: sr_ui::rect_uv(uv), rotation: rot, ..sr_ui::UiQuad::solid(cx - bw * 0.5, cy - bh * 0.5, bw, bh, [1.0; 4]) });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// sr2hud60: software raster like the GPU overlay: rotation about the quad centre, circle / arc masks
    /// (radians clockwise from 12 o'clock in the quad frame, sr_ui::UiMask doc).
    pub(crate) fn raster60(ui: &crate::sr2_vint::Ui, quads: &[sr_ui::UiQuad], w: usize, h: usize, bg: &[u8]) -> Vec<u8> {
        let mut img = bg.to_vec();
        for q in quads {
            let tex = q.texture.as_deref().and_then(|t| ui.tex.get(t.trim_start_matches("sr2ui:")));
            if q.texture.is_some() && tex.is_none() { continue; }
            let [x0, y0] = q.pos;
            let [qw, qh] = q.size;
            if qw.abs() < 1e-3 || qh.abs() < 1e-3 { continue; }
            let (cx, cy) = (x0 + qw * 0.5, y0 + qh * 0.5);
            let (c, sn) = (q.rotation.cos(), q.rotation.sin());
            let r = (qw * qw + qh * qh).sqrt() * 0.5 + 1.0;
            let (xa, xb) = (((cx - r).max(0.0)) as usize, ((cx + r).ceil().max(0.0) as usize).min(w));
            let (ya, yb) = (((cy - r).max(0.0)) as usize, ((cy + r).ceil().max(0.0) as usize).min(h));
            let (u0, v0, u1, v1) = (q.uv[0][0], q.uv[0][1], q.uv[2][0], q.uv[2][1]);
            let m = q.mask.params();
            for y in ya..yb {
                for x in xa..xb {
                    let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                    // inverse rotation into the quad frame
                    let (lx, ly) = (dx * c + dy * sn, -dx * sn + dy * c);
                    let (fx, fy) = (lx / qw + 0.5, ly / qh + 0.5);
                    if !(0.0..=1.0).contains(&fx) || !(0.0..=1.0).contains(&fy) { continue; }
                    let (ex, ey) = (fx * 2.0 - 1.0, fy * 2.0 - 1.0);
                    if m[0] > 0.5 && m[0] < 1.5 && ex * ex + ey * ey > 1.0 { continue; }
                    if m[0] > 1.5 {
                        let tau = std::f32::consts::TAU;
                        let a = ex.atan2(-ey).rem_euclid(tau);
                        let (s0, s1) = (m[1], m[2]);
                        let rel = (a - s0).rem_euclid(tau);
                        if rel > (s1 - s0) { continue; }
                    }
                    let mut col = q.colour;
                    if let Some(t) = tex {
                        let u = u0 + (u1 - u0) * fx;
                        let v = v0 + (v1 - v0) * fy;
                        let tx = ((u * t.w as f32).max(0.0) as usize).min(t.w as usize - 1);
                        let ty = ((v * t.h as f32).max(0.0) as usize).min(t.h as usize - 1);
                        let p = &t.rgba[(ty * t.w as usize + tx) * 4..][..4];
                        col = [col[0] * p[0] as f32 / 255.0, col[1] * p[1] as f32 / 255.0, col[2] * p[2] as f32 / 255.0, col[3] * p[3] as f32 / 255.0];
                    }
                    let o = (y * w + x) * 4;
                    for k in 0..3 { img[o + k] = (img[o + k] as f32 * (1.0 - col[3]) + col[k] * 255.0 * col[3]).clamp(0.0, 255.0) as u8; }
                }
            }
        }
        img
    }

    /// sr2ui59: retail HUD headless: full health, then hurt, help text, subtitle; shots to _engine_scratch/s59/shots.
    #[test]
    #[ignore]
    fn sr2ui59_hud() {
        let _ = env_logger::builder().is_test(true).filter_level(log::LevelFilter::Info).try_init();
        unsafe { std::env::set_var("STILWATER_SR2HUD60", "1"); }
        let Some(mut hud) = Hud59::open() else { println!("sr2ui59 hud: open failed"); return };
        let (w, h) = (1280usize, 720usize);
        let mut bg = vec![0u8; w * h * 4];
        for y in 0..h { for x in 0..w { let o = (y * w + x) * 4; let v = 70 + ((x / 40 + y / 40) % 2) as u8 * 25; bg[o] = v; bg[o + 1] = v + 15; bg[o + 2] = v + 30; bg[o + 3] = 255; } }
        let shot = |hud: &Hud59, name: &str| {
            let mut q = Vec::new();
            hud.draw(&mut q, w as f32, h as f32);
            let img = raster60(&hud.vint.ui.borrow(), &q, w, h, &bg);
            let dir = std::path::PathBuf::from("../../_engine_scratch/s60/shots");
            let _ = sr_render::save_png(&dir.join(format!("{name}.png")), w as u32, h as u32, &img);
            println!("sr2ui59 hud shot {name}: {} quads", q.len());
        };
        unsafe { std::env::set_var("STILWATER_SR2HUD60", "1"); }
        let mut st = HudIn { health_pct: 1.0, sprint_pct: 1.0, cash: 1250, show: true, ..Default::default() };
        for _ in 0..90 { hud.frame(1.0 / 60.0, &st); }
        shot(&hud, "h0_full");
        st.health_pct = 0.4; st.sprint_pct = 0.5; st.help = Some("Find Carlos and get out of the prison.".into());
        for _ in 0..90 { hud.frame(1.0 / 60.0, &st); }
        shot(&hud, "h1_hurt_help");
        st.show = false; st.help = None; st.subtitle = Some("Carlos: That looks like it healed nicely.".into());
        for _ in 0..60 { hud.frame(1.0 / 60.0, &st); }
        shot(&hud, "h2_subtitle");
        println!("sr2ui59 hud stubs: {:?}", hud.vint.host.stubbed());
        for e in hud.vint.host.errors().iter().take(20) { println!("sr2ui59 hud ERR {e}"); }
    }

    /// sr2hud60: dump the visible object tree of the HUD docs (name, kind, image, anchor, angles, alpha).
    #[test]
    #[ignore]
    fn sr2hud60_dump() {
        use crate::sr2_vint::{p, PV};
        let _ = env_logger::builder().is_test(true).filter_level(log::LevelFilter::Info).try_init();
        unsafe { std::env::set_var("STILWATER_SR2HUD60", "1"); }
        let Some(mut hud) = Hud59::open() else { println!("sr2hud60 dump: open failed"); return };
        let st = HudIn { health_pct: 0.4, sprint_pct: 1.0, cash: 1250, show: true, help: Some("Help".into()), ..Default::default() };
        let st0 = HudIn { health_pct: 1.0, ..st.clone() };
        for _ in 0..30 { hud.frame(1.0 / 60.0, &st0); }
        for _ in 0..120 { hud.frame(1.0 / 60.0, &st); }
        let u = hud.vint.ui.borrow();
        fn walk(u: &crate::sr2_vint::Ui, h: u32, d: usize, out: &mut String) {
            let Some(o) = u.obj(h) else { return };
            let vis = o.props.get(&p::VISIBLE).is_none_or(|v| !matches!(v, PV::B(false)));
            if !vis { out.push_str(&format!("{}{} [{:?}] HIDDEN\n", "  ".repeat(d), o.name, o.kind)); return; }
            if matches!(o.kind, crate::sr2_vint::Kind::Anim | crate::sr2_vint::Kind::Tween) { return; }
            let g = |k: u32| o.props.get(&k).map(|v| format!("{v:?}")).unwrap_or_default();
            out.push_str(&format!("{}{} [{:?}] img={} anc={} off={} sc={} a={} sa={} ea={} dep={} src={}\n", "  ".repeat(d), o.name, o.kind, g(p::IMAGE), g(p::ANCHOR), g(p::OFFSET), g(p::SCALE), g(p::ALPHA), g(p::START_ANGLE), g(p::END_ANGLE), g(p::DEPTH), g(p::SOURCE_SE)));
            for &c in &o.children { walk(u, c, d + 1, out); }
        }
        let mut out = String::new();
        // sr2hud60: every prop of a few objects (names from a candidate list, else crc hex)
        let names = "offset anchor scale tint image alpha visible depth rotation text_tag font text_scale render_mode auto_offset mask source_se source_nw tile tile_offset tile_size uv_scale angle start_angle end_angle blend blend_mode additive additive_alpha mask_mode is_mask stencil flip mirror image_crc clip_size clip_enabled cw ccw radius inner_radius".split(' ').map(|n| (crate::sr2_vint::vcrc(n), n)).collect::<std::collections::HashMap<u32, &str>>();
        for (i, o) in u.objs.iter().enumerate() {
            if !o.alive || !["mask_se", "w", "s", "n", "e", "bg_map", "game_map", "map_base_top", "health_bar_fill_0", "gang_noto_fill_0", "health_base", "reticules", "rings", "vignettes"].contains(&o.name.as_str()) { continue; }
            let mut ks: Vec<_> = o.props.iter().map(|(k, v)| format!("{}={v:?}", names.get(k).map(|s| s.to_string()).unwrap_or(format!("{k:#x}")))).collect();
            ks.sort();
            out.push_str(&format!("PROPS {i} {} [{:?}] {}\n", o.name, o.kind, ks.join(" ")));
        }
        for dc in u.docs.iter().filter(|d| d.alive) { out.push_str(&format!("DOC {}\n", dc.name)); walk(&u, dc.root, 1, &mut out); }
        let _ = std::fs::create_dir_all("../../_engine_scratch/s60");
        let _ = std::fs::write("../../_engine_scratch/s60/hud_tree.txt", &out);
        println!("sr2hud60 dump: {} lines, stubs {:?}", out.lines().count(), hud.vint.host.stubbed());
        for e in hud.vint.host.errors().iter().take(30) { println!("sr2hud60 ERR {e}"); }
    }

    /// sr2hud60: data for fitting the radar projection: ui_map_world_city downscaled to 512 + every city
    /// chunk's bounds (engine coords x = -retail x, from the _al.chunk_pc header like sr2_map::City::open).
    #[test]
    #[ignore]
    fn sr2hud60_mapfit() {
        let Some(hud) = Hud59::open() else { println!("sr2hud60 mapfit: open failed"); return };
        let mut u = hud.vint.ui.borrow_mut();
        let img = u.image("ui_map_world_city");
        println!("sr2hud60 mapfit: map img {img:?}");
        let _ = std::fs::create_dir_all("../../_engine_scratch/s60");
        if let Some(t) = u.tex.get("ui_map_world_city") {
            let (w, h) = (t.w as usize, t.h as usize);
            let k = (w / 512).max(1);
            let (ow, oh) = (w / k, h / k);
            let mut o = vec![0u8; ow * oh * 4];
            for y in 0..oh { for x in 0..ow { let s = ((y * k) * w + x * k) * 4; o[(y * ow + x) * 4..][..4].copy_from_slice(&t.rgba[s..s + 4]); } }
            let _ = sr_render::save_png(std::path::Path::new("../../_engine_scratch/s60/map512.png"), ow as u32, oh as u32, &o);
            println!("sr2hud60 mapfit: map {w}x{h} -> {ow}x{oh}");
        }
        let Some(root) = sr_formats::sr2_vpp::find_sr2_install() else { return };
        let Ok(a) = sr_formats::sr2_vpp::Sr2Vpp::open(root.join("city_load.vpp_pc")) else { return };
        let mut txt = String::new();
        for e in &a.entries {
            let Some(stem) = e.name.strip_suffix("_al.chunk_pc") else { continue };
            let Ok(b) = a.read(e) else { continue };
            let Some(b) = b.get(212..236) else { continue };
            let f = |i: usize| f32::from_le_bytes(b[i..i + 4].try_into().unwrap());
            txt.push_str(&format!("{stem} {} {} {} {} {} {}\n", f(0), f(4), f(8), f(12), f(16), f(20)));
        }
        let _ = std::fs::write("../../_engine_scratch/s60/chunks.txt", &txt);
        // navpoints of every city mission start / store (all on land): retail coords
        let mut nv = String::new();
        for vpp in ["common.vpp_pc", "patch.vpp_pc", "misc.vpp_pc"] {
            let Ok(c) = sr_formats::sr2_vpp::Sr2Vpp::open(root.join(vpp)) else { continue };
            for e in c.entries.iter().filter(|e| e.name.ends_with(".cts")) {
                let Ok(b) = c.read(e) else { continue };
                let Ok(cs) = sr_cutscene::parse(&b) else { continue };
                for n in cs.scene().navpoints.iter() { if let Some(p) = n.position { nv.push_str(&format!("{} {} {} {} {}\n", n.name.replace(' ', "_"), p.x, p.y, p.z, e.name)); } }
            }
        }
        let _ = std::fs::write("../../_engine_scratch/s60/navs.txt", &nv);
        println!("sr2hud60 mapfit: {} navs", nv.lines().count());
        println!("sr2hud60 mapfit: {} chunks", txt.lines().count());
    }

    /// dialog61: dump retail mission-UI data (tutorial / completion / pause tables + vint/lua) to _engine_scratch/s61/dlg.
    #[test]
    #[ignore]
    fn dialog61_dump() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("dialog61 dump: no install"); return };
        let dir = std::path::PathBuf::from("../../_engine_scratch/s61/dlg");
        let _ = std::fs::create_dir_all(&dir);
        let keys = ["tut", "complet", "pause", "mission", "objective", "ingame_effect", "marker", "msn_", "fade"];
        let mut list = String::new();
        for v in &inst.vpps {
            let vn = v.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            for e in &v.entries {
                let n = e.name.to_ascii_lowercase();
                if keys.iter().any(|k| n.contains(k)) {
                    list.push_str(&format!("{vn}\t{}\t{}\n", e.name, e.size));
                    if (n.ends_with(".xtbl") || n.ends_with(".lua") || n.ends_with(".vint_doc")) && e.size < 2_000_000 && let Some(b) = inst.read(&e.name) { let _ = std::fs::write(dir.join(&e.name), b); }
                }
            }
        }
        let _ = std::fs::write(dir.join("_list.txt"), &list);
        println!("dialog61 dump: {} lines", list.lines().count());
    }

    /// ui62: retail tutorial popup + completion screens headless -> _engine_scratch/s62/ui62/*.png + string probe.
    #[test]
    #[ignore]
    fn ui62_shots() {
        let _ = env_logger::builder().is_test(true).filter_level(log::LevelFilter::Info).try_init();
        let Some(mut hud) = Hud59::open() else { println!("ui62: open failed"); return };
        let (w, h) = (1280usize, 720usize);
        let mut bg = vec![0u8; w * h * 4];
        for y in 0..h { for x in 0..w { let o = (y * w + x) * 4; let v = 70 + ((x / 40 + y / 40) % 2) as u8 * 25; bg[o] = v; bg[o + 1] = v + 15; bg[o + 2] = v + 30; bg[o + 3] = 255; } }
        let dir = std::path::PathBuf::from("../../_engine_scratch/s62/ui62");
        let _ = std::fs::create_dir_all(&dir);
        {
            let u = hud.vint.ui.borrow();
            for t in ["TUT_CONTINUE_MSG", "TUT_TITLE_COMBAT", "TUT_COMBAT_MELEE_1", "TUT_COMBAT_MELEE_2", "TUT_TITLE_AUTOSAVE", "TUT_AUTOSAVE_GAME", "TUT_TITLE_SPRINT", "TUT_SPRINT", "TUT_TITLE_MINIMAP", "TUT_MINIMAP", "TUT_TITLE_COMBAT_WEAPONS", "TUT_COMBAT_WEAPONS", "TUT_TITLE_COMBAT_RANGED", "TUT_COMBAT_RANGED", "TUT_TITLE_HEALTH_SPRINT_METER", "TUT_HEALTH_SPRINT_METER", "COMPLETION_MISSION_NUMBER", "COMPLETION_MISSION_COMPLETE", "COMPLETION_MISSION_FAILED", "GANG_SAINTS", "COMPLETION_CONTINUE", "COMPLETION_RESTART_CHECKPOINT", "COMPLETION_RESTART_BEGINNING", "tss01", "tss01_name", "msn_tss01_name", "mission_name_tss01", "msn_tss01", "TSS01", "msn_tss01_carlos_died", "tss01_carlos_died", "MENU_PAUSE", "PAUSE_MENU_TITLE"] {
                println!("ui62 str {t} = {:?}", u.strings.get(&crate::sr2_vint::vcrc(t)));
            }
        }
        let shot = |hud: &Hud59, name: &str| {
            let mut q = Vec::new();
            hud.draw(&mut q, w as f32, h as f32);
            let img = raster60(&hud.vint.ui.borrow(), &q, w, h, &bg);
            let _ = sr_render::save_png(&dir.join(format!("{name}.png")), w as u32, h as u32, &img);
            println!("ui62 shot {name}: {} quads open {}", q.len(), ui62_open());
        };
        let mut u = Ui62::default();
        let st = HudIn { health_pct: 1.0, sprint_pct: 1.0, cash: 0, show: true, ..Default::default() };
        let mut run = |hud: &mut Hud59, u: &mut Ui62, secs: f32, gp: bool| { for _ in 0..(secs * 60.0) as usize { hud.frame(1.0 / 60.0, &st); ui62_frame(hud, u, 1.0 / 60.0, gp); } };
        run(&mut hud, &mut u, 1.0, true);
        assert!(tutorial62("combat"));
        run(&mut hud, &mut u, 1.5, true);
        shot(&hud, "t1_combat");
        hud.vint.input("pause");
        run(&mut hud, &mut u, 1.0, true);
        shot(&hud, "t2_combat2");
        hud.vint.input("pause");
        run(&mut hud, &mut u, 1.0, true);
        shot(&hud, "t3_closed");
        tutorial62("health_sprint_meter");
        run(&mut hud, &mut u, 1.5, true);
        shot(&hud, "t4_health");
        hud.vint.input("pause");
        run(&mut hud, &mut u, 0.5, true);
        mission_end62(false, "tss01", "msn_tss01_carlos_died");
        for (i, s) in [1.0f32, 2.5, 5.0].iter().enumerate() { run(&mut hud, &mut u, if i == 0 { *s } else { *s - [1.0f32, 2.5, 5.0][i - 1] }, true); shot(&hud, &format!("c{}_fail", i + 1)); }
        hud.vint.input("select");
        run(&mut hud, &mut u, 3.0, true);
        println!("ui62 completion result {}", take_completion62());
        shot(&hud, "c4_after_retry");
        mission_end62(true, "tss01", "");
        run(&mut hud, &mut u, 1.0, false);
        println!("ui62 success waits in cutscene: open {}", ui62_open());
        for (i, s) in [1.5f32, 4.0, 8.0].iter().enumerate() { run(&mut hud, &mut u, if i == 0 { *s } else { *s - [1.5f32, 4.0, 8.0][i - 1] }, true); shot(&hud, &format!("s{}_success", i + 1)); }
        {
            let names = "offset anchor scale tint image alpha visible depth rotation text_tag auto_offset source_se image_crc".split(' ').map(|n| (crate::sr2_vint::vcrc(n), n)).collect::<std::collections::HashMap<u32, &str>>();
            let mut ui = hud.vint.ui.borrow_mut();
            let d = ui.doc_find("completion");
            for n in ["thing_image", "btn_1", "tip_1", "btn_2", "tip_2", "tips", "unlock"] {
                let hh = ui.find(n, 0, d);
                let Some(o) = ui.obj(hh).cloned() else { println!("ui62 obj {n}: none"); continue };
                let mut ks: Vec<_> = o.props.iter().map(|(k, v)| format!("{}={v:?}", names.get(k).map(|s| s.to_string()).unwrap_or(format!("{k:#x}")))).collect();
                ks.sort();
                let img = o.props.get(&crate::sr2_vint::p::IMAGE).and_then(|v| if let crate::sr2_vint::PV::S(s) = v { Some(s.clone()) } else { None });
                let im = img.as_ref().and_then(|i| ui.image(i)).map(|i| (i.tex, i.rect));
                println!("ui62 obj {n} [{:?}] {} img {im:?} size {:?}", o.kind, ks.join(" "), ui.unscaled_size(hh));
            }
        }
        hud.vint.input("select");
        run(&mut hud, &mut u, 1.0, true);
        hud.vint.input("select");
        run(&mut hud, &mut u, 3.0, true);
        println!("ui62 completion result {}", take_completion62());
        shot(&hud, "s4_after");
        println!("ui62 stubs: {:?}", hud.vint.host.stubbed());
        for e in hud.vint.host.errors().iter().take(30) { println!("ui62 ERR {e}"); }
    }

    /// ui62: probe retail data: completion wall/news pegs, missions.xtbl, mission name strings.
    #[test]
    #[ignore]
    fn ui62_probe() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { return };
        let dir = std::path::PathBuf::from("../../_engine_scratch/s62/ui62");
        let _ = std::fs::create_dir_all(&dir);
        for v in &inst.vpps {
            let vn = v.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            for e in &v.entries {
                let n = e.name.to_ascii_lowercase();
                if n.contains("_c_wall") || n.contains("_c_news") || n.contains("ui_ct_") || (n.starts_with("missions") && n.ends_with(".xtbl")) || n.contains("pause") { println!("ui62 probe {vn} {} {}", e.name, e.size); }
                if n == "missions.xtbl" && let Ok(b) = v.read(e) { let _ = std::fs::write(dir.join("missions.xtbl"), b); }
                if n.ends_with(".peg_pc") && (n.contains("c_wall_saints") || n.contains("c_news_tss01")) && let Ok(d) = v.read(e) {
                    println!("ui62 probe   peg {} {:02x?} -> {:?}", e.name, &d[..d.len().min(96)], sr_formats::sr2_peg::parse(&d).map(|pg| pg.entries.iter().map(|b| (b.name.clone(), b.width, b.height)).collect::<Vec<_>>()));
                }
            }
        }
        if let Some(d) = inst.read("bitmap_sheets.xtbl") { for l in String::from_utf8_lossy(&d).lines().collect::<Vec<_>>().windows(3) { if l[0].contains("ui_ct_wall") || l[0].contains("ui_ct_news_tss") { println!("ui62 probe sheet {} | {} | {}", l[0].trim(), l[1].trim(), l[2].trim()); } } }
        let mut strings = std::collections::HashMap::new();
        for f in ["static_US.le_strings", "platform_PC_US.le_strings"] { if let Some(d) = inst.read(f) { crate::sr2_cutscene::load_le_strings(&d, &mut strings); } }
        for (k, v) in &strings { let l = v.to_ascii_lowercase(); if l.contains("jail") || l.contains("prison break") || l.contains("escape") && l.len() < 30 { println!("ui62 probe str {k:#010x} {v:?}"); } }
    }

    /// hud93: completion success/failure screens + low-health vignette headless at several window sizes, HUD93 off (a) / on (b)
    /// -> _engine_scratch/s93/hud93/t/*.png, plus the completion doc object tree and a quad dump (which bitmaps cover93 scales).
    #[test]
    #[ignore]
    fn hud93_shots() { // hud93
        let _ = env_logger::builder().is_test(true).filter_level(log::LevelFilter::Info).try_init();
        let dir = std::path::PathBuf::from("../../_engine_scratch/s93/hud93/t");
        let _ = std::fs::create_dir_all(&dir);
        let names = "offset anchor scale tint image alpha visible depth rotation text_tag auto_offset source_se image_crc clip_size clip_enabled tile".split(' ').map(|n| (crate::sr2_vint::vcrc(n), n)).collect::<std::collections::HashMap<u32, &str>>();
        for (case, ok) in [("succ", true), ("fail", false)] {
            let Some(mut hud) = Hud59::open() else { println!("hud93: open failed"); return };
            let mut u = Ui62::default();
            let st = HudIn { health_pct: 1.0, sprint_pct: 1.0, cash: 0, show: true, ..Default::default() };
            let mut run = |hud: &mut Hud59, u: &mut Ui62, secs: f32, gp: bool| { for _ in 0..(secs * 60.0) as usize { hud.frame(1.0 / 60.0, &st); ui62_frame(hud, u, 1.0 / 60.0, gp); } };
            run(&mut hud, &mut u, 1.0, true);
            mission_end62(ok, "tss01", if ok { "" } else { "msn_tss01_carlos_died" });
            run(&mut hud, &mut u, if ok { 6.0 } else { 4.0 }, true);
            if ok {
                let ui = hud.vint.ui.borrow();
                let d = ui.doc_find("completion");
                let root = ui.docs.get(d.saturating_sub(1) as usize).map(|x| x.root).unwrap_or(0);
                fn walk(ui: &crate::sr2_vint::Ui, h: u32, dep: usize, names: &std::collections::HashMap<u32, &str>) {
                    let Some(o) = ui.obj(h) else { return };
                    if dep > 7 { return; }
                    let mut ks: Vec<_> = o.props.iter().filter(|(k, _)| names.contains_key(k)).map(|(k, v)| format!("{}={v:?}", names[k])).collect();
                    ks.sort();
                    println!("hud93 tree {}{} [{:?}] {}", "  ".repeat(dep), o.name, o.kind, ks.join(" "));
                    for &c in &o.children { walk(ui, c, dep + 1, names); }
                }
                walk(&ui, root, 0, &names);
            }
            for (sw, sh) in [(1919usize, 1010usize), (1280, 720), (2560, 1080), (1024, 768), (1920, 1200)] {
                let mut bg = vec![0u8; sw * sh * 4];
                for y in 0..sh { for x in 0..sw { let o = (y * sw + x) * 4; let v = 40 + ((x / 40 + y / 40) % 2) as u8 * 25; bg[o] = 20; bg[o + 1] = v + 60; bg[o + 2] = 20; bg[o + 3] = 255; } }
                for (ab, on) in [("a", false), ("b", true)] {
                    crate::sr2_vint::HUD93_TEST.with(|c| c.set(Some(on)));
                    let dump = sw == 1919 && on;
                    if dump { unsafe { std::env::set_var("STILWATER_SR2PCRUI60_DUMP", "1"); } }
                    let mut q = Vec::new();
                    hud.draw(&mut q, sw as f32, sh as f32);
                    if dump { unsafe { std::env::remove_var("STILWATER_SR2PCRUI60_DUMP"); } }
                    let img = raster60(&hud.vint.ui.borrow(), &q, sw, sh, &bg);
                    let _ = sr_render::save_png(&dir.join(format!("{case}_{sw}x{sh}_{ab}.png")), sw as u32, sh as u32, &img);
                }
            }
            crate::sr2_vint::HUD93_TEST.with(|c| c.set(None));
            println!("hud93 {case} done, open {}", ui62_open());
        }
        // low-health vignette (hud.lua hud_vignette_fade) at the user's 1919x1010
        let Some(mut hud) = Hud59::open() else { return };
        let st = HudIn { health_pct: 0.12, sprint_pct: 1.0, cash: 0, show: true, ..Default::default() };
        for _ in 0..180 { hud.frame(1.0 / 60.0, &st); }
        for (sw, sh) in [(1919usize, 1010usize), (2560, 1080), (1024, 768)] {
            let mut bg = vec![0u8; sw * sh * 4];
            for y in 0..sh { for x in 0..sw { let o = (y * sw + x) * 4; let v = 40 + ((x / 40 + y / 40) % 2) as u8 * 25; bg[o] = 20; bg[o + 1] = v + 60; bg[o + 2] = 20; bg[o + 3] = 255; } }
            for (ab, on) in [("a", false), ("b", true)] {
                crate::sr2_vint::HUD93_TEST.with(|c| c.set(Some(on)));
                if sw == 1919 && on { unsafe { std::env::set_var("STILWATER_SR2PCRUI60_DUMP", "1"); } }
                let mut q = Vec::new();
                hud.draw(&mut q, sw as f32, sh as f32);
                unsafe { std::env::remove_var("STILWATER_SR2PCRUI60_DUMP"); }
                let img = raster60(&hud.vint.ui.borrow(), &q, sw, sh, &bg);
                let _ = sr_render::save_png(&dir.join(format!("hurt_{sw}x{sh}_{ab}.png")), sw as u32, sh as u32, &img);
            }
        }
        crate::sr2_vint::HUD93_TEST.with(|c| c.set(None));
    }
}
