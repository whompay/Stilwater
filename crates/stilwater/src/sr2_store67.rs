// SPDX-License-Identifier: Apache-2.0
//! next67: SR2 after the jailbreak - tss02 'Buy some new clothes at Sloppy Seconds' and the story beats after it.
//! New file, owner next67 (session 67). STILWATER_NEXT67=0 = old behaviour.
//!
//! RETAIL (VERIFIED on the s64 dump of tss02.lua / mission_start_sr2_city.cts / customization_stores.xtbl):
//! - tss02_change_clothes waits for get_dist(player, "mission_start_sr2_city_$tss02_shop_entrance") <= 10 and then
//!   get_dist(player, "shops_sr2_city_$RL_Slop_store") <= 1.5 (cashier), then > 4 (left the cashier) -> 'Teenay'.
//!   Those navpoints are NOT in tss02.cts: they live in the city files mission_start_sr2_city.cts / shops_sr2_city.cts.
//!   The engine only loaded <mission>.cts -> get_dist() = 1000 forever = tss02 stuck on 'Buy some new clothes'.
//!   navs67() adds the city navpoints (names not already in the mission cts).
//! - on_purchase(cb) -> cb(store_type, item, player); tss02_item_purchased sets Tss02_clothes_purchased for "clothing".
//! - Sloppy_Seconds store (customization_stores.xtbl, DisplayName CLOTHES_STORE_TITLE) sells 9 items (arm sweatbands,
//!   baseball cap, basic backpack, basic T-shirt, basic wristbands, Basketball jersey, doo rag 1).
//! GUESSED: store opens with E at the cashier (1.5 m, retail action prompt), simple list UI (not the retail vint
//! clothing_store.lua screens / store camera), items cost nothing (no SR2 cash yet), cashier nav -> store by name
//! ('slop' = Sloppy_Seconds), the bought item replaces its slot in the saved look (sr2_player::Sr2Look clothes).

use crate::sr2_mission::Io;
use glam::Vec3;
use mlua::{MultiValue, Value};
use sr_formats::sr2_tables::Sr2Install;
use sr_script::ScriptHost;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_NEXT67").map_or(true, |v| v.trim() != "0")) // next69: ON (verified job cutscene10_8161: store -> purchase -> Head to TeeNay -> TSSP02-01 -> courthouse timer)
}

/// one store line: retail item name, display text, slot, price
#[derive(Clone, Debug)]
struct Line67 { item: String, label: String, slot: String, price: i32 }

#[derive(Default)]
struct St67 {
    /// cashier navs (retail coords) -> store name
    cashiers: Vec<(String, Vec3, String)>,
    /// next69: counters read (mission start or free roam)
    cash_loaded: bool,
    /// next69: free roam load tried
    free_tried: bool,
    /// store whose lines are loaded
    loaded: Option<String>,
    lines: Vec<Line67>,
    title: String,
    /// store open at this cashier
    open: Option<String>,
    sel: usize,
    near: Option<String>,
    purchase_cb: Option<String>,
    bought: Vec<String>,
    look: Option<crate::sr2_player::Sr2Look>,
    msg: Option<(String, f32)>,
    log_t: f32,
    warp_done: Vec<usize>,
}

thread_local! { static ST: RefCell<St67> = RefCell::new(St67::default()); }
// prompt95: cashier trigger -> retail '$Trigger action' (clothing store / jewelry store / tattoo parlor), + the trigger the player is at
thread_local! { static K95: RefCell<(std::collections::HashMap<String, String>, Option<String>)> = RefCell::new(Default::default()); }
/// prompt95: retail store kind of the cashier the player stands at.
pub(crate) fn near_kind95() -> Option<String> { K95.with(|m| { let m = m.borrow(); m.1.as_ref().and_then(|k| m.0.get(k).cloned()) }) }

fn arg_str(a: &MultiValue, i: usize) -> Option<String> {
    match a.get(i)? { Value::String(s) => Some(s.to_string_lossy().to_string()), _ => None }
}

/// next67: city navpoints used by mission scripts by name (mission_start_sr2_city_$*, shops_sr2_city_$*) -> io.navs
/// (only names the mission cts does not define). Hook: sr2_mission.rs Sr2Mission::new after the <mission>.cts block.
pub(crate) fn navs67(inst: &Sr2Install, navs: &mut HashMap<String, (Vec3, f32)>) {
    if !on() { return; }
    dump69(inst);
    let mut n = 0;
    for f in ["mission_start_sr2_city.cts", "shops_sr2_city.cts"] {
        let Some(d) = inst.read(f) else { log::warn!("next67: {f} missing"); continue };
        let Ok(c) = sr_cutscene::parse(&d) else { log::warn!("next67: {f} parse failed"); continue };
        for p in c.scene().navpoints {
            let Some(pos) = p.position else { continue };
            let k = p.name.to_ascii_lowercase();
            if !navs.contains_key(&k) { navs.insert(k, (pos, p.orientation.and_then(|o| o.angle).unwrap_or(0.0))); n += 1; }
        }
    }
    log::info!("next67: +{n} city navpoints (mission_start/shops_sr2_city.cts)");
    cashiers69(inst);
}

/// next69: every clothing / jewelry store counter of the city (free roam too). RETAIL (VERIFIED, dump
/// _engine_scratch/s69/next69/x): shops_sr2_city.cts `$Trigger: "shops_sr2_city_$<DIST>_<key>_store"` with
/// `$Trigger action: "clothing store"` / `"jewelry store"`, box around its start nav; customization_stores.xtbl
/// `<Store><Name>` lists its `<Shop>`s as "<DIST> <shop words>" (e.g. "RL Sloppy Seconds", "BAR On Thin Ice").
/// GUESSED: trigger -> store match = same district code + the key (digits dropped, e.g. slop2 -> slop) found in the
/// shop words ('brand' in 'branded', 'tat' in 'tattoo'); tattoo parlors / plastic surgeons / barbers not handled.
fn cashiers69(inst: &Sr2Install) {
    if ST.with(|s| s.borrow().cash_loaded) { return; }
    ST.with(|s| s.borrow_mut().cash_loaded = true);
    let Some(d) = inst.read("shops_sr2_city.cts") else { return };
    let Ok(c) = sr_cutscene::parse(&d) else { return };
    let navs: HashMap<String, Vec3> = c.scene().navpoints.into_iter().filter_map(|p| Some((p.name.to_ascii_lowercase(), p.position?))).collect();
    let x = inst.read("customization_stores.xtbl").map(|x| String::from_utf8_lossy(&x).to_string()).unwrap_or_default();
    let mut shops: Vec<(String, String)> = Vec::new(); // (shop words lowercase, store name)
    for part in x.split("<Store>").skip(1) {
        let part = part.split("</Store>").next().unwrap_or("");
        let name = part.split("<Name>").nth(1).and_then(|r| r.split("</Name>").next()).unwrap_or("").trim().to_string();
        for sh in part.split("<Shop>").skip(1).filter_map(|r| r.split("</Shop>").next()) { shops.push((sh.trim().to_ascii_lowercase(), name.clone())); }
    }
    let mut cash = Vec::new();
    let mut miss = Vec::new();
    for t in c.objects_named("Trigger") {
        let Some(name) = t.name.clone() else { continue };
        let act = t.field("Trigger action").and_then(|d| d.value.as_text()).unwrap_or("").to_ascii_lowercase();
        if act != "clothing store" && act != "jewelry store" && !(act == "tattoo parlor" && crate::sr2_shop87::on()) { continue; } // shop87: + tattoo parlors (Rusty's Needle)
        let k = name.to_ascii_lowercase();
        let nav = t.field("Start nav").and_then(|d| d.value.as_text()).map(|n| n.to_ascii_lowercase()).unwrap_or_else(|| k.clone());
        let Some(&pos) = navs.get(&nav) else { continue };
        let tail = k.rsplit('$').next().unwrap_or(&k).trim_end_matches("_store");
        let (dist, key) = tail.split_once('_').unwrap_or(("", tail));
        let key: String = key.chars().filter(|c| c.is_ascii_alphabetic()).collect();
        let key3: String = key.chars().take(3).collect();
        let hit = shops.iter().find(|(w, _)| w.split_whitespace().next() == Some(dist) && w.contains(&key))
            .or_else(|| shops.iter().find(|(w, _)| w.split_whitespace().next() == Some(dist) && w.split_whitespace().skip(1).any(|x| x.starts_with(&key3))));
        K95.with(|m| { m.borrow_mut().0.insert(k.clone(), act.clone()); }); // prompt95: trigger -> retail $Trigger action (store kind)
        match hit { Some((_, st)) => cash.push((k, pos, st.clone())), None => miss.push(k) }
    }
    log::info!("next69: {} store counters {:?}; unmatched {:?}", cash.len(), cash.iter().map(|c| (&c.0, &c.2)).collect::<Vec<_>>(), miss);
    ST.with(|s| s.borrow_mut().cashiers = cash);
}

/// next69 research: STILWATER_NEXT69_DUMP="a.cts,b.xtbl,*store*" writes those retail members (and, for '*pat*', the list of
/// top-level member names containing pat) to ../_engine_scratch/s69/next69/x (cwd = stilwater). Once per process.
fn dump69(inst: &Sr2Install) {
    static DONE: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    let Ok(spec) = std::env::var("STILWATER_NEXT69_DUMP") else { return };
    if DONE.set(()).is_err() { return; }
    let out = std::path::PathBuf::from("../_engine_scratch/s69/next69/x");
    let _ = std::fs::create_dir_all(&out);
    for it in spec.split(',').map(str::trim).filter(|x| !x.is_empty()) {
        if let Some(pat) = it.strip_prefix('*').and_then(|r| r.strip_suffix('*')) {
            let pat = pat.to_ascii_lowercase();
            let names: Vec<String> = inst.vpps.iter().flat_map(|v| v.entries.iter().map(|e| e.name.clone())).filter(|n| n.to_ascii_lowercase().contains(&pat)).collect();
            let _ = std::fs::write(out.join(format!("list_{pat}.txt")), names.join("\n"));
            log::info!("next69 dump: *{pat}* {} names", names.len());
        } else {
            match inst.read(it) { Some(d) => { let _ = std::fs::write(out.join(it), &d); log::info!("next69 dump: {it} {} bytes", d.len()); } None => log::info!("next69 dump: {it} not found") }
        }
    }
}

/// next67: retail store natives (on_purchase). Hook: sr2_mission.rs after natives67 (esc67).
pub(crate) fn natives67(h: &ScriptHost, _io: &Rc<RefCell<Io>>) -> mlua::Result<()> {
    crate::sr2_tss69::natives69(h, _io)?; // next69: tss03+ natives
    if !on() { return Ok(()); }
    h.register("on_purchase", move |_, a| {
        let cb = arg_str(&a, 0).filter(|c| !c.is_empty());
        log::info!("next67 lua: on_purchase({cb:?})");
        ST.with(|s| s.borrow_mut().purchase_cb = cb);
        Ok(MultiValue::new())
    })?;
    Ok(())
}

fn load_store(st: &mut St67, store: &str) {
    st.loaded = Some(store.to_string());
    st.lines.clear(); // next69: one list per store
    st.title.clear();
    let Some(inst) = Sr2Install::find_default() else { return };
    let items = crate::sr2_wear::load_items(&inst);
    let strings = crate::sr2_wear::load_strings(&inst);
    let Some(x) = inst.read("customization_stores.xtbl") else { log::warn!("next67: customization_stores.xtbl missing"); return };
    let x = String::from_utf8_lossy(&x).to_string();
    for part in x.split("<Store>").skip(1) {
        let name = part.split("<Name>").nth(1).and_then(|r| r.split("</Name>").next()).unwrap_or("").trim();
        if !name.eq_ignore_ascii_case(store) { continue; }
        let disp = part.split("<DisplayName>").nth(1).and_then(|r| r.split("</DisplayName>").next()).unwrap_or("").trim();
        st.title = crate::sr2_wear::display_text(&strings, disp).unwrap_or_else(|| name.replace('_', " "));
        for it in part.split("<Item>").skip(1).filter_map(|r| r.split("</Item>").next()).map(str::trim) {
            let ci = items.iter().find(|c| c.name.eq_ignore_ascii_case(it));
            let label = ci.and_then(|c| crate::sr2_wear::display_text(&strings, &c.display)).unwrap_or_else(|| it.to_string());
            st.lines.push(Line67 { item: ci.map_or(it.to_string(), |c| c.name.clone()), label, slot: ci.map_or(String::new(), |c| c.slot.to_ascii_lowercase()), price: ci.map_or(0, |c| c.base_price) });
        }
        break;
    }
    log::info!("next67: store {store} '{}' {} items {:?}", st.title, st.lines.len(), st.lines.iter().map(|l| (&l.item, &l.slot, l.price)).collect::<Vec<_>>());
}

/// next67 frame (sr2_map update, after story64). `feet` = walker feet (engine). Returns a new player look after a
/// purchase (the map applies it with player.set_look).
pub(crate) fn frame67(mission: Option<&crate::sr2_mission::Sr2Mission>, feet: Vec3, look: Option<&crate::sr2_player::Sr2Look>, dt: f32) -> Option<crate::sr2_player::Sr2Look> {
    if !on() { return None; }
    let rp = Vec3::new(-feet.x, feet.y, feet.z); // engine -> retail
    // QA: STILWATER_NEXT67_QA_WARP="<mission s>:<nav>[;...]" = teleport the player to a navpoint (stands in for driving)
    if let Some(m) = mission { crate::sr2_tss69::frame69(&m.io); } // next69
    if let Some(m) = mission && let Ok(spec) = std::env::var("STILWATER_NEXT67_QA_WARP") {
        let mut io = m.io.borrow_mut();
        for (i, it) in spec.split(';').enumerate() {
            let Some((t, nav)) = it.split_once(':') else { continue };
            let Ok(t) = t.trim().parse::<f32>() else { continue };
            if io.t < t || ST.with(|s| s.borrow().warp_done.contains(&i)) { continue; }
            ST.with(|s| s.borrow_mut().warp_done.push(i));
            let nav = nav.trim().replace('%', "$").to_ascii_lowercase();
            match io.navs.get(&nav).copied().or_else(|| io.triggers.get(&nav).map(|g| (g.pos, 0.0))) { Some((p, y)) => { log::info!("next67 QA: warp to {nav} {p:?}"); io.teleport = Some((p + Vec3::Y * 0.3, y)); } None => log::info!("next67 QA: warp nav {nav} not found") } // next69: + triggers
        }
    }
    { // store89: purchases in the retail store screen -> mission on_purchase callback (tss02), like the old list
        let bought = crate::sr2_store89::take_bought89();
        if let Some(m) = mission && let Some(cb) = ST.with(|s| s.borrow().purchase_cb.clone()) { for item in bought { log::info!("store89: on_purchase callback {cb}(\"clothing\", \"{item}\")"); m.io.borrow_mut().fire.push((cb.clone(), vec!["clothing".into(), item, "#PLAYER1#".into()])); } }
    }
    if !ST.with(|s| { let st = s.borrow(); st.cash_loaded || st.free_tried }) { // next69: free roam stores (no mission loaded the city navs)
        ST.with(|s| s.borrow_mut().free_tried = true);
        if let Some(inst) = Sr2Install::find_default() { cashiers69(&inst); }
    }
    ST.with(|s| {
        let mut st = s.borrow_mut();
        if let Some((_, t)) = st.msg.as_mut() { *t -= dt; }
        if st.msg.as_ref().is_some_and(|m| m.1 <= 0.0) { st.msg = None; }
        let near = st.cashiers.iter().map(|c| (c.0.clone(), (c.1 - rp).length(), c.2.clone())).filter(|c| c.1 < 1.5).min_by(|a, b| a.1.total_cmp(&b.1));
        st.log_t -= dt;
        if st.log_t <= 0.0 && !st.cashiers.is_empty() {
            st.log_t = 3.0;
            let d = st.cashiers.iter().map(|c| (c.1 - rp).length()).fold(f32::MAX, f32::min);
            let nm = st.cashiers.iter().min_by(|a, b| (a.1 - rp).length().total_cmp(&(b.1 - rp).length())).map(|c| c.0.clone());
            log::info!("next67: player retail {rp:?} nearest store counter {d:.1} m ({nm:?}), store open {:?}", st.open);
        }
        if near.is_some() && st.near.is_none() { log::info!("next67: at the cashier {:?} -> 'Press E to shop' (GUESSED prompt)", near.as_ref().map(|n| &n.0)); }
        st.near = near.as_ref().map(|n| n.2.clone());
        K95.with(|m| m.borrow_mut().1 = near.as_ref().map(|n| n.0.clone())); // prompt95
        if st.open.is_some() && st.cashiers.iter().all(|c| (c.1 - rp).length() > 3.0) { log::info!("next67: walked away -> store closed"); st.open = None; }
        st.look.take().filter(|l| Some(l) != look)
    })
}

/// next67: key in SR2 walk mode (sr2_map key, before the mission). E at a cashier opens the store; in the store
/// Up/Down pick, Enter buys, Esc / E closes. True = used.
pub(crate) fn key67(code: winit::keyboard::KeyCode, mission: Option<&crate::sr2_mission::Sr2Mission>) -> bool {
    use winit::keyboard::KeyCode as K;
    if !on() { return false; }
    let mut fire = None;
    let used = ST.with(|s| {
        let mut st = s.borrow_mut();
        if st.open.is_none() {
            if code == K::KeyE && let Some(store) = st.near.clone() {
                if crate::sr2_store89::start89(&store) { log::info!("store89: E at the {store} counter -> retail store screen"); return true; } // store89: retail clothing_store screens (=0 old list)
                if st.loaded.as_deref() != Some(store.as_str()) { load_store(&mut st, &store); }
                log::info!("next67: store {store} OPEN ({} items)", st.lines.len());
                st.open = Some(store);
                st.sel = 0;
                return true;
            }
            return false;
        }
        match code {
            K::ArrowUp => { st.sel = st.sel.checked_sub(1).unwrap_or(st.lines.len().saturating_sub(1)); }
            K::ArrowDown => { st.sel = if st.lines.is_empty() { 0 } else { (st.sel + 1) % st.lines.len() }; }
            K::Escape | K::KeyE | K::Backspace => { log::info!("next67: store closed"); st.open = None; }
            K::Enter | K::Space => {
                let Some(l) = st.lines.get(st.sel).cloned() else { return true };
                if !crate::sr2_shop87::spend87(l.price as i64) { st.msg = Some(("You don't have enough cash".into(), 2.5)); return true; } // shop87: retail price charged
                let mut lk = crate::sr2_player::load_look();
                lk.clothes.retain(|(i, _)| !i.eq_ignore_ascii_case(&l.item));
                if !l.slot.is_empty() && let Some(inst) = Sr2Install::find_default() {
                    let items = crate::sr2_wear::load_items(&inst);
                    let body = ["undershirt", "overshirt", "bottoms"];
                    let clash = |a: &str| a == l.slot || (l.slot == "suit" && body.contains(&a)) || (a == "suit" && body.contains(&l.slot.as_str()));
                    lk.clothes.retain(|(i, _)| items.iter().find(|c| c.name.eq_ignore_ascii_case(i)).is_none_or(|c| !clash(&c.slot.to_ascii_lowercase())));
                }
                lk.clothes.push((l.item.clone(), String::new()));
                let saved = crate::sr2_player::save_look(&lk);
                log::info!("next67: BOUGHT '{}' ({}, retail price ${} (charged by shop87 when STILWATER_SHOP87 on)) -> look clothes {:?} saved {saved}", l.item, l.slot, l.price, lk.clothes);
                st.look = Some(lk);
                st.bought.push(l.item.clone());
                st.msg = Some((format!("Purchased: {}", l.label), 3.0));
                if let Some(cb) = st.purchase_cb.clone() { fire = Some((cb, l.item.clone())); }
            }
            _ => return false,
        }
        true
    });
    if let Some((cb, item)) = fire && let Some(m) = mission {
        log::info!("next67: on_purchase callback {cb}(\"clothing\", \"{item}\", #PLAYER1#)");
        m.io.borrow_mut().fire.push((cb, vec!["clothing".into(), item, "#PLAYER1#".into()]));
    }
    used
}

/// next67: true while the store list is open (movement keys belong to the menu).
pub(crate) fn open67() -> bool { on() && ST.with(|s| s.borrow().open.is_some()) }

/// next67: store prompt / list (GUESSED look: dark panel left, retail item names, selection bar).
pub(crate) fn draw67(out: &mut Vec<sr_ui::UiQuad>, font: &sr_ui::FontAtlas, w: f32, h: f32) {
    if !on() { return; }
    ST.with(|s| {
        let st = s.borrow();
        let px = (crate::sr2_vint::ui_h88(w, h) * 0.03).max(14.0); // hud88: 16:9 frame height (was h)
        let white = [1.0, 1.0, 1.0, 0.95];
        if let Some((m, _)) = &st.msg { sr_ui::text(out, font, m, w * 0.5, h * 0.80, px * 0.8, white, sr_ui::Align::Center); }
        if st.open.is_none() {
            if st.near.is_some() && !prompt94_on() { sr_ui::text(out, font, "Press E to shop", w * 0.5, h * 0.72, px * 0.8, white, sr_ui::Align::Center); } // prompt94: retail HUD help region instead
            return;
        }
        let (fx88, fw88) = crate::sr2_vint::ui_x88(w, h); // hud88: panel in the 16:9 frame (was raw w: 1024 px wide on 21:9)
        let (x, y, pw) = (fx88 + fw88 * 0.06, h * 0.18, fw88 * 0.34);
        let lh = px * 1.25;
        // next69: scroll window (Sloppy Seconds has 45 retail items - the list ran off the screen)
        let rows = ((h * if crate::sr2_shop87::store90_on() { 0.44 } else { 0.70 } - lh * 3.0) / lh).floor().max(4.0) as usize; // store90: panel ends above the minimap
        let first = if st.lines.len() <= rows { 0 } else { st.sel.saturating_sub(rows / 2).min(st.lines.len() - rows) };
        let ph = lh * (st.lines.len().min(rows) as f32 + 3.0);
        out.push(sr_ui::UiQuad::solid(x, y, pw, ph, [0.02, 0.02, 0.03, 0.82]));
        out.push(sr_ui::UiQuad::solid(x, y, pw, lh * 1.4, [0.42, 0.12, 0.55, 0.95]));
        sr_ui::text(out, font, &st.title, x + px * 0.6, y + lh * 0.2, px, white, sr_ui::Align::Left);
        if crate::sr2_shop87::on() { sr_ui::text(out, font, &format!("${}", crate::sr2_shop87::cash87()), x + pw - px * 0.6, y + lh * 0.2, px, [0.55, 0.95, 0.45, 1.0], sr_ui::Align::Right); } // shop87: wallet
        for (i, l) in st.lines.iter().enumerate().skip(first).take(rows) {
            let ly = y + lh * ((i - first) as f32 + 1.8);
            if i == st.sel { out.push(sr_ui::UiQuad::solid(x + 4.0, ly - lh * 0.1, pw - 8.0, lh, [0.95, 0.75, 0.1, 0.85])); }
            let c = if i == st.sel { [0.0, 0.0, 0.0, 1.0] } else if st.bought.contains(&l.item) { [0.6, 0.9, 0.6, 0.95] } else { white };
            sr_ui::text(out, font, &l.label, x + px * 0.6, ly, px * 0.8, c, sr_ui::Align::Left);
            sr_ui::text(out, font, &format!("${}", l.price), x + pw - px * 0.6, ly, px * 0.8, c, sr_ui::Align::Right);
        }
        sr_ui::text(out, font, "Up/Down select   Enter buy   Esc exit", x + px * 0.6, y + ph - lh * 1.0, px * 0.65, [0.8, 0.8, 0.8, 0.9], sr_ui::Align::Left);
    });
}

/// save89 QA only: engine feet of the first next67 cashier whose name contains `sub` (after the cashier list loaded). // save89
pub(crate) fn cashier89(sub: &str) -> Option<Vec3> {
    let sub = sub.to_ascii_lowercase();
    ST.with(|s| s.borrow().cashiers.iter().find(|c| c.0.contains(&sub)).map(|c| Vec3::new(-c.1.x, c.1.y, c.1.z))).or_else(|| crate::sr2_shop87::counter90(&sub)) // store90 QA: + shop87 counters (gun / liq / freckle)
}

/// prompt94 (user s94): 'Press E to shop' goes to the retail HUD help region (hud_msg, like door65) instead of the
/// white debug font mid-screen. STILWATER_PROMPT94=0 = old debug text.
pub(crate) fn prompt94_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PROMPT94").as_deref() != Ok("0"))
}

/// prompt94: retail-style store prompt text for the HUD help region while the player stands at a store counter
/// (next67 cashiers or shop87 counters) and no store screen is open. Retail string id for the store prompt NOT found
/// yet: text GUESSED in the retail 'Press %ls to ...' form (HUD_OPEN_DOOR_MESSAGE pattern), {ACTION_IMG} -> key.
pub(crate) fn prompt94() -> Option<String> {
    if !prompt94_on() || crate::sr2_store89::open89() { return None; }
    let near67 = on() && ST.with(|s| { let st = s.borrow(); st.near.is_some() && st.open.is_none() });
    if near67 || crate::sr2_shop87::near94() { Some("Press {ACTION_IMG} to shop".to_string()) } else { None }
}
