// SPDX-License-Identifier: Apache-2.0
//! sr2ui59: the retail SR2 player creation screen (pcr01.vint_doc + pcr01.lua + menu_base) on the
//! vint runtime (sr2_vint.rs). This file holds the `pcr_*` game natives pcr01.lua calls, backed by
//! the same retail tables the old debug creator used (sr2_creator::load_lists) and editing a Sr2Look.
//! Switch: STILWATER_SR2UI59=0 = old debug panel.
//!
//! GUESSED / not wired yet: figure presets (regional presets) map to body fat/muscle sliders,
//! make-up and movement styles report empty lists, eye colour + voice are kept but not shown on the model.

use crate::sr2_creator::{Lists, Opt};
use crate::sr2_player::Sr2Look;
use crate::sr2_vint::VintHost;
use mlua::{MultiValue, Value};
use std::cell::RefCell;
use std::collections::HashMap; // sr2pcrui60
use std::rc::Rc;
use std::sync::Arc;

pub(crate) fn on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(on_raw146); } on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn on_raw146() -> bool { std::env::var("STILWATER_SR2UI59").map_or(true, |v| v.trim() != "0") }
/// slider64: creator sliders follow the mouse 1:1 (drag the thumb, click the track to jump). STILWATER_SLIDER64=0 = old 10 px/step drag.
pub(crate) fn slider64_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(slider64_on_raw146); } slider64_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn slider64_on_raw146() -> bool { std::env::var("STILWATER_SLIDER64").map_or(true, |v| v.trim() != "0") }
/// polish65 SLIDER65: colour grids (type 4) follow the mouse (hover/drag highlights a swatch, release selects, wheel
/// scrolls the grid rows) + wheel over a number slider's bar nudges it. STILWATER_SLIDER65=0 = old (s64).
pub(crate) fn slider65_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(slider65_on_raw146); } slider65_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn slider65_on_raw146() -> bool { std::env::var("STILWATER_SLIDER65").map_or(true, |v| v.trim() != "0") }

const RACES: [&str; 4] = ["white", "black", "hispanic", "asian"];
const HAIR_AREAS: [&[&str]; 5] = [&["head hair"], &["mustache"], &["beard", "5 o-clock shadow"], &["sideburns"], &["eyebrows"]];

pub(crate) struct PcrState {
    pub lists: Lists,
    pub look: Sr2Look,
    pub orig: Sr2Look,
    pub figure: String,
    pub eye: i64,
    pub voice: i64,
    pub changed: bool,
    /// set when pcr01 unloads itself (exit confirmed)
    pub finished: bool,
    eye_colors: Vec<String>,
    /// sr2pcrui60: make-up area being edited, chosen movement styles (group -> id; not applied to the player yet)
    makeup_area60: i64,
    anims60: HashMap<String, String>,
}

impl PcrState {
    fn preset(&self) -> Option<&crate::sr2_wear::Preset> {
        self.lists.presets.iter().find(|p| p.name.eq_ignore_ascii_case(&self.look.preset)).or(self.lists.presets.first())
    }
    fn female(&self) -> bool { self.preset().is_some_and(|p| p.female) }
    fn race(&self) -> String { self.look.preset.split('_').nth(1).unwrap_or("white").to_string() }
    fn fits(&self, o: &Opt) -> bool { o.g == 'u' || (o.g == 'w') == self.female() }
    fn area_items(&self, area: usize) -> Vec<Opt> {
        let slots = HAIR_AREAS.get(area).copied().unwrap_or(&[]);
        let src = if area == 0 { &self.lists.hair } else if area == 4 { &self.lists.brows } else { &self.lists.facial };
        src.iter().filter(|o| self.fits(o) && slots.iter().any(|s| o.slot.eq_ignore_ascii_case(s))).cloned().collect()
    }
    fn facial(&self) -> Vec<String> {
        self.look.facial.clone().unwrap_or_else(|| self.preset().map(|p| p.facial.clone()).unwrap_or_default())
    }
    /// current item index in the area list (-1 = none / bald)
    fn hair_item(&self, area: usize) -> i64 {
        let items = self.area_items(area);
        if area == 0 {
            let cur = match self.look.hair.as_str() { "" => self.preset().map(|p| p.hair.clone()).unwrap_or_default(), "-" => String::new(), h => h.to_string() };
            return items.iter().position(|o| o.item.eq_ignore_ascii_case(&cur)).map_or(-1, |i| i as i64);
        }
        let f = self.facial();
        items.iter().position(|o| f.iter().any(|x| x.eq_ignore_ascii_case(&o.item))).map_or(-1, |i| i as i64)
    }
    fn hair_color_idx(&self) -> i64 {
        let hc = if self.look.hair_color.is_empty() { self.preset().map(|p| p.hair_color.clone()).unwrap_or_default() } else { self.look.hair_color.clone() };
        self.lists.hair_colors.iter().position(|s| s.eq_ignore_ascii_case(&hc)).map_or(0, |i| i as i64)
    }
    fn set_hair(&mut self, area: usize, item: i64, color: i64) {
        let items = self.area_items(area);
        if color >= 0 && let Some(c) = self.lists.hair_colors.get(color as usize) { self.look.hair_color = c.clone(); }
        if area == 0 {
            self.look.hair = if item < 0 { "-".into() } else { items.get(item as usize).map(|o| o.item.clone()).unwrap_or_default() };
            return;
        }
        let mut f: Vec<String> = self.facial().into_iter().filter(|x| !items.iter().any(|o| o.item.eq_ignore_ascii_case(x))).collect();
        if item >= 0 && let Some(o) = items.get(item as usize) { f.push(o.item.clone()); }
        self.look.facial = Some(f);
    }
    fn morph(&self, id: &str) -> f32 {
        let id = id.to_ascii_lowercase();
        if let Some((_, v)) = self.look.sliders.iter().find(|(n, _)| *n == id) { return *v; }
        if id == "body gender" && crate::sr2_morph60::on() { return crate::sr2_morph60::default_gender(self.female()); } // sr2morph60
        if id == "body gender" { return if self.female() { 1.0 } else { 0.0 }; }
        if let Some(p) = self.preset() && let Some((_, v)) = p.morphs.iter().find(|(n, _)| n.eq_ignore_ascii_case(&id)) { return *v; }
        self.lists.sliders.iter().find(|s| s.name == id).map_or(0.5, |s| s.initial)
    }
    fn set_morph(&mut self, id: &str, v: f32) {
        let id = id.to_ascii_lowercase();
        let v = (v.clamp(0.0, 1.0) * 100.0).round() / 100.0;
        if id == "body gender" && !crate::sr2_morph60::on() { // sr2morph60: on = plain morph value (retail), no preset switch
            // retail gender slider: our bodies are per gender preset -> switch preset past the middle (GUESSED)
            let fem = v >= 0.5;
            if fem != self.female() { let r = self.race(); self.apply_preset(&format!("{}_{r}", if fem { "female" } else { "male" })); }
            return;
        }
        match self.look.sliders.iter_mut().find(|(n, _)| *n == id) { Some(x) => x.1 = v, None => self.look.sliders.push((id, v)) }
    }
    fn apply_preset(&mut self, name: &str) {
        let gender_change = name.starts_with("female") != self.female();
        self.look.preset = name.to_ascii_lowercase();
        self.look.skin.clear();
        self.look.hair.clear();
        self.look.hair_color.clear();
        self.look.facial = None;
        self.look.sliders.retain(|(n, _)| !RACES.contains(&n.as_str()));
        if gender_change { self.look.clothes.clear(); }
    }
    /// GUESSED figure presets -> (body fat, body muscle)
    fn apply_figure(&mut self, figure: &str) {
        let f = figure.rsplit('_').next().unwrap_or(figure).to_ascii_lowercase();
        // sr2morph60: retail player_regional_presets.xtbl (gender_figure -> body gender/fat/muscle)
        if crate::sr2_morph60::on() && let Some(m) = crate::sr2_morph60::regional(&format!("{}_{f}", if self.female() { "female" } else { "male" })) {
            self.figure = f;
            for (n, v) in m { self.set_morph(&n, v); }
            return;
        }
        let (fat, mus) = match f.as_str() {
            "slender" => (0.2, 0.3), "overweight" => (0.75, 0.4), "athletic" => (0.25, 0.7), "emaciated" => (0.0, 0.0),
            "obese" => (1.0, 0.3), "bodybuilder" => (0.3, 0.9), "huge" => (0.8, 1.0), _ => (0.5, 0.5),
        };
        self.figure = f;
        self.set_morph("body fat", fat);
        self.set_morph("body muscle", mus);
    }
}

fn s(lua: &mlua::Lua, t: &str) -> Value { lua.create_string(t).map(Value::String).unwrap_or(Value::Nil) }
fn num(v: Option<&Value>) -> Option<f64> { match v? { Value::Integer(i) => Some(*i as f64), Value::Number(n) => Some(*n), _ => None } }
fn vstr(v: Option<&Value>) -> String { match v { Some(Value::String(s)) => s.to_string_lossy().to_string(), _ => String::new() } }
fn ret(v: impl IntoIterator<Item = Value>) -> mlua::Result<MultiValue> { Ok(MultiValue::from_iter(v)) }
fn call(lua: &mlua::Lua, f: &str, args: Vec<Value>) {
    if let Ok(Value::Function(fun)) = lua.globals().raw_get::<Value>(f) && let Err(e) = fun.call::<MultiValue>(MultiValue::from_iter(args)) { log::warn!("sr2ui59 pcr cb {f}: {e}"); }
}

/// Retail creator screen: vint host running pcr01 + the natives.
pub(crate) struct PcrUi {
    pub vint: VintHost,
    pub st: Rc<RefCell<PcrState>>,
    held: Vec<(String, winit::keyboard::KeyCode, f32)>,
    /// QA: STILWATER_SR2UI59_QA="2:scroll_right,3.5:nav_down,..." (seconds since open : event)
    qa: Vec<(f32, String)>,
    clock: f32,
    /// mouse63: cursor, held left button, drag started on a menu row (slider drag) / on the 3D view (rotate)
    m63: Mouse63,
    /// slider64: vint -> window scale of the last draw (1280x720 letterboxed)
    s64: std::cell::Cell<f32>,
}

/// mouse63: SR2 PC creator mouse state (retail hint bar: mouse = ZOOM/ROTATE; rows/tabs clickable).
#[derive(Default)]
pub(crate) struct Mouse63 {
    pos: [f32; 2],
    lmb: bool,
    on_ui: bool,
    acc: f32,
    /// radians of character spin from dragging the 3D view, taken by the creator each frame
    pub spin: f32,
    /// tab clicked (index, seconds left): one scroll step per frame while menu_base is not mid-transition
    tab_goal: Option<(i64, f32)>,
    /// slider64: number-slider drag (cursor x at grab, value at grab, window px per 0..1)
    drag64: Option<(f32, f32, f32)>,
    /// polish65: left button went down on a colour grid (release over a swatch = select)
    grid65: bool,
}

/// slider64: the highlighted row's slider (type 2 num / 3 text), its value and on-screen rects.
struct Slider64 { ty: i64, cur: f32, tw: f32, ctrl: Option<[f32; 4]>, thumb: Option<[f32; 4]> }

/// polish65: the highlighted colour grid: highlighted swatch index, rows, current row, visible swatches (index, screen rect).
struct Grid65 { cur: i64, total_rows: i64, cur_row: i64, sw: Vec<(i64, [f32; 4])> }

/// mouse63: layout helpers run inside the retail menu_base Lua (reads Menu_active / Menu_option_labels / Menu_horz_active).
const MOUSE63_LUA: &str = r#"
function __mouse63_layout()
  local t = { rows = {}, tabs = {}, hl = -1, hl_type = -1, bar = 0, tab = -1 }
  if Menu_active ~= nil and Menu_active ~= 0 and Menu_option_labels ~= nil then
    t.hl = Menu_active.highlighted_item or -1
    if Menu_active[t.hl] ~= nil then t.hl_type = Menu_active[t.hl].type or -1 end
    if Menu_option_labels.hl_bar ~= nil then t.bar = Menu_option_labels.hl_bar end
    local first = Menu_active.first_vis_item or 0
    local maxr = Menu_option_labels.max_rows or 0
    for i = 0, maxr - 1 do
      local it = first + i
      if it >= (Menu_active.num_items or 0) then break end
      local l = Menu_option_labels[i]
      if l ~= nil and l.label_h ~= nil then t.rows[#t.rows + 1] = { it, l.label_h, (Menu_active[it] ~= nil and Menu_active[it].disabled == true), (l.control ~= nil and l.control.grp_h) or 0 } end
    end
  end
  if Menu_horz_active ~= nil and Menu_horz_active ~= 0 then
    t.tab = Menu_horz_active.current_selection or -1
    for i = 0, (Menu_horz_active.num_items or 0) - 1 do
      if Menu_horz_active[i] ~= nil and Menu_horz_active[i].label_h ~= nil then t.tabs[#t.tabs + 1] = { i, Menu_horz_active[i].label_h } end
    end
  end
  return t
end
function __mouse63_hl(item)
  if Menu_active == nil or Menu_active == 0 or menu_input_is_blocked() == true then return false end
  if item == Menu_active.highlighted_item or Menu_active[item] == nil or Menu_active[item].disabled == true then return false end
  if Menu_active.num_items ~= nil and Menu_active.num_items > 0 then
    local cb = Menu_control_callbacks[Menu_active[Menu_active.highlighted_item].type]
    if cb ~= nil and cb.on_nav_up ~= nil then return false end
  end
  menu_update_nav_bar(item)
  audio_play(Menu_sound_item_nav)
  if Menu_active.on_nav ~= nil then Menu_active.on_nav(Menu_active) end
  return true
end
-- slider64: highlighted row's slider control (retail menu_num_slider_update_value: thumb left = 30 + (183 - thumb_width) * cur_value)
function __slider64_info()
  if Menu_active == nil or Menu_active == 0 then return nil end
  local it = Menu_active.highlighted_item
  local d = Menu_active[it]
  if d == nil then return nil end
  local l = Menu_option_labels[it - (Menu_active.first_vis_item or 0)]
  if l == nil or l.control == nil or l.control.grp_h == nil then return nil end
  local th = 0
  if d.type == MENU_ITEM_TYPE_NUM_SLIDER then th = vint_object_find("all_thumbs", l.control.grp_h) or 0 end
  return { d.type or -1, d.cur_value or 0, d.thumb_width or 0, l.control.grp_h, th }
end
function __slider64_set(v)
  if Menu_active == nil or Menu_active == 0 or menu_input_is_blocked() == true then return false end
  local it = Menu_active.highlighted_item
  local d = Menu_active[it]
  local l = Menu_option_labels[it - (Menu_active.first_vis_item or 0)]
  if d == nil or l == nil or l.control == nil or d.type ~= MENU_ITEM_TYPE_NUM_SLIDER then return false end
  if v < 0 then v = 0 elseif v > 1 then v = 1 end
  local old = d.cur_value or 0
  if math.abs(v - old) < 0.0005 then return true end
  d.cur_value = v
  -- retail plays the value tick per 0.01 step; one tick per 5 % while dragging
  if math.floor(v * 20) ~= math.floor(old * 20) then audio_play(Menu_sound_value_nav) end
  menu_num_slider_update_value(l, d)
  return true
end

-- polish65: colour grid (MENU_ITEM_TYPE_GRID) of the highlighted item: { cur_idx, total_rows, cur_row, {idx, swatch_h}... }
function __grid65_info()
  if Menu_active == nil or Menu_active == 0 then return nil end
  local d = Menu_active[Menu_active.highlighted_item]
  if d == nil or d.type ~= MENU_ITEM_TYPE_GRID or d.swatches == nil or d.num_cols == nil then return nil end
  local t = { (d.cur_row or 0) * d.num_cols + (d.cur_col or 0), d.total_rows or 0, d.cur_row or 0, {} }
  for i = 0, (d.swatches.num_swatches or 0) - 1 do
    local sw = d.swatches[i]
    if sw ~= nil and sw.swatch_h ~= nil then local n = t[4]; n[#n + 1] = { i, sw.swatch_h } end
  end
  return t
end
-- polish65: highlight swatch idx like retail menu_grid_nav_* (sound + on_nav live preview). noscroll: refuse when the
-- grid would scroll (hover must not run the grid away under a still cursor). Returns true when it moved.
function __grid65_hl(idx, noscroll)
  if Menu_active == nil or Menu_active == 0 or menu_input_is_blocked() == true then return false end
  local it = Menu_active.highlighted_item
  local d = Menu_active[it]
  if d == nil or d.type ~= MENU_ITEM_TYPE_GRID or d.swatches == nil then return false end
  if idx < 0 or idx >= d.swatches.num_swatches then return false end
  local row = floor(idx / d.num_cols)
  local col = idx - row * d.num_cols
  if row == d.cur_row and col == d.cur_col then return false end
  if noscroll == true then
    local f = d.first_vis_row or 0
    local v = d.visible_rows or 0
    local scroll = false
    if row < 2 then scroll = f ~= 0
    elseif row >= d.total_rows - 1 then scroll = f ~= d.total_rows - v
    elseif row < f + 1 or row >= f + v - 1 then scroll = true end
    if scroll then return false end
  end
  local old_row = d.cur_row
  menu_grid_update_highlighted(d, col, row)
  if row ~= old_row then audio_play(Menu_sound_item_nav) else audio_play(Menu_sound_value_nav) end
  if d.on_nav ~= nil then d.on_nav(Menu_option_labels[it - (Menu_active.first_vis_item or 0)], d) end
  return true
end
"#;

struct Layout63 { rows: Vec<(i64, [f32; 4], bool)>, tabs: Vec<(i64, [f32; 4])>, hl: i64, hl_type: i64, tab: i64, ctrl_x1: f32 }

impl PcrUi {
    pub(crate) fn open(look: Sr2Look) -> anyhow::Result<PcrUi> {
        let inst = Arc::new(sr_formats::sr2_tables::Sr2Install::find_default().ok_or_else(|| anyhow::anyhow!("no SR2 install"))?);
        let vint = VintHost::new(inst.clone())?;
        let mut eye_colors = Vec::new();
        for t in ["player_creation_eye_colors", "player_creation_eye_color", "eye_colors"] {
            if let Ok(x) = inst.xtbl(t) { eye_colors = x.records().iter().filter_map(|r| r.str("Name").map(String::from)).collect(); break; }
        }
        // sr2morph60: eye colours = 'human eyes' variants, current from look.eye / preset; voice from look / preset
        let (mut eye, mut voice) = (0, 0);
        if crate::sr2_morph60::on() {
            if eye_colors.is_empty() { eye_colors = crate::sr2_morph60::eye_colors(&inst).into_iter().map(|x| x.0).collect(); }
            let pv = crate::sr2_player::preset(&inst, &look.preset).map(|p| p.eye_variant).unwrap_or_default();
            let cur = if look.eye.is_empty() { pv } else { look.eye.clone() };
            eye = eye_colors.iter().position(|e| e.eq_ignore_ascii_case(&cur)).unwrap_or(0) as i64;
            voice = look.voice.unwrap_or_else(|| crate::sr2_morph60::default_voice(&look.preset));
        }
        let st = Rc::new(RefCell::new(PcrState { lists: crate::sr2_creator::load_lists(), orig: look.clone(), look, figure: String::new(), eye, voice, changed: false, finished: false, eye_colors, makeup_area60: -1, anims60: HashMap::new() }));
        install(&vint, st.clone()).map_err(|e| anyhow::anyhow!("pcr natives: {e}"))?;
        crate::sr2_pose90::open90(st.borrow().voice); // pose90
        // dialog_box (retail confirmation popups) first, then the creator
        let dlg = vint.load("dialog_box");
        if dlg == 0 {
            let _ = vint.host.lua().load("DIALOG_ACTION_CLOSE = 2 DIALOG_RESULT_YES = 0 DIALOG_RESULT_NO = 1 function dialog_box_confirmation(h, b, cb) _G[cb](0, 2) end function dialog_box_open(h, b, o, cb) _G[cb](0, 2) end").exec();
        }
        let d = vint.load("pcr01");
        if d == 0 { anyhow::bail!("pcr01 did not load"); }
        log::info!("sr2ui59: retail creator open (dialog_box doc {dlg}, pcr01 doc {d}); stubs so far {:?}", vint.host.stubbed());
        let qa = std::env::var("STILWATER_SR2UI59_QA").unwrap_or_default().split(',').filter_map(|p| { let (t, e) = p.split_once(':')?; Some((t.trim().parse().ok()?, e.trim().to_string())) }).collect();
        if let Err(e) = vint.host.lua().load(MOUSE63_LUA).exec() { log::warn!("mouse63: helper lua: {e}"); } // mouse63
        Ok(PcrUi { vint, st, held: Vec::new(), qa, clock: 0.0, m63: Mouse63::default(), s64: std::cell::Cell::new(1.0) })
    }

    pub(crate) fn look(&self) -> Sr2Look { self.st.borrow().look.clone() }
    pub(crate) fn finished(&self) -> bool { self.st.borrow().finished || self.vint.ui.borrow().doc_find("pcr01") == 0 }
    /// retail store camera focus: "body" | "head" | "eyes"
    pub(crate) fn focus(&self) -> String { self.vint.ui.borrow().camera_focus.clone().unwrap_or_else(|| "body".into()) }

    /// One frame; `down` = keys held now (releases stop the nav repeat).
    pub(crate) fn frame(&mut self, dt: f32, down: &std::collections::HashSet<winit::keyboard::KeyCode>) {
        self.held.retain(|(_, k, _)| down.contains(k));
        // held nav keys repeat (GUESSED 0.35 s first, then every 0.08 s = retail MENU_NUM_SLIDER_ACCEL_REPEAT)
        let mut fire = Vec::new();
        for (ev, _, t) in self.held.iter_mut() {
            let before = *t;
            *t += dt;
            if before < 0.35 && *t >= 0.35 { fire.push(ev.clone()); } else if before >= 0.35 && ((*t - 0.35) / 0.08).floor() > ((before - 0.35) / 0.08).floor() { fire.push(ev.clone()); }
        }
        for e in fire { self.vint.input(&e); }
        self.clock += dt;
        // sr2morph60 QA: STILWATER_SR2MORPH60_QA="secs:value" sets 'body gender' like the slider would
        for (t, v) in crate::sr2_morph60::qa_events() {
            if t > self.clock - dt && t <= self.clock {
                // through the retail menu item when BODY is open (slider + number box move too), else direct
                let lua = crate::sr2_morph60::qa_lua(&v);
                let via_ui = self.vint.host.lua().load(&lua).eval::<bool>().unwrap_or(false);
                if !via_ui && let Ok(v) = v.parse::<f32>() { self.st.borrow_mut().set_morph("body gender", v); }
                log::info!("sr2morph60 QA body gender {v} at {:.1}s (via ui {via_ui})", self.clock);
            }
        }
        while let Some((t, _)) = self.qa.first() && *t <= self.clock { let (_, e) = self.qa.remove(0); log::info!("sr2ui59 QA input {e} at {:.1}s", self.clock);
            // mouse63 QA: "mouse=X=Y" moves the cursor (window px), "lclick" / "rclick" press+release
            if let Some(r) = e.strip_prefix("mouse=") { let mut it = r.split('=').filter_map(|v| v.parse::<f32>().ok()); if let (Some(x), Some(y)) = (it.next(), it.next()) { self.mouse_move(x, y); } }
            else if e == "lclick" { let used = self.mouse_button(true, true); self.mouse_button(true, false); log::info!("mouse63 QA lclick at {:?} used {used}", self.m63.pos); }
            else if e == "rclick" { self.mouse_button(false, true); }
            else if e == "shot" { crate::fps70::request_shot(); } // pose90 QA: harness screenshot
            else if e == "ldown" { self.mouse_button(true, true); } else if e == "lup" { self.mouse_button(true, false); } // slider64
            else { self.vint.input(&e); } }
        self.vint.frame(dt);
        // mouse63: walk the tabs toward a clicked one
        if let Some((goal, left)) = self.m63.tab_goal {
            let left = left - dt;
            let blocked = self.vint.host.lua().load("return menu_input_is_blocked() == true").eval::<bool>().unwrap_or(false);
            match self.layout63() {
                Some(l) if l.tab != goal && left > 0.0 && !l.tabs.is_empty() => {
                    self.m63.tab_goal = Some((goal, left));
                    if !blocked {
                        let n = l.tabs.len() as i64;
                        let right = (goal - l.tab).rem_euclid(n);
                        self.vint.input(if right <= n - right { "scroll_right" } else { "scroll_left" });
                    }
                }
                _ => self.m63.tab_goal = None,
            }
        }
    }

    /// Key press. Keyboard = SR2 PC (vint_lib.lua PC buttons): Enter select, Esc back, Ctrl/Shift tabs (LT/RT),
    /// plus arrows/WASD nav, Space randomize (X button, GUESSED), Q/E and PageUp/PageDown tabs, Backspace back.
    pub(crate) fn key(&mut self, code: winit::keyboard::KeyCode) -> bool {
        use winit::keyboard::KeyCode as K;
        let ev = match code {
            K::ArrowUp | K::KeyW => "nav_up",
            K::ArrowDown | K::KeyS => "nav_down",
            K::ArrowLeft | K::KeyA => "nav_left",
            K::ArrowRight | K::KeyD => "nav_right",
            K::Enter | K::NumpadEnter => "select",
            K::Escape | K::Backspace => "back",
            K::Space | K::KeyX => "alt_select",
            K::ControlLeft | K::ControlRight | K::KeyQ | K::PageUp => "scroll_left",
            K::ShiftLeft | K::ShiftRight | K::KeyE | K::PageDown | K::Tab => "scroll_right",
            _ => return false,
        };
        if ev.starts_with("nav_") && !self.held.iter().any(|(_, k, _)| *k == code) { self.held.push((ev.to_string(), code, 0.0)); }
        self.vint.input(ev);
        true
    }

    /// mouse63: menu rows / tabs on screen (rects from the last render).
    fn layout63(&self) -> Option<Layout63> {
        let lua = self.vint.host.lua();
        let t: mlua::Table = lua.load("return __mouse63_layout()").eval().ok()?;
        let ui = self.vint.ui.borrow();
        let hl: i64 = t.get("hl").unwrap_or(-1);
        let bar: u32 = t.get::<i64>("bar").unwrap_or(0).max(0) as u32;
        let bar_r = if bar != 0 { ui.rect_deep63(bar) } else { None };
        let mut rows = Vec::new();
        let mut ctrl_x1 = f32::MIN; // slider64: right edge of the row controls (sliders sit right of the labels)
        if let Ok(rt) = t.get::<mlua::Table>("rows") {
            for r in rt.sequence_values::<mlua::Table>().flatten() {
                let item: i64 = r.get(1).unwrap_or(-1);
                let h: i64 = r.get(2).unwrap_or(0);
                let dis: bool = r.get(3).unwrap_or(false);
                let ch: i64 = r.get(4).unwrap_or(0);
                if ch > 0 && let Some(c) = ui.rect_deep63(ch as u32) { ctrl_x1 = ctrl_x1.max(c[2]); }
                let mut rect = ui.rect_deep63(h.max(0) as u32);
                if item == hl && let Some(b) = bar_r { rect = Some(b); } // highlighted row = the yellow bar
                if let Some(rc) = rect { rows.push((item, rc, dis)); }
            }
        }
        let mut tabs = Vec::new();
        if let Ok(tt) = t.get::<mlua::Table>("tabs") {
            for r in tt.sequence_values::<mlua::Table>().flatten() {
                let i: i64 = r.get(1).unwrap_or(-1);
                let h: i64 = r.get(2).unwrap_or(0);
                if let Some(rc) = ui.rect_deep63(h.max(0) as u32) { tabs.push((i, rc)); }
            }
        }
        Some(Layout63 { rows, tabs, hl, hl_type: t.get("hl_type").unwrap_or(-1), tab: t.get("tab").unwrap_or(-1), ctrl_x1 })
    }

    /// mouse63: which menu row (item index) the point is on: rows span the whole menu column, bands meet halfway.
    fn row_at63(l: &Layout63, x: f32, y: f32) -> Option<(i64, bool)> {
        if l.rows.is_empty() { return None; }
        let x0 = l.rows.iter().map(|r| r.1[0]).fold(f32::MAX, f32::min) - 12.0;
        let mut x1 = l.rows.iter().map(|r| r.1[2]).fold(f32::MIN, f32::max).max(x0 + 260.0) + 12.0;
        if slider64_on() { x1 = x1.max(l.ctrl_x1 + 12.0); } // slider64: the slider bars are part of the row
        if x < x0 || x > x1 { return None; }
        let mut v: Vec<(f32, f32, i64, bool)> = l.rows.iter().map(|r| ((r.1[1] + r.1[3]) * 0.5, r.1[3] - r.1[1], r.0, r.2)).collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (i, (cy, hgt, item, dis)) in v.iter().enumerate() {
            let up = if i > 0 { (cy - v[i - 1].0) * 0.5 } else { hgt.max(16.0) * 0.6 };
            let dn = if i + 1 < v.len() { (v[i + 1].0 - cy) * 0.5 } else { hgt.max(16.0) * 0.6 };
            if y >= cy - up && y < cy + dn { return Some((*item, *dis)); }
        }
        None
    }

    fn tab_at63(l: &Layout63, x: f32, y: f32) -> Option<i64> {
        l.tabs.iter().find(|(_, r)| x >= r[0] - 6.0 && x <= r[2] + 6.0 && y >= r[1] - 6.0 && y <= r[3] + 6.0).map(|t| t.0)
    }

    /// mouse63: cursor moved (window pixels). Hover highlights the row; a held button drags a slider / spins the body.
    pub(crate) fn mouse_move(&mut self, x: f32, y: f32) {
        let (dx, _dy) = (x - self.m63.pos[0], y - self.m63.pos[1]);
        self.m63.pos = [x, y];
        if slider65_on() && (!self.m63.lmb || self.m63.grid65) && let Some(g) = self.grid65() {
            // polish65: hover / drag over a colour grid highlights the swatch under the cursor (retail nav + live preview)
            if let Some(i) = Self::grid_at65(&g, x, y) && i != g.cur { self.grid65_hl(i, true); }
            if self.m63.grid65 || Self::grid_at65(&g, x, y).is_some() { return; }
        }
        if self.m63.lmb {
            if let Some((x0, v0, ppu)) = self.m63.drag64 {
                // slider64: thumb follows the cursor 1:1
                self.set_slider64(v0 + (x - x0) / ppu);
                return;
            }
            if self.m63.on_ui {
                // retail sliders step with nav_left/right; ~10 px of drag = one step (slider64: text sliders 24 px/option)
                let step = if slider64_on() { 24.0 } else { 10.0 };
                self.m63.acc += dx;
                while self.m63.acc >= step { self.m63.acc -= step; self.vint.input("nav_right"); }
                while self.m63.acc <= -step { self.m63.acc += step; self.vint.input("nav_left"); }
            } else {
                self.m63.spin += dx * 0.012;
            }
            return;
        }
        let Some(l) = self.layout63() else { return };
        if let Some((item, dis)) = Self::row_at63(&l, x, y) && !dis && item != l.hl {
            let _ = self.vint.host.lua().load(format!("return __mouse63_hl({item})")).eval::<bool>();
        }
    }

    /// mouse63: button press/release. Left: tab = switch, row = highlight + select (sliders: drag), elsewhere = rotate.
    /// Right = back (Esc). Returns true when the click was used by the menu.
    pub(crate) fn mouse_button(&mut self, left: bool, pressed: bool) -> bool {
        if !left {
            if pressed { self.vint.input("back"); }
            return true;
        }
        if !pressed {
            // polish65: release over the highlighted swatch of the grid the press started on = select (retail Enter)
            let mut used = false;
            if self.m63.grid65 && let Some(g) = self.grid65() && let Some(i) = Self::grid_at65(&g, self.m63.pos[0], self.m63.pos[1]) {
                if i != g.cur { self.grid65_hl(i, false); }
                self.vint.input("select");
                log::info!("slider65: grid select swatch {i}");
                used = true;
            }
            self.m63.lmb = false; self.m63.on_ui = false; self.m63.acc = 0.0; self.m63.drag64 = None; self.m63.grid65 = false;
            return used;
        }
        self.m63.drag64 = None;
        self.m63.grid65 = false;
        self.m63.lmb = true;
        self.m63.on_ui = false;
        let [x, y] = self.m63.pos;
        let Some(l) = self.layout63() else { return false };
        if slider65_on() && Self::tab_at63(&l, x, y).is_none() && let Some(g) = self.grid65() && let Some(i) = Self::grid_at65(&g, x, y) {
            // polish65: press on a swatch highlights it (may scroll the grid); drag moves the highlight; release selects
            if i != g.cur { self.grid65_hl(i, false); }
            self.m63.grid65 = true;
            self.m63.on_ui = true;
            log::info!("slider65: grid press swatch {i} (was {})", g.cur);
            return true;
        }
        if let Some(i) = Self::tab_at63(&l, x, y) {
            let n = l.tabs.len() as i64;
            if n > 1 && l.tab >= 0 && i != l.tab {
                // the horizontal menu ignores input while its swap transition plays: step once per free frame
                self.m63.tab_goal = Some((i, 3.0));
                log::info!("mouse63: tab click {i} (from {})", l.tab);
            }
            self.m63.lmb = false;
            return true;
        }
        if let Some((item, dis)) = Self::row_at63(&l, x, y) {
            self.m63.on_ui = true;
            if dis { return true; }
            let mut ty = l.hl_type;
            if item != l.hl {
                let _ = self.vint.host.lua().load(format!("return __mouse63_hl({item})")).eval::<bool>();
                ty = self.layout63().map_or(-1, |n| n.hl_type);
            }
            // sliders (2 num, 3 text) change by dragging left/right; everything else selects like Enter
            if ty != 2 && ty != 3 { self.vint.input("select"); }
            else if slider64_on() && let Some(si) = self.slider64() {
                let on_ctrl = si.ctrl.is_some_and(|c| x >= c[0] - 4.0);
                if si.ty == 2 {
                    // slider64: grab the thumb, or click the track = jump there; then drag 1:1
                    let ppu = self.s64.get() * (183.0 - si.tw).max(20.0);
                    let mut v0 = si.cur;
                    if on_ctrl && let Some(tr) = si.thumb && (x < tr[0] || x > tr[2]) {
                        v0 = (si.cur + (x - (tr[0] + tr[2]) * 0.5) / ppu).clamp(0.0, 1.0);
                        self.set_slider64(v0);
                    }
                    self.m63.drag64 = Some((x, v0, ppu));
                    log::info!("slider64: grab item {item} value {:.3} -> {v0:.3} (thumb {:?}, {ppu:.0} px per range)", si.cur, si.thumb);
                } else if si.ty == 3 && on_ctrl && let Some(c) = si.ctrl {
                    // slider64: text slider = click the left / right half (retail arrows w / e)
                    self.vint.input(if x < (c[0] + c[2]) * 0.5 { "nav_left" } else { "nav_right" });
                }
            }
            log::info!("mouse63: row click item {item} (highlighted {} type {ty})", l.hl);
            return true;
        }
        // grids / palettes (colour swatches) have no rows: a click on the menu panel selects
        false
    }

    /// mouse63: wheel over the menu column scrolls the rows, elsewhere zooms the camera (retail ZOOM/ROTATE). True = menu.
    pub(crate) fn wheel(&mut self, steps: f32) -> bool {
        let [x, y] = self.m63.pos;
        if slider65_on() && let Some(g) = self.grid65() && Self::grid_at65(&g, x, y).is_some() {
            // polish65: wheel over a colour grid = row up / down (retail nav_up/down), no wrap-around at the ends
            for _ in 0..(steps.abs().round().max(1.0) as i32) {
                let Some(g) = self.grid65() else { break };
                if (steps > 0.0 && g.cur_row <= 0) || (steps < 0.0 && g.cur_row >= g.total_rows - 1) { break; }
                self.vint.input(if steps > 0.0 { "nav_up" } else { "nav_down" });
            }
            return true;
        }
        if slider65_on() && let Some(si) = self.slider64() && let Some(c) = si.ctrl && x >= c[0] - 4.0 && x <= c[2] + 4.0 && y >= c[1] - 4.0 && y <= c[3] + 4.0 {
            // polish65: wheel over the highlighted slider's bar nudges it (GUESSED: retail PC Lua has no mouse handlers;
            // 5 retail steps of 0.01 per notch, wheel up = more); text sliders step one option per notch
            let n = steps.abs().round().max(1.0);
            if si.ty == 2 { self.set_slider64(si.cur + 0.05 * n * steps.signum()); }
            else if si.ty == 3 { for _ in 0..n as i32 { self.vint.input(if steps > 0.0 { "nav_right" } else { "nav_left" }); } }
            if si.ty == 2 || si.ty == 3 { return true; }
        }
        if let Some(l) = self.layout63() && Self::row_at63(&l, x, y).is_some() {
            let ev = if steps > 0.0 { "nav_up" } else { "nav_down" };
            for _ in 0..(steps.abs().round().max(1.0) as i32) { self.vint.input(ev); }
            return true;
        }
        crate::sr2creator58::zoom63(steps);
        false
    }

    /// mouse63: spin from dragging since the last call (radians).
    pub(crate) fn take_spin63(&mut self) -> f32 { std::mem::take(&mut self.m63.spin) }

    /// slider64: the highlighted row's slider (None when the row has no slider control).
    fn slider64(&self) -> Option<Slider64> {
        let t: mlua::Table = self.vint.host.lua().load("return __slider64_info()").eval().ok()?;
        let ui = self.vint.ui.borrow();
        let g: i64 = t.get(4).unwrap_or(0);
        let th: i64 = t.get(5).unwrap_or(0);
        Some(Slider64 {
            ty: t.get(1).unwrap_or(-1),
            cur: t.get::<f64>(2).unwrap_or(0.0) as f32,
            tw: t.get::<f64>(3).unwrap_or(0.0) as f32,
            ctrl: if g > 0 { ui.rect_deep63(g as u32) } else { None },
            thumb: if th > 0 { ui.rect_deep63(th as u32) } else { None },
        })
    }
    /// polish65: the highlighted colour grid (None when the highlighted item is not a grid).
    fn grid65(&self) -> Option<Grid65> {
        let t: mlua::Table = self.vint.host.lua().load("return __grid65_info()").eval().ok()?;
        let ui = self.vint.ui.borrow();
        let mut sw = Vec::new();
        if let Ok(l) = t.get::<mlua::Table>(4) {
            for e in l.sequence_values::<mlua::Table>().flatten() {
                let i: i64 = e.get(1).unwrap_or(-1);
                let h: i64 = e.get(2).unwrap_or(0);
                if h > 0 && let Some(r) = ui.rect_deep63(h as u32) { sw.push((i, r)); }
            }
        }
        if sw.is_empty() { return None; }
        Some(Grid65 { cur: t.get(1).unwrap_or(-1), total_rows: t.get(2).unwrap_or(0), cur_row: t.get(3).unwrap_or(0), sw })
    }
    /// polish65: swatch under the cursor: inside the grid's bounds -> the swatch with the nearest centre.
    fn grid_at65(g: &Grid65, x: f32, y: f32) -> Option<i64> {
        let b = g.sw.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |a, (_, r)| [a[0].min(r[0]), a[1].min(r[1]), a[2].max(r[2]), a[3].max(r[3])]);
        if x < b[0] - 4.0 || x > b[2] + 4.0 || y < b[1] - 4.0 || y > b[3] + 4.0 { return None; }
        let d = |r: &[f32; 4]| { let (cx, cy) = ((r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5); (x - cx).powi(2) + (y - cy).powi(2) };
        g.sw.iter().min_by(|a, b| d(&a.1).total_cmp(&d(&b.1))).map(|s| s.0)
    }
    fn grid65_hl(&self, i: i64, noscroll: bool) -> bool { self.vint.host.lua().load(format!("return __grid65_hl({i}, {noscroll})")).eval::<bool>().unwrap_or(false) }
    fn set_slider64(&self, v: f32) -> bool { self.vint.host.lua().load(format!("return __slider64_set({})", v.clamp(0.0, 1.0))).eval::<bool>().unwrap_or(false) }

    pub(crate) fn draw(&self, out: &mut Vec<sr_ui::UiQuad>, w: f32, h: f32) { self.s64.set((w / 1280.0).min(h / 720.0).max(0.01)); self.vint.render(out, w, h); }
    pub(crate) fn upload(&self, renderer: &mut sr_render::Renderer) { self.vint.ui.borrow_mut().upload(renderer); }
}

fn install(vint: &VintHost, st: Rc<RefCell<PcrState>>) -> mlua::Result<()> {
    let h = &vint.host;
    let f = |v: bool| ret([Value::Boolean(v)]);
    h.register("pcr_is_plastic_surgeon", move |_, _| f(false))?;
    h.register("pcr_about_to_do_intro_sequence", |_, _| ret([Value::Boolean(true)]))?;
    h.register("pcr_is_streaming", |_, _| ret([Value::Boolean(false)]))?;
    h.register("pcu_is_streaming_done", |_, _| ret([Value::Boolean(true)]))?;
    h.register("pcr_avatar_is_blank", |_, _| ret([Value::Boolean(false)]))?;
    h.register("pcr_avatar_changed", |_, _| ret([Value::Boolean(true)]))?;
    for n in ["pcr_release_camera", "pcr_add_default_clothing", "pcr_save_to_mp_storage", "pcr_change_identity", "screen_fx_fadeout", "pcr_set_anim", "pcr_preview_anim", "pcr_stop_anim", "pcr_change_makeup", "hud_hide", "hud_fade_out", "event_tracking_interface_enter", "event_tracking_interface_exit", "event_tracking_interface_tab_change_string", "pcr_hair_randomize_all"] {
        h.register(n, |_, _| ret([]))?;
    }
    if crate::sr2_vint::pcrui60_on() { install60(vint, st.clone())?; } else { // sr2pcrui60: retail make-up + movement lists
    h.register("pcr_get_makeup_info", |_, _| ret([Value::Integer(-1), Value::Integer(-1), Value::Integer(-1), Value::Integer(-1)]))?;
    h.register("pcr_makeup_randomize", |_, _| ret([Value::Integer(-1), Value::Integer(-1), Value::Integer(-1), Value::Integer(-1)]))?;
    for n in ["pcr_report_makeup_items", "pcr_report_makeup_variants", "pcr_report_makeup_colors", "pcr_report_anims"] { h.register(n, |_, _| ret([]))?; }
    }
    if crate::sr2_pose90::on() { // pose90: retail movement previews on the creator body
        h.register("pcr_preview_anim", |_, a| { let g = vstr(a.get(0)); crate::sr2_pose90::preview90(if g.is_empty() { None } else { Some(g.as_str()) }); ret([]) })?;
        h.register("pcr_stop_anim", |_, _| { crate::sr2_pose90::preview90(None); ret([]) })?;
    }
    let c = st.clone();
    h.register("pcr_mark_changed", move |_, _| { c.borrow_mut().changed = true; ret([]) })?;
    let c = st.clone();
    h.register("pcr_get_player_preset", move |lua, _| {
        let s_ = c.borrow();
        let g = if s_.female() { "female" } else { "male" };
        let fig = if s_.figure.is_empty() { if s_.female() { "slender".to_string() } else { "bodybuilder".to_string() } } else { s_.figure.clone() };
        ret([s(lua, g), s(lua, &s_.race()), s(lua, &fig)])
    })?;
    let c = st.clone();
    h.register("pcr_apply_preset", move |_, a| {
        let name = vstr(a.get(0));
        let fig = vstr(a.get(2));
        let mut s_ = c.borrow_mut();
        s_.apply_preset(&name);
        if !fig.is_empty() { s_.apply_figure(&fig); }
        log::info!("sr2ui59 pcr: preset {name} figure {fig}");
        ret([])
    })?;
    let c = st.clone();
    h.register("pcr_apply_regional_preset", move |_, a| { let fig = vstr(a.get(1)); c.borrow_mut().apply_figure(&fig); ret([]) })?;
    let c = st.clone();
    h.register("pcr_get_morph_value", move |_, a| ret([Value::Number(c.borrow().morph(&vstr(a.get(1))) as f64)]))?;
    let c = st.clone();
    h.register("pcr_apply_morph_value", move |_, a| { let v = num(a.get(2)).unwrap_or(0.5) as f32; c.borrow_mut().set_morph(&vstr(a.get(1)), v); ret([]) })?;
    let c = st.clone();
    h.register("pcr_report_avail_morphs", move |lua, a| {
        let set = vstr(a.get(0));
        let cb = vstr(a.get(1));
        let items: Vec<(String, f32)> = {
            let s_ = c.borrow();
            s_.lists.sliders.iter().filter(|x| x.group.eq_ignore_ascii_case(&set)).map(|x| (x.name.clone(), s_.morph(&x.name))).collect()
        };
        for (n, v) in items {
            let label = n.split(' ').map(|w| { let mut c = w.chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default() }).collect::<Vec<_>>().join(" ");
            call(lua, &cb, vec![s(lua, &n), Value::Nil, s(lua, &label), Value::Number(v as f64), Value::Boolean(false)]);
        }
        ret([])
    })?;
    // colour grids: swatch image crc = ui_menu_pcr_<kind>_NN (GUESSED naming, checked against bitmap_sheets)
    let c = st.clone();
    h.register("pcr_report_skin_colors", move |lua, a| {
        let cb = vstr(a.get(0));
        let (list, cur) = { let s_ = c.borrow(); let cur = if s_.look.skin.is_empty() { s_.preset().map(|p| p.skin.clone()).unwrap_or_default() } else { s_.look.skin.clone() }; (s_.lists.skins.clone(), cur) };
        for (i, n) in list.iter().enumerate() {
            // sr2pcrui60: retail <swatch> + <display_name> of the player_creation_skin_colors row (VERIFIED field names)
            let (sw_name, label) = if crate::sr2_vint::pcrui60_on() { skin_swatch60(n) } else { (format!("ui_menu_pcr_skin_{i:02}"), n.clone()) };
            let sw = crate::sr2_vint::vcrc(&sw_name);
            call(lua, &cb, vec![Value::Integer(i as i64), Value::Integer(sw as i64), Value::Nil, s(lua, &label), Value::Boolean(n.eq_ignore_ascii_case(&cur))]);
        }
        ret([])
    })?;
    let c = st.clone();
    h.register("pcr_change_skin_color", move |_, a| { let i = num(a.get(0)).unwrap_or(-1.0); let mut s_ = c.borrow_mut(); if i >= 0.0 && let Some(n) = s_.lists.skins.get(i as usize).cloned() { s_.look.skin = n; } ret([]) })?;
    let c = st.clone();
    h.register("pcr_report_eye_colors", move |lua, a| {
        let cb = vstr(a.get(0));
        let (list, cur) = { let s_ = c.borrow(); (s_.eye_colors.clone(), s_.eye) };
        for (i, n) in list.iter().enumerate() {
            let sw = crate::sr2_vint::vcrc(&format!("ui_menu_pcr_eye_{}", n.to_ascii_lowercase().replace(' ', "_")));
            call(lua, &cb, vec![Value::Integer(i as i64), Value::Integer(sw as i64), Value::Nil, s(lua, n), Value::Boolean(i as i64 == cur)]);
        }
        ret([])
    })?;
    let c = st.clone();
    h.register("pcr_change_eye_color", move |_, a| {
        let mut s_ = c.borrow_mut();
        s_.eye = num(a.get(0)).unwrap_or(0.0) as i64;
        if crate::sr2_morph60::on() && let Some(n) = s_.eye_colors.get(s_.eye.max(0) as usize).cloned() { s_.look.eye = n; } // sr2morph60
        ret([])
    })?;
    let c = st.clone();
    h.register("pcr_report_hair_colors", move |lua, a| {
        let cb = vstr(a.get(2));
        let (list, cur) = { let s_ = c.borrow(); (s_.lists.hair_colors.clone(), s_.hair_color_idx()) };
        for (i, n) in list.iter().enumerate() {
            let sw = crate::sr2_vint::vcrc(&format!("ui_menu_pcr_hair_{}", n.to_ascii_lowercase().replace(' ', "_")));
            call(lua, &cb, vec![Value::Integer(i as i64), Value::Integer(sw as i64), Value::Nil, s(lua, n), Value::Boolean(i as i64 == cur), s(lua, n)]);
        }
        ret([])
    })?;
    let c = st.clone();
    h.register("pcr_get_hair_info", move |lua, a| {
        let area = num(a.get(0)).unwrap_or(0.0).max(0.0) as usize;
        let s_ = c.borrow();
        let (it, col) = (s_.hair_item(area), s_.hair_color_idx());
        let cn = s_.lists.hair_colors.get(col as usize).cloned().unwrap_or_default();
        ret([Value::Integer(it), Value::Integer(col), Value::Integer(col), s(lua, &cn), s(lua, &cn)])
    })?;
    let c = st.clone();
    h.register("pcr_change_hair", move |_, a| {
        let area = num(a.get(0)).unwrap_or(0.0).max(0.0) as usize;
        let item = num(a.get(1)).unwrap_or(-1.0) as i64;
        let col = num(a.get(2)).unwrap_or(-1.0) as i64;
        c.borrow_mut().set_hair(area, item, col);
        ret([])
    })?;
    let c = st.clone();
    h.register("pcr_report_hair_items", move |lua, a| {
        let area = num(a.get(0)).unwrap_or(0.0).max(0.0) as usize;
        let cb = vstr(a.get(1));
        let (items, cur) = { let s_ = c.borrow(); (s_.area_items(area), s_.hair_item(area)) };
        call(lua, &cb, vec![Value::Integer(-1), Value::Nil, s(lua, if area == 0 { "Bald" } else { "None" }), Value::Boolean(cur < 0)]);
        for (i, o) in items.iter().enumerate() {
            call(lua, &cb, vec![Value::Integer(i as i64), Value::Nil, s(lua, &o.label), Value::Boolean(i as i64 == cur)]);
        }
        ret([])
    })?;
    let c = st.clone();
    h.register("pcr_hair_randomize", move |_, a| {
        let area = num(a.get(0)).unwrap_or(0.0).max(0.0) as usize;
        let s_ = c.borrow();
        let n = s_.area_items(area).len().max(1) as u64;
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(7, |d| d.subsec_nanos() as u64);
        let item = (t % n) as i64;
        let col = ((t / 7) % s_.lists.hair_colors.len().max(1) as u64) as i64;
        ret([Value::Integer(item), Value::Integer(col), Value::Integer(col)])
    })?;
    let c = st.clone();
    h.register("pcr_get_current_voice_number", move |_, _| ret([Value::Integer(c.borrow().voice)]))?;
    let c = st.clone();
    h.register("pcr_set_voice", move |_, a| {
        const V: [&str; 6] = ["MALE_WHITE", "MALE_BLACK", "MALE_LATINO", "FEMALE_WHITE", "FEMALE_BLACK", "FEMALE_LATINO"];
        let v = vstr(a.get(0));
        if let Some(i) = V.iter().position(|x| x.eq_ignore_ascii_case(&v)) { let mut s_ = c.borrow_mut(); s_.voice = i as i64; if crate::sr2_morph60::on() { s_.look.voice = Some(i as i64); } } // sr2morph60
        crate::sr2_pose90::voice90(&v, !matches!(a.get(1), Some(Value::Boolean(false)))); // pose90: retail nav plays a sample, select (false) does not
        ret([])
    })?;
    let ui = vint.ui.clone();
    let c = st.clone();
    // pcr01_exit_final unloads pcr01 -> creator finished (saved)
    h.register("pcr01_finished59", move |_, _| { c.borrow_mut().finished = true; let _ = &ui; ret([]) })?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// sr2pcrui60: retail make-up (customization_items slots) + movement lists (customizable_walk,
// melee_styles, customizable_action) for pcr01's MAKE-UP and PERSONALITY menus.
// ---------------------------------------------------------------------------------------------

/// pcr01.lua makeup_area numbers (VERIFIED pcr01.lua Pcr01_makeup_areas_menu) -> customization_items Slot.
const MAKEUP_SLOTS60: [(i64, &str); 4] = [(4, "around eyes"), (1, "cheeks"), (2, "mouth"), (3, "entire face")];

struct Makeup60 { name: String, display: String, variants: Vec<String> }

#[derive(Default)]
struct Data60 {
    /// area -> items (retail order)
    makeup: Vec<(i64, Vec<Makeup60>)>,
    colors: Vec<(String, [i64; 3])>,
    walks: Vec<(String, String)>,
    melee: Vec<String>,
    taunts: Vec<(String, String)>,
    compliments: Vec<(String, String)>,
}

fn data60() -> &'static Data60 {
    static D: std::sync::OnceLock<Data60> = std::sync::OnceLock::new();
    D.get_or_init(|| {
        let mut d = Data60::default();
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { return d };
        if let Ok(x) = inst.xtbl("customization_items") {
            for &(area, slot) in &MAKEUP_SLOTS60 {
                let mut v = Vec::new();
                for r in x.records() {
                    if !r.get("Slot").is_some_and(|s| s.eq_ignore_ascii_case(slot)) { continue; }
                    // retail flags such as 'not ready' hide test items (GUESSED: any flag hides it from the creator)
                    if r.child("Flags").is_some_and(|f| f.children_named("Flag").any(|g| !g.text().is_empty())) { continue; }
                    let Some(name) = r.str("Name") else { continue };
                    let variants = r.child("Variants").map(|vs| vs.children_named("Variant").filter_map(|x| x.str("Name").map(String::from)).collect()).unwrap_or_default();
                    v.push(Makeup60 { name: name.into(), display: r.str("DisplayName").unwrap_or(name).into(), variants });
                }
                d.makeup.push((area, v));
            }
        }
        if let Ok(x) = inst.xtbl("makeup_color_pool") {
            d.colors = x.records().iter().filter_map(|r| Some((r.str("DisplayName").or(r.str("Name"))?.to_string(), [r.i32("Color/R")? as i64, r.i32("Color/G")? as i64, r.i32("Color/B")? as i64]))).collect();
        }
        if let Ok(x) = inst.xtbl("customizable_walk") {
            d.walks = x.records().iter().filter_map(|r| Some((r.str("Name")?.to_string(), r.str("display_name").or(r.str("Name"))?.to_string()))).collect();
        }
        if let Ok(x) = inst.xtbl("melee_styles") { d.melee = x.records().iter().filter_map(|r| r.str("Name").map(String::from)).collect(); }
        if let Ok(x) = inst.xtbl("customizable_action") {
            for r in x.records() {
                // only the 'Default:*' categories (the rest are unlocks) GUESSED
                if !r.get("_Editor/Category").is_some_and(|c| c.starts_with("Default")) { continue; }
                let (Some(n), Some(t)) = (r.str("Name"), r.str("LocalizedTag")) else { continue };
                match r.get("ActionType") { Some("Insult") => d.taunts.push((n.into(), t.into())), Some("Compliment") => d.compliments.push((n.into(), t.into())), _ => {} }
            }
        }
        log::info!("sr2pcrui60: make-up {:?}, {} make-up colours, {} walks, {} melee, {} taunts, {} compliments",
            d.makeup.iter().map(|(a, v)| (*a, v.len())).collect::<Vec<_>>(), d.colors.len(), d.walks.len(), d.melee.len(), d.taunts.len(), d.compliments.len());
        d
    })
}

/// player_creation_skin_colors row -> (swatch image, display label).
fn skin_swatch60(row: &str) -> (String, String) {
    static T: std::sync::OnceLock<HashMap<String, (String, String)>> = std::sync::OnceLock::new();
    let t = T.get_or_init(|| {
        let mut m = HashMap::new();
        if let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() && let Ok(x) = inst.xtbl("player_creation_skin_colors") {
            for r in x.records() { if let Some(n) = r.str("Name") { m.insert(n.to_ascii_lowercase(), (r.str("swatch").unwrap_or_default().to_string(), r.str("display_name").unwrap_or(n).to_string())); } }
        }
        m
    });
    t.get(&row.to_ascii_lowercase()).cloned().unwrap_or_else(|| (String::new(), row.to_string()))
}

fn install60(vint: &VintHost, st: Rc<RefCell<PcrState>>) -> mlua::Result<()> {
    let h = &vint.host;
    let items = |area: i64| -> &'static [Makeup60] { data60().makeup.iter().find(|(a, _)| *a == area).map_or(&[], |(_, v)| v.as_slice()) };
    // worn make-up of an area: (item index, variant index) from Sr2Look.clothes
    let worn = move |look: &Sr2Look, area: i64| -> Option<(usize, usize)> {
        look.clothes.iter().find_map(|(i, v)| { let k = items(area).iter().position(|m| m.name.eq_ignore_ascii_case(i))?; Some((k, items(area)[k].variants.iter().position(|x| x.eq_ignore_ascii_case(v)).unwrap_or(0))) })
    };
    let c = st.clone();
    h.register("pcr_get_makeup_info", move |_, a| {
        let area = num(a.get(0)).unwrap_or(-1.0) as i64;
        let w = worn(&c.borrow().look, area);
        ret([Value::Integer(w.map_or(-1, |x| x.0 as i64)), Value::Integer(w.map_or(-1, |x| x.1 as i64)), Value::Integer(-1), Value::Integer(-1)])
    })?;
    let c = st.clone();
    h.register("pcr_report_makeup_items", move |lua, a| {
        let area = num(a.get(0)).unwrap_or(-1.0) as i64;
        let cb = vstr(a.get(1));
        let cur = worn(&c.borrow().look, area).map(|x| x.0);
        for (i, m) in items(area).iter().enumerate() { call(lua, &cb, vec![Value::Integer(i as i64), Value::Nil, s(lua, &m.display), Value::Boolean(cur == Some(i))]); }
        ret([])
    })?;
    let c = st.clone();
    h.register("pcr_report_makeup_variants", move |lua, a| {
        let item = num(a.get(0)).unwrap_or(-1.0);
        let cb = vstr(a.get(1));
        let look = c.borrow().look.clone();
        // the item index belongs to the area being edited: find the area whose list has it worn or, else, the first with that index
        let area = MAKEUP_SLOTS60.iter().map(|x| x.0).find(|&ar| worn(&look, ar).is_some_and(|w| w.0 as f64 == item)).unwrap_or(c.borrow().makeup_area60);
        if item >= 0.0 && let Some(m) = items(area).get(item as usize) {
            let cur = worn(&look, area).map(|x| x.1);
            for (i, v) in m.variants.iter().enumerate() { call(lua, &cb, vec![Value::Integer(i as i64), Value::Nil, s(lua, v), Value::Integer(1), Value::Boolean(cur == Some(i))]); }
        }
        ret([])
    })?;
    h.register("pcr_report_makeup_colors", move |lua, a| {
        let cb = vstr(a.get(2));
        for (i, (n, c)) in data60().colors.iter().enumerate() {
            call(lua, &cb, vec![Value::Integer(i as i64), Value::Nil, s(lua, n), Value::Integer(c[0]), Value::Integer(c[1]), Value::Integer(c[2]), Value::Integer(1), Value::Boolean(i == 0)]);
        }
        ret([])
    })?;
    let c = st.clone();
    h.register("pcr_change_makeup", move |_, a| {
        let area = num(a.get(0)).unwrap_or(-1.0) as i64;
        let item = num(a.get(1)).unwrap_or(-1.0);
        let var = num(a.get(2)).unwrap_or(0.0).max(0.0) as usize;
        let mut s_ = c.borrow_mut();
        s_.makeup_area60 = area;
        let list = items(area);
        if list.is_empty() { return ret([]); }
        let before = s_.look.clothes.clone();
        s_.look.clothes.retain(|(i, _)| !list.iter().any(|m| m.name.eq_ignore_ascii_case(i)));
        if item >= 0.0 && let Some(m) = list.get(item as usize) {
            let v = m.variants.get(var).or(m.variants.first()).cloned().unwrap_or_default();
            s_.look.clothes.push((m.name.clone(), v));
        }
        if s_.look.clothes != before { s_.changed = true; log::info!("sr2pcrui60: make-up area {area} -> {:?}", s_.look.clothes); }
        ret([])
    })?;
    let c = st.clone();
    h.register("pcr_makeup_randomize", move |_, a| {
        let area = num(a.get(0)).unwrap_or(-1.0) as i64;
        let n = items(area).len();
        c.borrow_mut().makeup_area60 = area;
        // GUESSED: retail rolls item + variant + colours; pick an item from the clock (no RNG dependency)
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos() as usize);
        let it = if n == 0 { -1 } else { (t % (n + 1)) as i64 - 1 };
        let nv = if it >= 0 { items(area)[it as usize].variants.len().max(1) } else { 1 };
        ret([Value::Integer(it), Value::Integer(((t / 7) % nv) as i64), Value::Integer(((t / 13) % data60().colors.len().max(1)) as i64), Value::Integer(-1)])
    })?;
    // movement lists: cb(display_name, id, current)
    let c = st.clone();
    h.register("pcr_report_anims", move |lua, a| {
        let grp = vstr(a.get(0));
        let cb = vstr(a.get(1));
        let fem = c.borrow().female();
        let cur = c.borrow().anims60.get(&grp).cloned();
        let d = data60();
        let list: Vec<(String, String)> = match grp.as_str() {
            // gender split by the retail row names (custom walk female/male/extra) GUESSED
            "walk_style" => d.walks.iter().filter(|(n, _)| if fem { !n.contains(" male ") } else { !n.contains("female") }).cloned().collect(),
            "melee_combat_style" => d.melee.iter().map(|n| (n.clone(), n.clone())).collect(),
            "taunt_style" => d.taunts.clone(),
            "compliment_style" => d.compliments.clone(),
            _ => Vec::new(), // facial_expression_style: no retail table found yet -> pcr01 shows NO_OPTIONS_RIGHT_NOW
        };
        for (i, (id, label)) in list.iter().enumerate() {
            let is_cur = cur.as_deref().map_or(i == 0, |c| c.eq_ignore_ascii_case(id));
            call(lua, &cb, vec![s(lua, label), s(lua, id), Value::Boolean(is_cur)]);
        }
        ret([])
    })?;
    let c = st.clone();
    h.register("pcr_set_anim", move |_, a| {
        let (grp, id) = (vstr(a.get(0)), vstr(a.get(1)));
        if !grp.is_empty() && !id.is_empty() { log::info!("sr2pcrui60: {grp} = {id}"); crate::sr2_pose90::set_anim90(&grp, &id); c.borrow_mut().anims60.insert(grp, id); } // pose90
        ret([])
    })?;
    Ok(())
}

/// sr2ui59: software rasteriser for headless shots of the vint UI (tests only).
#[cfg(test)]
pub(crate) fn raster(ui: &crate::sr2_vint::Ui, quads: &[sr_ui::UiQuad], w: usize, h: usize, bg: &[u8]) -> Vec<u8> {
    let mut img = bg.to_vec();
    for q in quads {
        let tex = q.texture.as_deref().and_then(|t| ui.tex.get(t.trim_start_matches("sr2ui:")));
        let [x0, y0] = q.pos;
        let [qw, qh] = q.size;
        let flip = q.rotation.abs() > 1.5;
        let (u0, v0, u1, v1) = (q.uv[0][0], q.uv[0][1], q.uv[2][0], q.uv[2][1]);
        let (u0, v0, u1, v1) = if flip { (u1, v1, u0, v0) } else { (u0, v0, u1, v1) };
        let xa = x0.max(0.0) as usize;
        let ya = y0.max(0.0) as usize;
        let xb = ((x0 + qw).ceil().max(0.0) as usize).min(w);
        let yb = ((y0 + qh).ceil().max(0.0) as usize).min(h);
        for y in ya..yb {
            for x in xa..xb {
                let fx = ((x as f32 + 0.5 - x0) / qw).clamp(0.0, 1.0);
                let fy = ((y as f32 + 0.5 - y0) / qh).clamp(0.0, 1.0);
                let mut c = q.colour;
                if let Some(t) = tex {
                    let u = u0 + (u1 - u0) * fx;
                    let v = v0 + (v1 - v0) * fy;
                    let tx = ((u * t.w as f32) as usize).min(t.w as usize - 1);
                    let ty = ((v * t.h as f32) as usize).min(t.h as usize - 1);
                    let p = &t.rgba[(ty * t.w as usize + tx) * 4..][..4];
                    c = [c[0] * p[0] as f32 / 255.0, c[1] * p[1] as f32 / 255.0, c[2] * p[2] as f32 / 255.0, c[3] * p[3] as f32 / 255.0];
                } else if q.texture.is_some() { continue; }
                let o = (y * w + x) * 4;
                for k in 0..3 { img[o + k] = (img[o + k] as f32 * (1.0 - c[3]) + c[k] * 255.0 * c[3]).clamp(0.0, 255.0) as u8; }
            }
        }
    }
    img
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shot(ui: &PcrUi, name: &str) {
        let (w, h) = (1280usize, 720usize);
        let mut bg = vec![0u8; w * h * 4];
        for y in 0..h { for x in 0..w { let o = (y * w + x) * 4; let v = 40 + ((x / 40 + y / 40) % 2) as u8 * 20; bg[o] = v; bg[o + 1] = v + 10; bg[o + 2] = v; bg[o + 3] = 255; } }
        let mut q = Vec::new();
        ui.draw(&mut q, w as f32, h as f32);
        let img = raster(&ui.vint.ui.borrow(), &q, w, h, &bg);
        let dir = std::path::PathBuf::from("../../_engine_scratch/s59/shots");
        std::fs::create_dir_all(&dir).unwrap();
        let _ = sr_render::save_png(&dir.join(format!("{name}.png")), w as u32, h as u32, &img);
        println!("sr2ui59 shot {name}: {} quads, focus {}", q.len(), ui.focus());
    }

    /// sr2ui59: run the retail creator headless, press keys, save shots + print what Lua called.
    #[test]
    #[ignore]
    fn sr2ui59_creator() {
        let _ = env_logger::builder().is_test(true).filter_level(log::LevelFilter::Info).try_init();
        let mut ui = match PcrUi::open(Sr2Look::default_male()) { Ok(u) => u, Err(e) => { println!("sr2ui59: open failed: {e:#}"); return } };
        let step = |ui: &mut PcrUi, n: usize| for _ in 0..n { ui.frame(1.0 / 60.0, &std::collections::HashSet::new()); };
        step(&mut ui, 90);
        shot(&ui, "c0_presets");
        let seq: &[(&str, &str)] = &[("nav_down", "c1_down"), ("select", "c2_race"), ("nav_down", "c3_race_down"), ("select", "c4_race_pick"), ("scroll_right", "c5_global"), ("nav_down", "c6_global_down"), ("nav_right", "c7_slider"), ("scroll_right", "c8_tuning"), ("scroll_right", "c9_hair"), ("select", "c10_hair_color"), ("back", "c11_back"), ("back", "c12_exit_dialog"), ("select", "c13_exit_yes")];
        for (ev, name) in seq {
            let used = ui.vint.input(ev);
            step(&mut ui, 45);
            println!("sr2ui59 input {ev} used={used}");
            shot(&ui, name);
        }
        println!("sr2ui59 finished={} look now: {:?}", ui.finished(), ui.look().to_text().replace('\n', " | "));
        println!("sr2ui59 stubs: {:?}", ui.vint.host.stubbed());
        for e in ui.vint.host.errors().iter().take(30) { println!("sr2ui59 ERR {e}"); }
        let mut cc: Vec<(String, u64)> = ui.vint.host.call_counts().into_iter().collect();
        cc.sort_by(|a, b| b.1.cmp(&a.1));
        println!("sr2ui59 calls: {:?}", &cc[..cc.len().min(40)]);
        println!("sr2ui59 sounds: {:?}", ui.vint.ui.borrow().sounds.iter().take(20).collect::<Vec<_>>());
        // tables worth knowing about
        let inst = sr_formats::sr2_tables::Sr2Install::find_default().unwrap();
        for v in &inst.vpps { for e in &v.entries { let l = e.name.to_ascii_lowercase(); if l.ends_with(".xtbl") && (l.contains("eye") || l.contains("regional") || l.contains("figure") || l.contains("player_creation") || l.contains("makeup") || l.contains("pcr")) { println!("sr2ui59 table {}", e.name); } } }
        if let Ok(x) = inst.xtbl("player_creation_skin_colors") { if let Some(r) = x.records().first() { println!("sr2ui59 skin rec: {:?}", format!("{r:?}").chars().take(700).collect::<String>()); } }
    }

    /// slider64: headless drag / click-to-jump on a creator number slider (BODY tab), prints values + thumb rects.
    #[test]
    #[ignore]
    fn slider64_drag() {
        let _ = env_logger::builder().is_test(true).filter_level(log::LevelFilter::Info).try_init();
        let mut ui = match PcrUi::open(Sr2Look::default_male()) { Ok(u) => u, Err(e) => { println!("slider64: open failed: {e:#}"); return } };
        let step = |ui: &mut PcrUi, n: usize| for _ in 0..n { ui.frame(1.0 / 60.0, &std::collections::HashSet::new()); };
        let info = |ui: &PcrUi, tag: &str| { match ui.slider64() { Some(s) => println!("slider64 {tag}: type {} value {:.3} thumb_w {} ctrl {:?} thumb {:?}", s.ty, s.cur, s.tw, s.ctrl, s.thumb), None => println!("slider64 {tag}: no slider") } };
        step(&mut ui, 90);
        for ev in ["scroll_right", "nav_down"] { ui.vint.input(ev); step(&mut ui, 45); }
        shot(&ui, "slider64_a");
        info(&ui, "start");
        let Some(s) = ui.slider64() else { println!("slider64 FAIL no slider on the highlighted row"); return };
        let (Some(tr), Some(c)) = (s.thumb, s.ctrl) else { println!("slider64 FAIL no rects"); return };
        let l = ui.layout63().unwrap();
        let cx = (tr[0] + tr[2]) * 0.5; let cy = (tr[1] + tr[3]) * 0.5;
        println!("slider64 row hit at thumb: {:?} (old x1 bound would be {:.0}, ctrl_x1 {:.0})", PcrUi::row_at63(&l, cx, cy), l.rows.iter().map(|r| r.1[2]).fold(f32::MIN, f32::max), l.ctrl_x1);
        // A: grab the thumb and drag 60 px right
        ui.mouse_move(cx, cy); ui.mouse_button(true, true); ui.mouse_move(cx + 30.0, cy); ui.mouse_move(cx + 60.0, cy); step(&mut ui, 2); shot(&ui, "slider64_b");
        ui.mouse_button(true, false);
        let a = ui.slider64().unwrap();
        let moved = a.thumb.map(|t| (t[0] + t[2]) * 0.5 - cx).unwrap_or(f32::NAN);
        println!("slider64 A drag +60 px: value {:.3} -> {:.3}, thumb moved {moved:.1} px (want ~60)", s.cur, a.cur);
        // B: click near the right end of the track
        ui.mouse_move(c[2] - 20.0, cy); ui.mouse_button(true, true); ui.mouse_button(true, false); step(&mut ui, 2); shot(&ui, "slider64_c");
        info(&ui, "B click right end");
        // C: click near the left end
        ui.mouse_move(c[0] + 40.0, cy); ui.mouse_button(true, true); ui.mouse_button(true, false); step(&mut ui, 2);
        info(&ui, "C click left end");
        println!("slider64 look: {:?}", ui.look().to_text().replace('\n', " | ").chars().take(400).collect::<String>());
    }

    /// polish65 SLIDER65: slider drag + click + wheel and colour-grid hover / drag / release / wheel at several window
    /// sizes (hit areas must scale with the window). Shots _engine_scratch/s65/polish65/<size>_*.png.
    #[test]
    #[ignore]
    fn slider65_scale() {
        let _ = env_logger::builder().is_test(true).filter_level(log::LevelFilter::Warn).try_init();
        for (w, h) in [(1280.0f32, 720.0f32), (1920.0, 1080.0), (2560.0, 1440.0), (2560.0, 1080.0)] {
            let tag = format!("{}x{}", w as u32, h as u32);
            let mut ui = match PcrUi::open(Sr2Look::default_male()) { Ok(u) => u, Err(e) => { println!("slider65: open failed: {e:#}"); return } };
            let step = |ui: &mut PcrUi, n: usize| for _ in 0..n { ui.frame(1.0 / 60.0, &std::collections::HashSet::new()); let mut q = Vec::new(); ui.draw(&mut q, w, h); };
            let snap = |ui: &PcrUi, name: &str| {
                let (sw, sh) = (w as usize, h as usize);
                let bg = vec![48u8; sw * sh * 4];
                let mut q = Vec::new();
                ui.draw(&mut q, w, h);
                let img = raster(&ui.vint.ui.borrow(), &q, sw, sh, &bg);
                let dir = std::path::PathBuf::from("../../_engine_scratch/s65/polish65");
                std::fs::create_dir_all(&dir).unwrap();
                let _ = sr_render::save_png(&dir.join(format!("{tag}_{name}.png")), sw as u32, sh as u32, &img);
            };
            let sc = (w / 1280.0).min(h / 720.0);
            step(&mut ui, 90);
            for ev in ["scroll_right", "nav_down"] { ui.vint.input(ev); step(&mut ui, 45); }
            // --- number slider: drag 60 vint px, wheel +1 / -2 over the bar
            if let Some(s) = ui.slider64() && let (Some(tr), Some(c)) = (s.thumb, s.ctrl) {
                let (cx, cy) = ((tr[0] + tr[2]) * 0.5, (tr[1] + tr[3]) * 0.5);
                let d = 60.0 * sc;
                ui.mouse_move(cx, cy); ui.mouse_button(true, true); ui.mouse_move(cx + d * 0.5, cy); ui.mouse_move(cx + d, cy); step(&mut ui, 2);
                ui.mouse_button(true, false);
                let a = ui.slider64().unwrap();
                let moved = a.thumb.map(|t| (t[0] + t[2]) * 0.5 - cx).unwrap_or(f32::NAN);
                println!("slider65 {tag} scale {sc:.2}: ctrl {c:?} drag {d:.0} px: value {:.3} -> {:.3}, thumb moved {moved:.1} px (want {d:.0})", s.cur, a.cur);
                snap(&ui, "slider_drag");
                ui.mouse_move(cx + d, cy); ui.wheel(1.0); step(&mut ui, 2);
                let b = ui.slider64().unwrap().cur;
                ui.wheel(-2.0); step(&mut ui, 2);
                let c2 = ui.slider64().unwrap().cur;
                println!("slider65 {tag} wheel over bar: {:.3} -(+1)-> {b:.3} -(-2)-> {c2:.3}", a.cur);
                let lx = ui.layout63().map(|l| l.rows.iter().map(|r| r.1[0]).fold(f32::MAX, f32::min) + 10.0).unwrap_or(0.0);
                ui.mouse_move(lx, cy); let hl0 = ui.layout63().map(|l| l.hl).unwrap_or(-9); ui.wheel(-1.0); step(&mut ui, 2);
                println!("slider65 {tag} wheel over label column: highlighted {hl0} -> {} (rows scroll)", ui.layout63().map(|l| l.hl).unwrap_or(-9));
            } else { println!("slider65 {tag} FAIL no number slider"); }
            // --- colour grid: find the first grid item on this tab (select each row until a grid opens)
            let mut found = false;
            for k in 0..10 {
                ui.vint.input("select"); step(&mut ui, 45);
                if ui.grid65().is_some() { found = true; println!("slider65 {tag} grid opened from row {k}"); break; }
                if ui.layout63().is_some_and(|l| l.rows.len() <= 1) { ui.vint.input("back"); step(&mut ui, 45); }
                ui.vint.input("nav_down"); step(&mut ui, 20);
            }
            if !found { println!("slider65 {tag} FAIL no grid found"); continue; }
            let g = ui.grid65().unwrap();
            let ctr = |g: &Grid65, i: i64| g.sw.iter().find(|s| s.0 == i).map(|s| ((s.1[0] + s.1[2]) * 0.5, (s.1[1] + s.1[3]) * 0.5));
            println!("slider65 {tag} grid: cur {} rows {} swatches visible {} first {:?}", g.cur, g.total_rows, g.sw.len(), g.sw.first());
            snap(&ui, "grid_a");
            // hover the next swatch
            let t1 = g.cur + 1;
            if let Some((x, y)) = ctr(&g, t1) { ui.mouse_move(x, y); step(&mut ui, 10); println!("slider65 {tag} hover swatch {t1}: cur now {}", ui.grid65().map_or(-9, |g| g.cur)); }
            snap(&ui, "grid_hover");
            // wheel down one row over the grid
            let r0 = ui.grid65().map_or(-9, |g| g.cur_row); ui.wheel(-1.0); step(&mut ui, 10);
            println!("slider65 {tag} wheel down over grid: row {r0} -> {}", ui.grid65().map_or(-9, |g| g.cur_row));
            let r1 = ui.grid65().map_or(-9, |g| g.cur_row); ui.wheel(1.0); step(&mut ui, 10);
            println!("slider65 {tag} wheel up over grid: row {r1} -> {}", ui.grid65().map_or(-9, |g| g.cur_row));
            // press on swatch 0, drag to swatch 2, release = select
            let g = ui.grid65().unwrap();
            let (Some(p0), Some(p2)) = (ctr(&g, 0), ctr(&g, 2)) else { println!("slider65 {tag} FAIL swatch 0/2 not visible"); continue };
            ui.mouse_move(p0.0, p0.1); ui.mouse_button(true, true); step(&mut ui, 5);
            let c0 = ui.grid65().map_or(-9, |g| g.cur);
            ui.mouse_move((p0.0 + p2.0) * 0.5, p0.1); ui.mouse_move(p2.0, p2.1); step(&mut ui, 5);
            let c2 = ui.grid65().map_or(-9, |g| g.cur);
            snap(&ui, "grid_drag");
            let used = ui.mouse_button(true, false); step(&mut ui, 45);
            println!("slider65 {tag} grid press 0 -> cur {c0}, drag to 2 -> cur {c2}, release used {used}, grid still open {}", ui.grid65().is_some());
            snap(&ui, "grid_selected");
            println!("slider65 {tag} look: {:?}", ui.look().to_text().replace('\n', " | ").chars().take(300).collect::<String>());
        }
    }

    /// sr2pcrui60: dump retail tables for make-up / movement lists (names + raw xtbl to _engine_scratch/s60/pcrui/x).
    #[test]
    #[ignore]
    fn sr2pcrui60_dump() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let out = std::path::PathBuf::from("../../_engine_scratch/s60/pcrui/x");
        std::fs::create_dir_all(&out).unwrap();
        for v in &inst.vpps {
            for e in &v.entries {
                let l = e.name.to_ascii_lowercase();
                if !l.ends_with(".xtbl") { continue; }
                println!("pcrui60 xtbl {}", e.name);
                if ["makeup", "player_creation", "customiz", "anim_group", "style", "action", "personality", "taunt", "walk", "skin_color", "audio", "sound", "foley", "interface"].iter().any(|k| l.contains(k))
                    && let Some(b) = inst.read(&e.name) { let _ = std::fs::write(out.join(&e.name), b); }
            }
        }
        for v in &inst.vpps { for e in &v.entries { let l = e.name.to_ascii_lowercase(); if l.contains("menu") && (l.ends_with(".xsb_pc") || l.ends_with(".xwb_pc") || l.contains("sound") || l.ends_with(".xgs_pc") || l.ends_with(".aud_pc")) { println!("pcrui60 snd {}", e.name); } } }
    }
}
