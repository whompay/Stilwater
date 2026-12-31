// SPDX-License-Identifier: Apache-2.0
//! store89: the retail SR2 store screens (clothing_store.vint_doc + clothing_store.lua + menu_base) on the vint runtime
//! (sr2_vint.rs, same as the pcr01 creator in sr2_pcr59.rs). New file, owner store89 (session 89).
//! Switch: STILWATER_STORE89 (default ON, =0 = old shop87/next67 list menus).

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_STORE89").map_or(true, |v| v.trim() != "0"))
}

//
// RETAIL (VERIFIED, dump _engine_scratch/s89/store89/x via test store89_dump):
// - clothing_store.vint_doc only holds the price/style footer + 'preview unavailable' text; doc_dependency menu_base =
//   the same menu frame as the creator. clothing_store.lua builds: horizontal tabs = pcu_get_areas -> category list
//   (pcu_get_categories_in_area) -> item list (pcu_get_items_in_category, live preview after 0.4 s) -> item details
//   (CUST_MENU_COLOR palette -> colour grid, MENU_STYLE variants, CUST_MENU_WEAR_OPTION, STORE_PURCHASE_ITEM) ->
//   dialog_box confirm -> pcu_purchase_slot. Back on the top menu -> STORE_EXIT_WARNING dialog -> menu_close.
// - areas = customization_icons.xtbl (Head / Upper Body / Lower Body / ... DisplayName CUST_ICON_*, camera Angle/Distance/Offset),
//   categories = customization_categories.xtbl (Slots_Grid, optional Camera_Settings), stock = customization_stores.xtbl <Items>,
//   price = Base_Price + variant Price, style = Base_Respect_Bonus + variant Respect_Bonus (customization_items.xtbl).
// - cash: menu_base style cluster reads data item sr2_local_player_status_infrequent[0] (same as the HUD).
// GUESSED: pcu_* return orders follow the Lua unpacking (no engine source); slot index = our category index; only areas
//   with stock for the player's gender are listed; colour list = items_color_pool order; wear option picked by name
//   (the mesh is still chosen by the outfit flags); camera interpretation of Angle/Distance/Offset (target = 1.7 m + Offset.Y,
//   camera Distance m in front, pitched down Angle rad); logos/outfits/wardrobe not offered.

use crate::sr2_player::Sr2Look;
use crate::sr2_vint::{DV, VintHost};
use glam::Vec3;
use mlua::{MultiValue, Value};
use sr_formats::sr2_tables::Sr2Install;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, Debug)]
struct Cam { angle: f32, dist: f32, off_y: f32 }

#[derive(Clone, Debug)]
struct Area { display: String, cats: Vec<usize>, cam: Cam }

#[derive(Clone, Debug)]
struct Cat { name: String, display: String, slots: Vec<String>, cam: Option<Cam>, anim94: (String, String) /* pose94: retail Male/Female_Animations (State, Animation) */ }

#[derive(Clone, Debug)]
struct Item { it: crate::sr2_wear::CustItem, cat: usize, style: i64, var_style: Vec<i64>, wears: Vec<String> }

/// preview / pick state of one category ('slot')
#[derive(Clone, Debug, PartialEq)]
struct Sel { item: i64, variant: i64, colors: [i64; 3], wear: i64 }

pub(crate) struct Data {
    store: String,
    title: String,
    female: bool,
    areas: Vec<Area>,
    cats: Vec<Cat>,
    items: Vec<Item>,
    /// items_color_pool: (name, display key, rgb)
    colors: Vec<(String, String, [f32; 3])>,
    /// committed look (what the player owns / wears) and the try-on look
    pub look: Sr2Look,
    pub preview: Sr2Look,
    sel: Vec<(usize, Sel)>,
    cam: Cam,
    building: bool,
    /// bought item names this visit (store67 fires the mission on_purchase callback)
    bought: Vec<String>,
    cash: i64,
    /// every customization item name (lower) -> slot (lower)
    slot_of: std::collections::HashMap<String, String>,
}

impl Data {
    fn worn_sel(&self, cat: usize) -> Option<Sel> {
        // the item of this category the committed look wears (variant / colours parsed from the variant string)
        for (name, var) in self.look.clothes.iter().rev() {
            let Some(k) = self.items.iter().position(|i| i.cat == cat && i.it.name.eq_ignore_ascii_case(name)) else { continue };
            let (v, cols, wear) = split_var(var);
            let it = &self.items[k].it;
            let vi = it.variants.iter().position(|x| x.name.eq_ignore_ascii_case(&v)).unwrap_or(0) as i64;
            let mut c = self.default_cols(k);
            for (i, n) in cols.iter().enumerate().take(3) { if let Some(ci) = self.colors.iter().position(|x| x.0.eq_ignore_ascii_case(n)) { c[i] = ci as i64; } }
            let w = self.items[k].wears.iter().position(|x| x.eq_ignore_ascii_case(&wear)).unwrap_or(0) as i64;
            return Some(Sel { item: k as i64, variant: vi, colors: c, wear: w });
        }
        None
    }
    fn default_cols(&self, k: usize) -> [i64; 3] {
        let mut c = [-1i64; 3];
        for (i, n) in self.items[k].it.default_colors.iter().enumerate().take(3) { c[i] = self.colors.iter().position(|x| x.0.eq_ignore_ascii_case(n)).map_or(-1, |p| p as i64); }
        c
    }
    fn defaults(&self, k: usize) -> Sel { Sel { item: k as i64, variant: 0, colors: self.default_cols(k), wear: 0 } }
    fn sel_of(&self, cat: usize) -> Option<Sel> {
        self.sel.iter().find(|x| x.0 == cat).map(|x| x.1.clone()).or_else(|| self.worn_sel(cat))
    }
    fn price(&self, s: &Sel) -> i64 {
        let Some(i) = self.items.get(s.item.max(0) as usize) else { return 0 };
        i.it.base_price as i64 + i.it.variants.get(s.variant.max(0) as usize).map_or(0, |v| v.price as i64)
    }
    fn style(&self, s: &Sel) -> i64 {
        let Some(i) = self.items.get(s.item.max(0) as usize) else { return 0 };
        i.style + i.var_style.get(s.variant.max(0) as usize).copied().unwrap_or(0)
    }
    /// look string for a pick: variant name + colours + wear option
    fn clothes_of(&self, s: &Sel) -> Option<(String, String)> {
        let i = self.items.get(s.item.max(0) as usize)?;
        let var = i.it.variants.get(s.variant.max(0) as usize).map(|v| v.name.clone()).unwrap_or_default();
        // positional channels: a channel with no pool pick keeps the item's retail default colour name
        let n = i.it.default_colors.len().min(3);
        let cols: Vec<String> = (0..n).map(|k| self.colors.get(s.colors[k].max(0) as usize).filter(|_| s.colors[k] >= 0).map(|x| x.0.clone()).unwrap_or_else(|| i.it.default_colors[k].clone())).collect();
        let wear = i.wears.get(s.wear.max(0) as usize).cloned().unwrap_or_default();
        let v = if cols.is_empty() && wear.is_empty() { var } else { format!("{var}|{}|{wear}", cols.join(";")) };
        Some((i.it.name.clone(), v))
    }
    /// apply a pick of category `cat` onto `look` (clashing slots dropped like next67 / sr2_player build_body)
    fn put(&self, look: &mut Sr2Look, cat: usize, s: Option<&Sel>) {
        let slots = &self.cats[cat].slots;
        // drop what this category's slots wear now
        let slot_of = |n: &str| self.slot_of.get(&n.to_ascii_lowercase()).cloned();
        look.clothes.retain(|(n, _)| slot_of(n).is_none_or(|sl| !slots.iter().any(|x| x.eq_ignore_ascii_case(&sl))));
        let Some(s) = s else { return };
        let Some((name, var)) = self.clothes_of(s) else { return };
        let slot = self.items[s.item as usize].it.slot.to_ascii_lowercase();
        let body = ["undershirt", "overshirt", "bottoms"];
        let clash = |a: &str| a == slot || (slot == "suit" && body.contains(&a)) || (a == "suit" && body.contains(&slot.as_str()));
        look.clothes.retain(|(n, _)| slot_of(n).is_none_or(|sl| !clash(&sl)));
        look.clothes.push((name, var));
    }
    fn rebuild_preview(&mut self) {
        let mut p = self.look.clone();
        for (cat, s) in self.sel.clone() { self.put(&mut p, cat, if s.item < 0 { None } else { Some(&s) }); }
        self.preview = p;
    }
}

/// 'VARIANT|C1;C2;C3|WEAR' -> parts (plain 'VARIANT' = no colours / wear)
pub(crate) fn split_var(v: &str) -> (String, Vec<String>, String) {
    let mut it = v.split('|');
    let var = it.next().unwrap_or("").to_string();
    let cols = it.next().map(|c| c.split(';').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()).unwrap_or_default();
    let wear = it.next().unwrap_or("").to_string();
    (var, cols, wear)
}

fn load_data(inst: &Sr2Install, store: &str, look: &Sr2Look) -> Data {
    let female = look.preset.to_ascii_lowercase().starts_with("female");
    let xs = |n: &str| inst.read(n).map(|d| String::from_utf8_lossy(&d).to_string()).unwrap_or_default();
    let tag = |s: &str, t: &str| -> Option<String> { let a = s.find(&format!("<{t}>"))? + t.len() + 2; let b = s[a..].find(&format!("</{t}>"))? + a; Some(s[a..b].trim().to_string()) };
    let tags = |s: &str, t: &str| -> Vec<String> { s.split(&format!("<{t}>")).skip(1).filter_map(|r| r.split(&format!("</{t}>")).next()).map(|x| x.trim().to_string()).collect() };
    let cam = |s: &str| -> Option<Cam> {
        let c = tag(s, "Camera_Settings").unwrap_or_else(|| s.to_string());
        Some(Cam { angle: tag(&c, "Angle")?.parse().ok()?, dist: tag(&c, "Distance")?.parse().ok()?, off_y: tag(&c, "Y").and_then(|v| v.parse().ok()).unwrap_or(0.0) })
    };
    // stock + title
    let stores = xs("customization_stores.xtbl");
    let mut stock: Vec<String> = Vec::new();
    let mut title = store.replace('_', " ");
    for part in stores.split("<Store>").skip(1) {
        let part = part.split("</Store>").next().unwrap_or("");
        if !tag(part, "Name").is_some_and(|n| n.eq_ignore_ascii_case(store)) { continue; }
        if let Some(d) = tag(part, "DisplayName") { title = d; }
        stock = tags(part, "Item");
        break;
    }
    // categories
    let cx = xs("customization_categories.xtbl");
    let table = cx.split("<TableTemplates>").next().unwrap_or("");
    let mut cats = Vec::new();
    let table = table.replace("\r\n", "\n");
    for c in table.split("\n\t<Category>").skip(1) {
        let c = c.split("\n\t</Category>").next().unwrap_or("");
        let Some(name) = tag(c, "Name") else { continue };
        let slots = tags(c, "Slot");
        let slots_grid = tag(c, "Slots_Grid").map(|g| tags(&g, "Slot")).unwrap_or(slots);
        // pose94: retail customization_categories <Male_Animations>/<Female_Animations> = State loop + Animation action of this category
        let anim94 = tag(c, if female { "Female_Animations" } else { "Male_Animations" }).or_else(|| tag(c, "Male_Animations")).map(|a| (tag(&a, "State").unwrap_or_default(), tag(&a, "Animation").unwrap_or_default())).unwrap_or_default();
        cats.push(Cat { display: tag(c, "DisplayName").unwrap_or_else(|| name.clone()), name, slots: slots_grid, cam: c.contains("<Camera_Settings>").then(|| cam(c)).flatten(), anim94 });
    }
    // items in stock (gender filtered)
    let all = crate::sr2_wear::load_items(inst);
    let ix = xs("customization_items.xtbl");
    let mut items = Vec::new();
    for n in &stock {
        let Some(it) = all.iter().find(|c| c.name.eq_ignore_ascii_case(n)) else { continue };
        let g = crate::sr2_creator::gender_of(it);
        if g != 'u' && (g == 'w') != female { continue; }
        let slot = it.slot.to_ascii_lowercase();
        let Some(cat) = cats.iter().position(|c| c.slots.iter().any(|s| s.eq_ignore_ascii_case(&slot))) else { log::info!("store89: {n} slot '{slot}' in no category"); continue };
        let rec = ix.find(&format!("<Name>{}</Name>", it.name)).map(|a| { let r = &ix[a..]; &r[..r.find("</Customization_Item>").unwrap_or(r.len())] }).unwrap_or("");
        let style = tag(rec, "Base_Respect_Bonus").and_then(|v| v.parse().ok()).unwrap_or(0);
        let var_style = tags(rec, "Respect_Bonus").iter().map(|v| v.parse().unwrap_or(0)).collect();
        let mut wears: Vec<String> = Vec::new();
        for w in &it.wears { if !wears.iter().any(|x| x.eq_ignore_ascii_case(&w.wear)) { wears.push(w.wear.clone()); } }
        items.push(Item { it: it.clone(), cat, style, var_style, wears });
    }
    items.sort_by_key(|i| i.cat);
    // areas
    let icons = xs("customization_icons.xtbl");
    let mut areas = Vec::new();
    for ic in icons.split("<Icon>").skip(1) {
        let ic = ic.split("</Icon>").next().unwrap_or("");
        if tag(ic, "Outfits_Only").is_some_and(|v| v.eq_ignore_ascii_case("yes")) { continue; }
        let cs: Vec<usize> = tags(ic, "Category").iter().filter_map(|n| cats.iter().position(|c| c.name.eq_ignore_ascii_case(n))).filter(|c| items.iter().any(|i| i.cat == *c)).collect();
        if cs.is_empty() { continue; }
        areas.push(Area { display: tag(ic, "DisplayName").unwrap_or_default(), cats: cs, cam: cam(ic).unwrap_or(Cam { angle: 0.23, dist: 2.0, off_y: -0.45 }) });
    }
    // clothing colours
    let mut colors = Vec::new();
    if let Ok(x) = inst.xtbl("items_color_pool") {
        for r in x.records() {
            let (Some(n), Some(rr), Some(g), Some(b)) = (r.get("Name"), r.f32("Color/R"), r.f32("Color/G"), r.f32("Color/B")) else { continue };
            colors.push((n.trim().to_string(), r.get("DisplayName").unwrap_or("").trim().to_string(), [rr / 255.0, g / 255.0, b / 255.0]));
        }
    }
    log::info!("store89: store {store} '{title}' female {female}: {} stock -> {} items, {} areas {:?}, {} categories used, {} colours", stock.len(), items.len(), areas.len(), areas.iter().map(|a| &a.display).collect::<Vec<_>>(), items.iter().map(|i| i.cat).collect::<HashSet<_>>().len(), colors.len());
    let cam0 = areas.first().map_or(Cam { angle: 0.23, dist: 3.0, off_y: -1.0 }, |a| a.cam.clone());
    Data { store: store.to_string(), title, female, areas, cats, items, colors, look: look.clone(), preview: look.clone(), sel: Vec::new(), cam: cam0, building: false, bought: Vec::new(), cash: crate::sr2_shop87::cash87(), slot_of: all.iter().map(|c| (c.name.to_ascii_lowercase(), c.slot.to_ascii_lowercase())).collect() }
}

fn s(lua: &mlua::Lua, t: &str) -> Value { lua.create_string(t).map(Value::String).unwrap_or(Value::Nil) }
fn num(v: Option<&Value>) -> Option<f64> { match v? { Value::Integer(i) => Some(*i as f64), Value::Number(n) => Some(*n), _ => None } }
fn int(v: Option<&Value>, d: i64) -> i64 { num(v).map_or(d, |x| x as i64) }
fn vstr(v: Option<&Value>) -> String { match v { Some(Value::String(s)) => s.to_string_lossy().to_string(), _ => String::new() } }
fn ret(v: impl IntoIterator<Item = Value>) -> mlua::Result<MultiValue> { Ok(MultiValue::from_iter(v)) }
fn call(lua: &mlua::Lua, f: &str, args: Vec<Value>) {
    if let Ok(Value::Function(fun)) = lua.globals().raw_get::<Value>(f) && let Err(e) = fun.call::<MultiValue>(MultiValue::from_iter(args)) { log::warn!("store89 cb {f}: {e}"); }
}

/// the 37 values of pcu_get_slot_info / pcu_get_item_defaults (order = clothing_store.lua unpacking)
fn slot_values(lua: &mlua::Lua, d: &Data, slot: i64, sel: Option<&Sel>) -> Vec<Value> {
    let ii = |v: i64| Value::Integer(v);
    let ff = |v: f32| Value::Number(v as f64);
    let Some(sel) = sel.filter(|x| x.item >= 0 && (x.item as usize) < d.items.len()) else {
        let mut v = vec![ii(slot), ii(-1), Value::Nil, s(lua, ""), ii(0), ii(-1), Value::Nil, s(lua, ""), ii(0)];
        for _ in 0..3 { v.extend([ii(-1), ff(0.0), ff(0.0), ff(0.0)]); }
        v.extend([ii(0), ii(-1), Value::Nil, s(lua, ""), ii(0), ii(-1), Value::Nil, s(lua, ""), ii(-1), ff(0.0), ff(0.0), ff(0.0), ii(0), ii(0), ii(0), ii(0)]);
        return v;
    };
    let it = &d.items[sel.item as usize];
    let var = it.it.variants.get(sel.variant.max(0) as usize);
    let ncol = it.it.default_colors.len().min(3) as i64;
    let mut v = vec![ii(slot), ii(sel.item), Value::Nil, s(lua, &it.it.display), ii(it.it.variants.len() as i64), ii(sel.variant), Value::Nil, s(lua, var.map_or("", |x| x.display.as_str())), ii(ncol)];
    for k in 0..3 {
        let c = sel.colors[k];
        let rgb = d.colors.get(c.max(0) as usize).map_or([0.0; 3], |x| x.2);
        v.extend([ii(c), ff(rgb[0]), ff(rgb[1]), ff(rgb[2])]);
    }
    let wn = it.wears.get(sel.wear.max(0) as usize).cloned().unwrap_or_default();
    v.extend([ii(it.wears.len() as i64), ii(if it.wears.is_empty() { -1 } else { sel.wear }), Value::Nil, s(lua, &wn)]);
    v.extend([ii(0), ii(-1), Value::Nil, s(lua, ""), ii(-1), ff(1.0), ff(1.0), ff(0.0)]);
    v.extend([ii(d.style(sel)), ii(d.price(sel)), ii(0), ii(0)]);
    v
}

fn install(vint: &VintHost, st: Rc<RefCell<Data>>) -> mlua::Result<()> {
    let h = &vint.host;
    let b = |v: bool| ret([Value::Boolean(v)]);
    for n in ["hud_hide", "hud_fade_out", "event_tracking_interface_enter", "event_tracking_interface_exit", "event_tracking_interface_tab_change_string", "pcu_category_nav_clear_slot", "pcu_clear_obscured_slots", "pcu_set_suits_active_category", "pcu_reset_handle", "pcu_report_logos", "pcu_report_outfits", "pcu_report_avail_mp_badges", "pcu_set_mp_badge", "pcu_wear_store_outfit", "pcu_wear_outfit", "pcu_wear_current_clothing", "pcu_remove_clothing", "pcu_delete_outfit", "pcu_create_outfit", "pcu_discard_slot", "pcu_purchase_outfit"] {
        h.register(n, |_, _| ret([]))?;
    }
    for n in ["pcu_is_item_owned", "pcu_is_underwear_category", "pcu_is_bra_category", "pcu_bra_required", "pcu_is_item_needed_for_outfit", "pcu_is_current_item_worn", "mp_is_enabled", "pcu_can_create_outfit"] {
        h.register(n, move |_, _| b(false))?;
    }
    let c = st.clone();
    h.register("pcu_is_streaming_done", move |_, _| ret([Value::Boolean(!c.borrow().building)]))?;
    let c = st.clone();
    h.register("pcu_get_store_info", move |lua, _| { let d = c.borrow(); ret([s(lua, &d.store), s(lua, &d.title), Value::Boolean(false), Value::Boolean(false)]) })?;
    let c = st.clone();
    h.register("pcu_get_areas", move |lua, a| {
        let cb = vstr(a.get(1));
        let list: Vec<String> = c.borrow().areas.iter().map(|x| x.display.clone()).collect();
        for (i, l) in list.iter().enumerate() { call(lua, &cb, vec![Value::Integer(i as i64), Value::Nil, s(lua, l)]); }
        ret([])
    })?;
    let c = st.clone();
    h.register("pcu_get_categories_in_area", move |lua, a| {
        let area = int(a.get(0), -1);
        let cb = vstr(a.get(1));
        let list: Vec<(usize, String)> = { let d = c.borrow(); d.areas.get(area.max(0) as usize).map(|ar| ar.cats.iter().map(|k| (*k, d.cats[*k].display.clone())).collect()).unwrap_or_default() };
        if let Some(ar) = { let d = c.borrow(); d.areas.get(area.max(0) as usize).map(|x| x.cam.clone()) } { c.borrow_mut().cam = ar; }
        // store90: tattoo parlour: retail Obscure_Grid hides the clothes over the tattoo area (tat90 strip: 2 = legs too, 1 = torso / arms)
        if let Some(disp) = c.borrow().areas.get(area.max(0) as usize).map(|x| x.display.to_ascii_uppercase()) { STRIP90.with(|t| { let mut v = t.get(); if v[0] > 0 { v[0] = if disp.contains("LEGS") { 2 } else { 1 }; t.set(v); } }); }
        for (k, l) in list { call(lua, &cb, vec![Value::Integer(k as i64), Value::Nil, s(lua, &l)]); }
        ret([])
    })?;
    let c = st.clone();
    h.register("pcu_set_active_category", move |_, a| {
        let cat = int(a.get(0), -1);
        let area = int(a.get(1), -1);
        let mut d = c.borrow_mut();
        let cam = d.cats.get(cat.max(0) as usize).and_then(|x| x.cam.clone()).or_else(|| d.areas.get(area.max(0) as usize).map(|x| x.cam.clone()));
        if let Some(cm) = cam { d.cam = cm; }
        if let Some(a) = d.cats.get(cat.max(0) as usize).map(|x| x.anim94.clone()) { crate::sr2_pose94::set94(&a.0, &a.1, true); } // pose94: retail category state loop + 'Choose' action
        ret([])
    })?;
    let c = st.clone();
    h.register("pcu_get_items_in_category", move |lua, a| {
        let cat = int(a.get(0), -1);
        let cb = vstr(a.get(1));
        let list: Vec<(usize, String, i64, i64)> = { let d = c.borrow(); d.items.iter().enumerate().filter(|(_, i)| i.cat as i64 == cat).map(|(k, i)| { let sl = d.defaults(k); (k, i.it.display.clone(), d.price(&sl), d.style(&sl)) }).collect() };
        for (k, l, p, st_) in list { call(lua, &cb, vec![Value::Integer(k as i64), Value::Nil, s(lua, &l), Value::Boolean(false), Value::Integer(p), Value::Integer(st_), Value::Integer(-1), Value::Boolean(true)]); }
        ret([])
    })?;
    let c = st.clone();
    h.register("pcu_is_wearing_item", move |_, a| {
        let k = int(a.get(0), -1);
        let d = c.borrow();
        let w = d.items.get(k.max(0) as usize).is_some_and(|i| k >= 0 && d.look.clothes.iter().any(|(n, _)| n.eq_ignore_ascii_case(&i.it.name)));
        b(w)
    })?;
    let c = st.clone();
    h.register("pcu_get_item_defaults", move |lua, a| {
        let k = int(a.get(0), -1);
        let d = c.borrow();
        let Some(it) = d.items.get(k.max(0) as usize) else { return ret(slot_values(lua, &d, -1, None)) };
        // the worn pick when the player wears this item, else the retail defaults
        let sel = d.worn_sel(it.cat).filter(|x| x.item == k).unwrap_or_else(|| d.defaults(k as usize));
        ret(slot_values(lua, &d, it.cat as i64, Some(&sel)))
    })?;
    h.register("pcu_get_owned_item_info", |_, _| ret([]))?;
    let c = st.clone();
    h.register("pcu_get_slot_info", move |lua, a| {
        let slot = int(a.get(0), -1);
        let d = c.borrow();
        let sel = if slot >= 0 { d.sel_of(slot as usize) } else { None };
        ret(slot_values(lua, &d, slot, sel.as_ref()))
    })?;
    let c = st.clone();
    h.register("pcu_set_slot_info", move |_, a| {
        let slot = int(a.get(0), -1);
        if slot < 0 { return ret([]); }
        let sel = Sel { item: int(a.get(1), -1), variant: int(a.get(2), 0).max(0), colors: [int(a.get(4), -1), int(a.get(5), -1), int(a.get(6), -1)], wear: int(a.get(7), 0).max(0) };
        let mut d = c.borrow_mut();
        d.sel.retain(|x| x.0 != slot as usize);
        d.sel.push((slot as usize, sel.clone()));
        d.rebuild_preview();
        log::info!("store89: preview slot {slot} {sel:?} -> {:?}", d.clothes_of(&sel));
        if let Some(a) = d.cats.get(slot as usize).map(|x| x.anim94.clone()) { crate::sr2_pose94::set94(&a.0, &a.1, true); } // pose94: try-on -> retail 'Choose' action (GUESSED trigger)
        ret([])
    })?;
    let c = st.clone();
    h.register("pcu_set_slots_empty", move |_, a| {
        let cat = int(a.get(0), -1);
        let mut d = c.borrow_mut();
        if cat >= 0 { d.sel.retain(|x| x.0 != cat as usize); d.sel.push((cat as usize, Sel { item: -1, variant: 0, colors: [-1; 3], wear: 0 })); d.rebuild_preview(); }
        ret([])
    })?;
    let c = st.clone();
    h.register("pcu_clear_preview_slot", move |_, _| { let mut d = c.borrow_mut(); d.sel.clear(); d.rebuild_preview(); ret([]) })?;
    let c = st.clone();
    h.register("pcu_get_variants", move |lua, a| {
        let slot = int(a.get(0), -1);
        let cb = vstr(a.get(1));
        let list: Vec<String> = { let d = c.borrow(); d.sel_of(slot.max(0) as usize).and_then(|x| d.items.get(x.item.max(0) as usize).map(|i| i.it.variants.iter().map(|v| v.display.clone()).collect())).unwrap_or_default() };
        for (i, l) in list.iter().enumerate() { call(lua, &cb, vec![Value::Integer(i as i64), Value::Nil, s(lua, l)]); }
        ret([])
    })?;
    let c = st.clone();
    h.register("pcu_get_wear_options", move |lua, a| {
        let slot = int(a.get(0), -1);
        let cb = vstr(a.get(1));
        let list: Vec<String> = { let d = c.borrow(); d.sel_of(slot.max(0) as usize).and_then(|x| d.items.get(x.item.max(0) as usize).map(|i| i.wears.clone())).unwrap_or_default() };
        for (i, l) in list.iter().enumerate() { call(lua, &cb, vec![Value::Integer(i as i64), Value::Nil, s(lua, l)]); }
        ret([])
    })?;
    let c = st.clone();
    h.register("pcu_report_item_colors", move |lua, a| {
        let cb = vstr(a.get(0));
        let list = c.borrow().colors.clone();
        for (i, (n, disp, rgb)) in list.iter().enumerate() { call(lua, &cb, vec![Value::Integer(i as i64), Value::Nil, s(lua, if disp.is_empty() { n } else { disp }), Value::Number(rgb[0] as f64), Value::Number(rgb[1] as f64), Value::Number(rgb[2] as f64)]); }
        ret([])
    })?;
    let c = st.clone();
    h.register("pcu_purchase_slot", move |_, a| {
        let slot = int(a.get(0), -1);
        let mut d = c.borrow_mut();
        let Some(sel) = d.sel_of(slot.max(0) as usize).filter(|x| x.item >= 0) else { return ret([]) };
        let price = d.price(&sel);
        if !crate::sr2_shop87::spend87(price) { log::info!("store89: purchase refused (cash {} < {price})", crate::sr2_shop87::cash87()); return ret([]); }
        let mut lk = d.look.clone();
        d.put(&mut lk, slot as usize, Some(&sel));
        let name = d.items[sel.item as usize].it.name.clone();
        let saved = crate::sr2_player::save_look(&lk);
        log::info!("store89: BOUGHT '{name}' {:?} ${price} -> look clothes {:?} (save_look {saved}), cash now {}", d.clothes_of(&sel), lk.clothes, crate::sr2_shop87::cash87());
        d.look = lk;
        d.sel.retain(|x| x.0 != slot as usize);
        d.rebuild_preview();
        d.bought.push(name);
        d.cash = crate::sr2_shop87::cash87();
        ret([])
    })?;
    // award_style(kind, amount, preview) -> amount (style meter not modelled, GUESSED)
    h.register("award_style", |_, a| ret([Value::Integer(int(a.get(1), 0))]))?;
    Ok(())
}

/// One open store visit: vint host + data.
pub(crate) struct Store89 {
    vint: VintHost,
    d: Rc<RefCell<Data>>,
    held: Vec<(String, winit::keyboard::KeyCode, f32)>,
    qa: Vec<(f32, String)>,
    clock: f32,
    last_look: Option<Sr2Look>,
    closed: bool,
    cam: Option<[f32; 4]>,
    /// store90: the retail document of this visit (clothing_store / weapon_store / liquor_store)
    doc: &'static str,
}

impl Store89 {
    pub(crate) fn open(store: &str, look: Sr2Look) -> anyhow::Result<Store89> {
        let inst = Arc::new(Sr2Install::find_default().ok_or_else(|| anyhow::anyhow!("no SR2 install"))?);
        let vint = VintHost::new(inst.clone())?;
        let d = Rc::new(RefCell::new(load_data(&inst, store, &look)));
        install(&vint, d.clone()).map_err(|e| anyhow::anyhow!("store89 natives: {e}"))?;
        crate::sr2_pose94::open94("Cust Stand"); // pose94: retail customization stand while the store screen is up (before the doc: its first category sets the anims)
        let dlg = vint.load("dialog_box");
        let doc = vint.load("clothing_store");
        // after the load: menu_store_init subscribes to the cash item; the first set is the 'update' it waits for
        vint.set_item("sr2_local_player_status_infrequent", vec![DV::N(crate::sr2_shop87::cash87() as f64), DV::N(0.0), DV::B(false), DV::Nil, DV::Nil, DV::B(false)]);
        if doc == 0 { anyhow::bail!("clothing_store did not load"); }
        // store90: tattoo parlour (Rusty's Needle stock = tattoo slots) -> strip the covered clothes while the store is open
        let tat = crate::sr2_shop87::store90_on() && d.borrow().items.iter().any(|i| crate::sr2_tat90::is_tattoo_slot(&i.it.slot));
        STRIP90.with(|t| t.set([u8::from(tat), 0]));
        if tat { log::info!("store90: tattoo store {store}: try-on strip on (tat90)"); }
        log::info!("store89: retail clothing_store open for {store} (dialog_box doc {dlg}, doc {doc}); stubs {:?}", vint.host.stubbed());
        let qa = std::env::var("STILWATER_STORE89_QA").unwrap_or_default().split(',').filter_map(|p| { let (t, e) = p.split_once(':')?; Some((t.trim().parse().ok()?, e.trim().to_string())) }).collect();
        Ok(Store89 { vint, d, held: Vec::new(), qa, clock: 0.0, last_look: None, closed: false, cam: None, doc: "clothing_store" })
    }

    pub(crate) fn finished(&self) -> bool { self.closed || self.vint.ui.borrow().doc_find(self.doc) == 0 } // store90: own doc

    pub(crate) fn frame(&mut self, dt: f32, down: &HashSet<winit::keyboard::KeyCode>, building: bool) {
        self.held.retain(|(_, k, _)| down.contains(k));
        let mut fire = Vec::new();
        for (ev, _, t) in self.held.iter_mut() {
            let before = *t;
            *t += dt;
            if before < 0.35 && *t >= 0.35 { fire.push(ev.clone()); } else if before >= 0.35 && ((*t - 0.35) / 0.08).floor() > ((before - 0.35) / 0.08).floor() { fire.push(ev.clone()); }
        }
        for e in fire { self.vint.input(&e); }
        self.clock += dt;
        while let Some((t, _)) = self.qa.first() && *t <= self.clock { let (_, e) = self.qa.remove(0); log::info!("store89 QA input {e} at {:.1}s", self.clock); self.vint.input(&e); }
        self.d.borrow_mut().building = building;
        let cash = crate::sr2_shop87::cash87();
        self.vint.set_item("sr2_local_player_status_infrequent", vec![DV::N(cash as f64), DV::N(0.0), DV::B(false), DV::Nil, DV::Nil, DV::B(false)]);
        self.vint.frame(dt);
    }

    pub(crate) fn key(&mut self, code: winit::keyboard::KeyCode) -> bool {
        use winit::keyboard::KeyCode as K;
        // SR2 PC keys (vint_lib.lua): Enter select, Esc back, Ctrl/Shift = LT/RT tabs; + arrows/WASD, Q/E tabs (same map as the creator)
        let ev = match code {
            K::ArrowUp | K::KeyW => "nav_up",
            K::ArrowDown | K::KeyS => "nav_down",
            K::ArrowLeft | K::KeyA => "nav_left",
            K::ArrowRight | K::KeyD => "nav_right",
            K::Enter | K::NumpadEnter | K::Space => "select",
            K::Escape | K::Backspace => "back",
            K::ControlLeft | K::ControlRight | K::KeyQ | K::PageUp => "scroll_left",
            K::ShiftLeft | K::ShiftRight | K::KeyE | K::PageDown | K::Tab => "scroll_right",
            _ => return true,
        };
        if ev.starts_with("nav_") && !self.held.iter().any(|(_, k, _)| *k == code) { self.held.push((ev.to_string(), code, 0.0)); }
        self.vint.input(ev);
        true
    }

    pub(crate) fn draw(&self, out: &mut Vec<sr_ui::UiQuad>, w: f32, h: f32) { self.vint.render(out, w, h); }
    pub(crate) fn upload(&self, renderer: &mut sr_render::Renderer) { self.vint.ui.borrow_mut().upload(renderer); }

    /// retail store camera (customization_icons / categories Angle, Distance, Offset; GUESSED interpretation), eased.
    pub(crate) fn camera(&mut self, feet: Vec3, facing: f32, dt: f32) -> Option<(Vec3, Vec3, f32)> {
        if self.doc != "clothing_store" { return None; } // store90: weapon / food stores keep the game camera (GUESSED)
        let c = self.d.borrow().cam.clone();
        let want = [c.angle, c.dist, c.off_y, 50.0];
        let cur = self.cam.get_or_insert(want);
        let k = 1.0 - (-6.0 * dt.clamp(0.0, 0.25)).exp();
        for i in 0..4 { cur[i] += (want[i] - cur[i]) * k; }
        let [ang, dist, off_y, fov] = *cur;
        let fwd = Vec3::new(-facing.sin(), 0., -facing.cos());
        let target = feet + Vec3::Y * (1.6 + off_y); // 1.6 = head centre (GUESSED; Offset.Y -1.05 = legs)
        // the menu sits on the left of the screen: aim a little left of the player so he stands right of centre (GUESSED)
        let right = (-fwd).cross(Vec3::Y).normalize_or_zero();
        let target = target - right * (dist * 0.22);
        let pos = target + fwd * (dist * ang.cos()) + Vec3::Y * (dist * ang.sin()) + right * 0.0;
        Some((pos, target, fov))
    }
}

thread_local! {
    static OPEN: RefCell<Option<Store89>> = const { RefCell::new(None) };
    static BOUGHT: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// store90: tattoo store strip level [wanted, applied] (crate::sr2_tat90::set_strip90)
    static STRIP90: std::cell::Cell<[u8; 2]> = const { std::cell::Cell::new([0, 0]) };
}

/// store90: strip level back to normal when a store closes (the caller rebuilds the body with the returned look).
fn unstrip90() { if STRIP90.with(|t| t.replace([0, 0]))[1] != 0 { crate::sr2_tat90::set_strip90(0); } }

// shop93 (s93): STORE SCREEN FACING. User (user_store_facing.png): in the clothing store the player model + camera must turn the other
// way so the player faces the store door. The store camera is built from the player facing (Store89::camera), so turning the player
// turns both. RETAIL (VERIFIED shops_sr2_city.cts dump _engine_scratch/s87/shop87): the `<DIST>_<key>_store` customer navpoint $Orient
// yaw (fwd (sin y,0,cos y)) faces the counter/clerk; its reverse points at the `<key>_front` nav (RL_Slop / AP_tat / AP_liq dot +0.99).
// The exact retail try-on placement is exe code (clothing_store.lua only calls store_set_camera_pos) -> 'reverse of the _store yaw' is
// GUESSED from the user's report. STILWATER_SHOP93=0 = old (player keeps the facing he had at the counter).
pub(crate) fn shop93_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SHOP93").map_or(true, |v| v.trim() != "0"))
}

thread_local! {
    /// shop93: facing already applied for the open store screen
    static FACED93: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// shop93: retail customer navs `*_store` of shops_sr2_city.cts (retail pos, $Orient yaw), loaded once.
fn store_navs93() -> &'static Vec<(String, Vec3, f32)> {
    static N: std::sync::OnceLock<Vec<(String, Vec3, f32)>> = std::sync::OnceLock::new();
    N.get_or_init(|| {
        let Some(inst) = Sr2Install::find_default() else { return Vec::new() };
        let Some(d) = inst.read("shops_sr2_city.cts") else { log::warn!("shop93: shops_sr2_city.cts missing"); return Vec::new() };
        let Ok(c) = sr_cutscene::parse(&d) else { log::warn!("shop93: shops_sr2_city.cts parse failed"); return Vec::new() };
        let v: Vec<(String, Vec3, f32)> = c.scene().navpoints.into_iter().filter(|p| p.name.to_ascii_lowercase().ends_with("_store"))
            .filter_map(|p| Some((p.name.clone(), p.position?, p.orientation.and_then(|o| o.angle)?))).collect();
        log::info!("shop93: {} retail store customer navs", v.len());
        v
    })
}

/// shop93: once per clothing_store-doc screen open (clothing / jewelry / tattoo counters): the player facing that looks at the store
/// door = reverse of the nearest retail `_store` nav yaw (engine facing = -yaw: X mirrored, customer facing = PI - yaw).
/// No nav within 4 m: 180 deg turn from the current facing (GUESSED). Weapon / food screens (game camera) are not turned.
pub(crate) fn face93(feet: Vec3, facing: f32) -> Option<f32> {
    if !shop93_on() || FACED93.with(|f| f.replace(true)) { return None; }
    if OPEN.with(|o| o.borrow().as_ref().map(|s| s.doc)) != Some("clothing_store") { return None; }
    let rp = Vec3::new(-feet.x, feet.y, feet.z); // engine -> retail
    let near = store_navs93().iter().map(|n| (n, (n.1 - rp).length())).filter(|x| x.1 < 4.0).min_by(|a, b| a.1.total_cmp(&b.1));
    let f = match near {
        Some((n, d)) => { log::info!("shop93: store screen: player faces the door = reverse of retail {} yaw {:.3} ({d:.1} m) -> facing {:.3} (was {facing:.3})", n.0, n.2, -n.2); -n.2 }
        None => { log::info!("shop93: store screen: no retail _store nav within 4 m -> 180 deg turn (GUESSED) from {facing:.3}"); facing + std::f32::consts::PI }
    };
    Some(f)
}

/// store89: true while the retail store screen is up (modal: the map skips gameplay + HUD).
pub(crate) fn open89() -> bool { OPEN.with(|o| o.borrow().is_some()) }

/// store89: open the retail store `store` (customization_stores Name) for the current look. False = failed (caller keeps the old menu).
pub(crate) fn start89(store: &str) -> bool {
    if !on() { return false; }
    let look = crate::sr2_player::load_look();
    match Store89::open(store, look) {
        Ok(s) => { OPEN.with(|o| *o.borrow_mut() = Some(s)); FACED93.with(|f| f.set(false)); true } // shop93: turn the player once on this open
        Err(e) => { log::warn!("store89: retail store failed, old list instead: {e:#}"); false }
    }
}

/// store89: one frame while open. Returns a look to show on the player (try-on preview; the committed look on close).
pub(crate) fn frame89(renderer: &mut sr_render::Renderer, keys: &HashSet<winit::keyboard::KeyCode>, cur: Option<&Sr2Look>, building: bool, dt: f32) -> Option<Sr2Look> {
    OPEN.with(|o| {
        let mut g = o.borrow_mut();
        let st = g.as_mut()?;
        st.frame(dt, keys, building);
        st.upload(renderer);
        let bought: Vec<String> = std::mem::take(&mut st.d.borrow_mut().bought);
        if !bought.is_empty() { BOUGHT.with(|b| b.borrow_mut().extend(bought)); }
        if st.finished() {
            // store90: try-on strip was on -> unstrip and send a one-frame rebuild look first (set_look skips a look equal to the current one,
            // so the jumpsuit never came back after buying the previewed tattoo; 11664 a_19). Next frame closes normally with the real look.
            if STRIP90.with(|t| t.get())[1] != 0 { unstrip90(); let mut tmp = st.d.borrow().look.clone(); tmp.clothes.push(("store90 rebuild".into(), String::new())); log::info!("store90: tattoo strip off, rebuilding body"); return Some(tmp); }
            unstrip90(); // store90
            let l = st.d.borrow().look.clone();
            log::info!("store89: store closed; look clothes {:?}", l.clothes);
            *g = None;
            return Some(l);
        }
        let p = st.d.borrow().preview.clone();
        // store90: tattoo strip level changed -> set it and rebuild the body (same look)
        let v = STRIP90.with(|t| t.get());
        if v[0] != v[1] { crate::sr2_tat90::set_strip90(v[0]); STRIP90.with(|t| t.set([v[0], v[0]])); log::info!("store90: tattoo strip {}", v[0]); let mut tmp = p.clone(); tmp.clothes.push(("store90 rebuild".into(), String::new())); st.last_look = Some(tmp.clone()); return Some(tmp); } // store90: one-frame rebuild look (same look = no rebuild), real preview next frame
        if cur != Some(&p) && st.last_look.as_ref() != Some(&p) { st.last_look = Some(p.clone()); return Some(p); }
        None
    })
}

/// store89: store camera for this frame (None when closed).
pub(crate) fn camera89(feet: Vec3, facing: f32, dt: f32) -> Option<(Vec3, Vec3, f32)> {
    OPEN.with(|o| o.borrow_mut().as_mut().and_then(|s| s.camera(feet, facing, dt)))
}

/// store89: keys go to the store while it is open (true = used).
pub(crate) fn key89(code: winit::keyboard::KeyCode) -> bool {
    OPEN.with(|o| o.borrow_mut().as_mut().is_some_and(|s| s.key(code)))
}

/// store89: draw the retail store screen.
pub(crate) fn draw89(out: &mut Vec<sr_ui::UiQuad>, w: f32, h: f32) {
    OPEN.with(|o| if let Some(s) = o.borrow().as_ref() { s.draw(out, w, h); });
}

/// store89: items bought since the last call (store67 fires the mission on_purchase callback, e.g. tss02).
pub(crate) fn take_bought89() -> Vec<String> { BOUGHT.with(|b| std::mem::take(&mut *b.borrow_mut())) }

/// store89: close at once (teardown / walked away), reverting any try-on. Returns the committed look.
pub(crate) fn close89() -> Option<Sr2Look> {
    unstrip90(); // store90
    OPEN.with(|o| o.borrow_mut().take().map(|s| s.d.borrow().look.clone()))
}

// ---------------- store90 (session 90): retail weapon_store / liquor_store screens on the same runtime ----------------
// RETAIL (VERIFIED, weapon_store.lua / liquor_store.lua + their vint_docs, doc_dependency menu_base; natives = the calls those
// scripts make that no Lua file defines): weapon_store_get_is_cache / is_melee_store / set_cache / change_weapon /
// purchase_weapon(category, id) / purchase_ammo(id), responders weapon_store_populate_weapons(category) + weapon_store_populate_ammo;
// liquor_store_check_slots(id, highlight) / liquor_store_make_purchase(id), responders liquor_store_get_menu_data + liquor_store_add_items.
// GUESSED: return values of the natives (from the Lua unpacking), responders answered synchronously, weapon preview in hand
// (weapon_store_change_weapon) not done, food goes straight to health (no food inventory), game camera kept (no store camera).

/// store90: one weapon / food store visit (rows from sr2_shop87::wares90).
struct Shop90 { action: String, title: String, title_key: Option<String>, melee: bool, food: bool, wares: Vec<crate::sr2_shop87::Ware90> }

fn install90(vint: &VintHost, sh: Rc<RefCell<Shop90>>) -> mlua::Result<()> {
    let h = &vint.host;
    for n in ["hud_hide", "hud_fade_out", "hud_fade_in", "hud_element_fade", "hud_inventory_food_show", "hud_inventory_food_hide", "hud_inventory_food_highlight_slot", "event_tracking_interface_enter", "event_tracking_interface_exit", "weapon_store_set_cache"] {
        h.register(n, |_, _| ret([]))?;
    }
    h.register("weapon_store_get_is_cache", |_, _| ret([Value::Boolean(false)]))?;
    let c = sh.clone();
    h.register("weapon_store_is_melee_store", move |_, _| ret([Value::Boolean(c.borrow().melee)]))?;
    let c = sh.clone();
    h.register("weapon_store_change_weapon", move |_, a| { let id = int(a.get(1), -1); log::info!("store90: browse {} {:?}", vstr(a.get(0)), c.borrow().wares.get(id.max(0) as usize).map(|w| w.name.clone())); ret([]) })?;
    let c = sh.clone();
    h.register("weapon_store_purchase_weapon", move |_, a| {
        let id = int(a.get(1), -1);
        let w = c.borrow().wares.get(id.max(0) as usize).cloned();
        if let Some(w) = w { crate::sr2_shop87::buy_weapon90(&w); }
        ret([])
    })?;
    let c = sh.clone();
    h.register("weapon_store_purchase_ammo", move |_, a| {
        let id = int(a.get(0), -1);
        let w = c.borrow().wares.get(id.max(0) as usize).cloned();
        if let Some(w) = w { crate::sr2_shop87::buy_ammo90(&w); }
        ret([])
    })?;
    // liquor_store_check_slots(id, true) -> food slot to highlight (-1 none); (id) -> inv_full 0 = room (no food inventory, GUESSED)
    h.register("liquor_store_check_slots", |lua, a| if matches!(a.get(1), Some(Value::Boolean(true))) { ret([Value::Integer(-1)]) } else { ret([Value::Integer(0), s(lua, ""), s(lua, "")]) })?;
    let c = sh.clone();
    h.register("liquor_store_make_purchase", move |_, a| {
        let id = int(a.get(0), -1);
        let w = c.borrow().wares.get(id.max(0) as usize).cloned();
        if let Some(w) = w { crate::sr2_shop87::buy_food90(&w); }
        ret([])
    })?;
    // insert values: + '{N:text_tag_crc}' (string crc -> text) and '{N:image}' (inline bitmap, dropped) tokens used by liquor_store.lua
    // prompts, '%%' -> '%' (Lua gsub escape in 'benefit .. "%%"'; '% %' collapsed, GUESSED). Only on this store's host.
    let ui = vint.ui.clone();
    h.register("vint_insert_values_in_string", move |lua, a| {
        let tag = |x: &str| -> String { ui.borrow().strings.get(&crate::sr2_vint::vcrc(x)).cloned().unwrap_or_else(|| x.to_string()) };
        let mut out = tag(&vstr(a.get(0)));
        if let Some(Value::Table(t)) = a.get(1) {
            for i in 0..10 {
                let v: Value = t.raw_get(i).unwrap_or(Value::Nil);
                let (plain, crc) = match &v {
                    Value::String(x) => (tag(&x.to_string_lossy()), None),
                    Value::Integer(n) => (n.to_string(), Some(*n as u32)),
                    Value::Number(n) => (if n.fract() == 0.0 { format!("{}", *n as i64) } else { format!("{n}") }, Some(*n as i64 as u32)),
                    _ => continue,
                };
                while let Some(k) = out.find(&format!("{{{i}:")) {
                    let Some(e) = out[k..].find('}') else { break };
                    let fmt = out[k + 3 + i.to_string().len() - 1..k + e].to_string();
                    let rep = if fmt == "text_tag_crc" { crc.and_then(|c| ui.borrow().strings.get(&c).cloned()).unwrap_or_else(|| plain.clone()) } else if fmt == "image" { String::new() } else { plain.clone() };
                    out.replace_range(k..k + e + 1, &rep);
                }
                out = out.replace(&format!("{{{i}}}"), &plain);
            }
        }
        let out = out.replace("%%", "%").replace("% %", "%");
        ret([s(lua, &out)])
    })?;
    // data responders: answered at once (vint_lib.lua vint_dataresponder_request loops until vint_dataresponder_finished = true)
    let c = sh.clone();
    let ui = vint.ui.clone();
    h.register("vint_internal_dataresponder_request", move |lua, a| {
        let name = vstr(a.get(0));
        let cb = vstr(a.get(1));
        let ii = |v: i64| Value::Integer(v);
        let b = |v: bool| Value::Boolean(v);
        match name.as_str() {
            "liquor_store_setup_menu" => { // responder name (callback liquor_store_get_menu_data)
                let d = c.borrow();
                let crc = d.title_key.as_deref().map_or(0, |k| crate::sr2_vint::vcrc(k) as i64);
                call(lua, &cb, vec![ii(crc), ii(if d.food { 0 } else { 1 })]);
            }
            "liquor_store_populate_menu" => { // responder name (callback liquor_store_add_items)
                let rows: Vec<_> = c.borrow().wares.clone();
                for w in rows { call(lua, &cb, vec![s(lua, &w.label), ii(crate::sr2_vint::vcrc(&w.label_key) as i64), s(lua, &w.icon), ii(w.price), ii(w.heal.unwrap_or(0.0) as i64)]); }
            }
            "weapon_store_populate_weapons" => {
                let cat = vstr(a.get(3));
                let rows: Vec<(usize, crate::sr2_shop87::Ware90)> = c.borrow().wares.iter().cloned().enumerate().filter(|(_, w)| w.cat.eq_ignore_ascii_case(&cat)).collect();
                for (id, w) in rows {
                    let own = crate::sr2_weap75::owned87(&w.name);
                    let (cur, max) = own.map_or((0, 0), |o| (o.0 as i64, o.1 as i64));
                    call(lua, &cb, vec![s(lua, &w.label), s(lua, &w.icon), ii(w.price), b(own.is_some()), b(own.is_some()), ii(id as i64), ii(cur), ii(max), b(false), b(false)]);
                }
            }
            "weapon_store_populate_ammo" => {
                let rows: Vec<(usize, crate::sr2_shop87::Ware90)> = c.borrow().wares.iter().cloned().enumerate().collect();
                for (id, w) in rows {
                    let Some((cur, max, _)) = crate::sr2_weap75::owned87(&w.name) else { continue };
                    call(lua, &cb, vec![s(lua, &w.ammo_label), s(lua, &w.icon), s(lua, &w.ammo_icon), ii(w.ammo_price), ii(w.clip as i64), ii(cur as i64), ii(max as i64), ii(id as i64)]);
                }
            }
            _ => {
                let vals: Vec<DV> = a.iter().skip(2).map(|v| match v { Value::Boolean(b) => DV::B(*b), Value::Integer(i) => DV::N(*i as f64), Value::Number(n) => DV::N(*n), Value::String(s) => DV::S(s.to_string_lossy().to_string()), _ => DV::Nil }).collect();
                ui.borrow_mut().responder_reqs.push((name, cb, vals));
            }
        }
        ret([])
    })?;
    Ok(())
}

impl Store89 {
    /// store90: open the retail weapon_store / liquor_store screen for a shop87 counter.
    fn open90(action: &str, title: &str, title_key: Option<&str>, look: Sr2Look) -> anyhow::Result<Store89> {
        let doc_name = crate::sr2_shop87::kind90(action).ok_or_else(|| anyhow::anyhow!("no retail store screen for '{action}'"))?;
        let inst = Arc::new(Sr2Install::find_default().ok_or_else(|| anyhow::anyhow!("no SR2 install"))?);
        let wares = crate::sr2_shop87::wares90(action);
        let food = wares.iter().any(|w| w.heal.is_some());
        let sh = Rc::new(RefCell::new(Shop90 { action: action.to_string(), title: title.to_string(), title_key: title_key.map(str::to_string), melee: action.starts_with("melee"), food, wares }));
        let vint = VintHost::new(inst.clone())?;
        let d = Rc::new(RefCell::new(Data { store: action.to_string(), title: title.to_string(), female: false, areas: Vec::new(), cats: Vec::new(), items: Vec::new(), colors: Vec::new(), look: look.clone(), preview: look, sel: Vec::new(), cam: Cam { angle: 0.23, dist: 3.0, off_y: -1.0 }, building: false, bought: Vec::new(), cash: crate::sr2_shop87::cash87(), slot_of: Default::default() }));
        install90(&vint, sh.clone()).map_err(|e| anyhow::anyhow!("store90 natives: {e}"))?;
        let dlg = vint.load("dialog_box");
        let doc = vint.load(doc_name);
        vint.set_item("sr2_local_player_status_infrequent", vec![DV::N(crate::sr2_shop87::cash87() as f64), DV::N(0.0), DV::B(false), DV::Nil, DV::Nil, DV::B(false)]);
        if doc == 0 { anyhow::bail!("{doc_name} did not load"); }
        { let s = sh.borrow(); log::info!("store90: retail {doc_name} open for '{}' ('{}' key {:?}, {} rows, food {}, melee {}) dialog_box doc {dlg}, doc {doc}; stubs {:?}", s.action, s.title, s.title_key, s.wares.len(), s.food, s.melee, vint.host.stubbed()); }
        let qa = std::env::var("STILWATER_STORE89_QA").unwrap_or_default().split(',').filter_map(|p| { let (t, e) = p.split_once(':')?; Some((t.trim().parse().ok()?, e.trim().to_string())) }).collect();
        crate::sr2_pose94::open94("stand"); // pose94: weapon / food screens: plain retail stand (GUESSED)
        Ok(Store89 { vint, d, held: Vec::new(), qa, clock: 0.0, last_look: None, closed: false, cam: None, doc: doc_name })
    }
}

/// store90: open the retail weapon / food / liquor store screen for a shop87 counter (`action` = cts Trigger action). False = failed.
pub(crate) fn start90(action: &str, title: &str, title_key: Option<&str>) -> bool {
    if !on() || !crate::sr2_shop87::store90_on() { return false; }
    match Store89::open90(action, title, title_key, crate::sr2_player::load_look()) {
        Ok(s) => { OPEN.with(|o| *o.borrow_mut() = Some(s)); true }
        Err(e) => { log::warn!("store90: retail store failed, old list instead: {e:#}"); false }
    }
}

#[cfg(test)]
mod tests {
    /// store89 research: dump retail store UI files (vint_doc/lua/xtbl) + a readable object tree of each vint_doc.
    fn pn(k: u32) -> String {
        const N: &[&str] = &["anchor", "offset", "scale", "tint", "alpha", "visible", "depth", "rotation", "image", "image_crc", "source_se", "text_tag", "text_tag_crc", "font", "text_scale", "force_case", "auto_offset", "clip_size", "clip_enabled", "render_mode", "target_name", "target_property", "target_handle", "start_value", "end_value", "start_time", "duration", "end_event", "start_event", "per_frame_event", "is_paused", "state", "loop_mode", "max_loops", "algorithm", "start_angle", "end_angle", "word_wrap", "wrap_width", "horz_align", "vert_align", "line_frame_enable", "line_frame_w", "line_frame_m", "line_frame_e", "leading", "unscaled_size", "screen_size", "shadow_enabled", "outline_enabled", "screen_nw", "screen_se", "mask", "doc_handle"];
        N.iter().find(|n| crate::sr2_vint::vcrc(n) == k).map_or_else(|| format!("{k:08x}"), |n| n.to_string())
    }

    #[test]
    #[ignore]
    fn store89_dump() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("store89 dump: no install"); return };
        let dir = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../_engine_scratch/s89/store89/x"));
        let _ = std::fs::create_dir_all(&dir);
        let keys = ["store", "cust", "pcu", "menu_", "dialog_box", "vint_lib", "tattoo", "barber", "surgeon", "btn_tips", "style", "wardrobe", "clothing", "food", "weapon_s"];
        let mut list = String::new();
        for v in &inst.vpps {
            let vn = v.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            for e in &v.entries {
                let n = e.name.to_ascii_lowercase();
                if !keys.iter().any(|k| n.contains(k)) { continue; }
                list.push_str(&format!("{vn}\t{}\t{}\n", e.name, e.size));
                let want = n.ends_with(".lua") || n.ends_with(".vint_doc") || (n.ends_with(".xtbl") && e.size < 3_000_000);
                if !want { continue; }
                let Some(b) = inst.read(&e.name) else { continue };
                let _ = std::fs::write(dir.join(&e.name), &b);
                if n.ends_with(".vint_doc") && let Some(pd) = crate::sr2_vint::parse_doc(&b) {
                    let mut t = format!("pegs {:?}\nmeta {:?}\n", pd.pegs, pd.meta);
                    fn walk(o: &crate::sr2_vint::PObj, d: usize, t: &mut String) {
                        t.push_str(&format!("{}{} [{}] {:?}\n", "  ".repeat(d), o.name, o.kind, o.props.iter().map(|(k, v)| (pn(*k), v.clone())).collect::<Vec<_>>()));
                        for c in &o.children { walk(c, d + 1, t); }
                    }
                    for o in &pd.objs { walk(o, 0, &mut t); }
                    let _ = std::fs::write(dir.join(format!("{}.txt", e.name)), t);
                }
            }
        }
        let _ = std::fs::write(dir.join("_list.txt"), &list);
        println!("store89 dump: {} lines", list.lines().count());
    }

    /// store89: run the retail clothing store headless (Sloppy Seconds, female + male look), press keys, save shots.
    #[test]
    #[ignore]
    fn store89_shots() {
        let _ = env_logger::builder().is_test(true).filter_level(log::LevelFilter::Info).try_init();
        unsafe { std::env::set_var("STILWATER_SHOP87_CASH", "770"); }
        let dir = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../_engine_scratch/s89/store89/shots"));
        std::fs::create_dir_all(&dir).unwrap();
        let (w, h) = (1280usize, 720usize);
        let mut bg = vec![0u8; w * h * 4];
        for y in 0..h { for x in 0..w { let o = (y * w + x) * 4; let v = 40 + ((x / 40 + y / 40) % 2) as u8 * 20; bg[o] = v; bg[o + 1] = v + 10; bg[o + 2] = v; bg[o + 3] = 255; } }
        for (tag, preset) in [("f", "female_white"), ("m", "male_white")] {
            let look = crate::sr2_player::Sr2Look { preset: preset.into(), ..Default::default() };
            let mut st = match super::Store89::open("Sloppy_Seconds", look) { Ok(s) => s, Err(e) => { println!("store89: open failed {e:#}"); return } };
            let step = |st: &mut super::Store89, n: usize| for _ in 0..n { st.frame(1.0 / 60.0, &std::collections::HashSet::new(), false); };
            let shot = |st: &super::Store89, name: &str| {
                let mut q = Vec::new();
                st.draw(&mut q, w as f32, h as f32);
                let img = crate::sr2_pcr59::raster(&st.vint.ui.borrow(), &q, w, h, &bg);
                let _ = sr_render::save_png(&dir.join(format!("{tag}_{name}.png")), w as u32, h as u32, &img);
                let d = st.d.borrow();
                println!("store89 shot {tag}_{name}: {} quads cam {:?} preview {:?}", q.len(), d.cam, d.preview.clothes);
            };
            step(&mut st, 90);
            shot(&st, "00_top");
            let seq: &[(&str, &str)] = &[("scroll_right", "01_tab2"), ("scroll_left", "02_tab1"), ("select", "03_items"), ("nav_down", "04_item2"), ("select", "05_details"), ("select", "06_colors"), ("nav_right", "07_color_r"), ("select", "08_color_pick"), ("nav_down", "09_down"), ("nav_down", "10_down"), ("select", "11_buy_dialog"), ("select", "12_bought"), ("back", "13_back"), ("back", "14_exit_dialog"), ("select", "15_exit_yes")];
            for (ev, name) in seq {
                let used = st.vint.input(ev);
                step(&mut st, 50);
                println!("store89 input {ev} used={used}");
                shot(&st, name);
            }
            println!("store89 {tag} finished={} look {:?} cash {}", st.finished(), st.d.borrow().look.clothes, crate::sr2_shop87::cash87());
            println!("store89 stubs: {:?}", st.vint.host.stubbed());
            for e in st.vint.host.errors().iter().take(30) { println!("store89 ERR {e}"); }
        }
    }

    /// store90: run the retail weapon_store / liquor_store screens headless (Friendly Fire, Freckle Bitch's, liquor), press keys, save shots.
    #[test]
    #[ignore]
    fn store90_shots() {
        let _ = env_logger::builder().is_test(true).filter_level(log::LevelFilter::Info).try_init();
        unsafe { std::env::set_var("STILWATER_SHOP87_CASH", "5000"); }
        let dir = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../_engine_scratch/s90/store90/shots"));
        std::fs::create_dir_all(&dir).unwrap();
        let (w, h) = (1280usize, 720usize);
        let mut bg = vec![0u8; w * h * 4];
        for y in 0..h { for x in 0..w { let o = (y * w + x) * 4; let v = 40 + ((x / 40 + y / 40) % 2) as u8 * 20; bg[o] = v; bg[o + 1] = v + 10; bg[o + 2] = v; bg[o + 3] = 255; } }
        let runs: &[(&str, &str, &str, Option<&str>, &[(&str, &str)])] = &[
            ("w", "weapon store", "Friendly Fire", Some("WPNSTOR_TITLE_FRIENDLY_FIRE"), &[("scroll_right", "01_pistol"), ("nav_right", "02_pistol2"), ("select", "03_buy_dialog"), ("select", "04_bought"), ("scroll_left", "05_ammo"), ("select", "06_ammo_buy"), ("scroll_right", "07_pistol"), ("scroll_right", "08_smg"), ("scroll_right", "09_shotgun"), ("back", "10_exit_dialog"), ("select", "11_exit_yes")]),
            ("f", "freckle bitches", "Freckle Bitch's", Some("FRECKLE_BITCH_NAME"), &[("nav_right", "01_item2"), ("select", "02_buy_dialog"), ("select", "03_bought"), ("back", "04_exit_dialog"), ("select", "05_exit_yes")]),
            ("l", "liquor store", "Brown Baggers", Some("LIQUORSTORE_STORE_NAME_1"), &[("nav_right", "01_item2"), ("select", "02_buy_dialog"), ("select", "03_bought"), ("back", "04_exit_dialog")]),
        ];
        for (tag, action, title, key, seq) in runs {
            let look = crate::sr2_player::Sr2Look { preset: "male_white".into(), ..Default::default() };
            let mut st = match super::Store89::open90(action, title, *key, look) { Ok(s) => s, Err(e) => { println!("store90: open {action} failed {e:#}"); continue } };
            let step = |st: &mut super::Store89, n: usize| for _ in 0..n { st.frame(1.0 / 60.0, &std::collections::HashSet::new(), false); };
            let shot = |st: &super::Store89, name: &str| {
                let mut q = Vec::new();
                st.draw(&mut q, w as f32, h as f32);
                let img = crate::sr2_pcr59::raster(&st.vint.ui.borrow(), &q, w, h, &bg);
                let _ = sr_render::save_png(&dir.join(format!("{tag}_{name}.png")), w as u32, h as u32, &img);
                println!("store90 shot {tag}_{name}: {} quads cash {}", q.len(), crate::sr2_shop87::cash87());
            };
            step(&mut st, 90);
            shot(&st, "00_top");
            for (ev, name) in seq.iter() {
                let used = st.vint.input(ev);
                step(&mut st, 50);
                println!("store90 {tag} input {ev} used={used}");
                shot(&st, name);
            }
            println!("store90 {tag} finished={} cash {}", st.finished(), crate::sr2_shop87::cash87());
            println!("store90 stubs: {:?}", st.vint.host.stubbed());
            for e in st.vint.host.errors().iter().take(30) { println!("store90 ERR {e}"); }
        }
        // tattoo parlour = the retail clothing_store screen with Rusty's Needle stock
        let look = crate::sr2_player::Sr2Look { preset: "male_white".into(), ..Default::default() };
        if let Ok(mut st) = super::Store89::open("Rusty's_Needle", look) {
            let step = |st: &mut super::Store89, n: usize| for _ in 0..n { st.frame(1.0 / 60.0, &std::collections::HashSet::new(), false); };
            step(&mut st, 90);
            for (i, ev) in ["", "select", "select", "nav_down", "select", "back", "back", "scroll_right", "select", "select", "back", "back", "scroll_right", "select", "select"].iter().enumerate() {
                if !ev.is_empty() { st.vint.input(ev); }
                step(&mut st, 50);
                let mut q = Vec::new();
                st.draw(&mut q, w as f32, h as f32);
                let img = crate::sr2_pcr59::raster(&st.vint.ui.borrow(), &q, w, h, &bg);
                let _ = sr_render::save_png(&dir.join(format!("t_{i:02}.png")), w as u32, h as u32, &img);
                println!("store90 t_{i:02} {ev}: strip {:?} preview {:?}", super::STRIP90.with(|t| t.get()), st.d.borrow().preview.clothes);
            }
            for e in st.vint.host.errors().iter().take(30) { println!("store90 ERR {e}"); }
        }
    }
}
