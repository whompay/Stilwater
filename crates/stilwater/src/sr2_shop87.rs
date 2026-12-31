// SPDX-License-Identifier: Apache-2.0
//! shop87 (session 87): retail SR2 free-roam shops once inside - store counters, store menus, prices, cash, exit.
//! New file, owner shop87. STILWATER_SHOP87=0 = old behaviour (only next67 clothing/jewelry lists, free).
//!
//! RETAIL (VERIFIED on the s87 dump _engine_scratch/s87/shop87, job 11170):
//! - shops_sr2_city.cts `$Trigger "shops_sr2_city_$<DIST>_<key>_store"`, `$Trigger action` = store kind ("weapon store" x5,
//!   "melee weapon store" x4, "liquor store" x12, "freckle bitches" x5, "charred hard burgers" x4, "company of gyros" x2,
//!   "hot coffee" x4, "phuc mi phuc yue" x3, "night club" x5, "music store" x5, "plastic surgeon" x4, "car dealership" x9,
//!   "tattoo parlor" x4, clothing/jewelry = next67), `$Start nav` = counter navpoint, bounding box ~1.5 x 2 x 1.4 m.
//! - store_weapons.xtbl Weapons_List (Weapon, Unlocked); items_inventory.xtbl <Cost> per weapon (+ _Editor Category
//!   Melee / Ranged / Other); ammo.xtbl <store><cost>/<clip_size>/<display_name> per ammo type.
//! - drugs.xtbl food / drinks: <Cost>, <Store> (charred hard burgers, freckle bitch's, company of gyros, hot coffee,
//!   phuc mi phuc yue, liquor, night club), Drug_Type/Food/Health_Restore.
//! - shop_names.xtbl Localized_Name (store titles), sr2_city_missions.xtbl tss01 CashReward 2000.
//! GUESSED: E at the counter opens a list menu (not the retail vint store screens / store cameras); one ammo purchase =
//! ammo.xtbl store clip_size rounds for store cost; melee / thrown weapons listed but not sold (gun75 inventory has
//! firearms only); food heals Health_Restore hp at once (retail heals over Duration); liquor / club drinks have no
//! effect; wallet starts at $2000 (tss01 CashReward - our engine pays no mission rewards) and is saved in
//! saves/sr2_cash87.txt; music / car dealers show 'not available yet'; plastic surgeon opens the SR2 creator (free);
//! no clerk NPC yet; store kind -> shop_names title by key (gun -> Friendly_Fire, liq -> Brown_Baggers, gas -> Gas_Station).

use glam::Vec3;
use sr_formats::sr2_tables::Sr2Install;
use std::cell::RefCell;
use std::collections::HashMap;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SHOP87").map_or(true, |v| v.trim() != "0"))
}

#[derive(Clone, Debug)]
enum Act { Gun(String), Ammo(String, u32), Food(f32), Drink, Na(String) }

#[derive(Clone, Debug)]
struct Line { label: String, price: i64, act: Act }

#[derive(Clone, Debug)]
struct Counter { name: String, pos: Vec3, action: String }

#[derive(Default)]
struct St {
    tried: bool,
    counters: Vec<Counter>,
    near: Option<usize>,
    open: Option<usize>,
    title: String,
    lines: Vec<Line>,
    sel: usize,
    msg: Option<(String, f32)>,
    creator: bool,
    log_t: f32,
    qa_done: Vec<usize>,
    qa_t: f32,
}

thread_local! { static ST: RefCell<St> = RefCell::new(St::default()); }

// ---------------- cash ----------------
static CASH: std::sync::Mutex<Option<i64>> = std::sync::Mutex::new(None);
fn cash_path() -> Option<std::path::PathBuf> { crate::sr2_player::look_path().and_then(|p| p.parent().map(|d| d.join("sr2_cash87.txt"))) }
/// shop87: player cash (HUD). 0 when off (old HUD).
pub(crate) fn cash87() -> i64 {
    if !on() { return 0; }
    let mut g = CASH.lock().unwrap_or_else(|e| e.into_inner());
    *g.get_or_insert_with(|| {
        let start = std::env::var("STILWATER_SHOP87_CASH").ok().and_then(|v| v.trim().parse().ok());
        let saved = cash_path().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| t.trim().parse::<i64>().ok());
        let c = start.or(saved).unwrap_or(2000);
        log::info!("shop87: cash ${c} (env {start:?}, saved {saved:?}, default 2000 = retail tss01 CashReward)");
        c
    })
}
pub(crate) fn set_cash(c: i64) { // trainer184: pub(crate)
    *CASH.lock().unwrap_or_else(|e| e.into_inner()) = Some(c);
    if crate::sr2_player::save89_on() { return; } // save89: cash lives in the SR2 save, not the global sr2_cash87.txt
    if let Some(p) = cash_path() { if let Some(d) = p.parent() { let _ = std::fs::create_dir_all(d); } let _ = std::fs::write(p, c.to_string()); }
}
/// save89: SR2 save loaded: Some(cash) from the save, None = old save without cash -> next cash87() reads the legacy
/// global sr2_cash87.txt once (migration, GUESSED).
pub(crate) fn restore_cash89(c: Option<i64>) { *CASH.lock().unwrap_or_else(|e| e.into_inner()) = c; log::info!("save89: cash restored {c:?} (None = legacy sr2_cash87.txt / default)"); }
/// save89: NEW GAME: start cash (STILWATER_SHOP87_CASH or the default 2000), the global file is not read.
pub(crate) fn new_game_cash89() {
    let c = std::env::var("STILWATER_SHOP87_CASH").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(2000);
    *CASH.lock().unwrap_or_else(|e| e.into_inner()) = Some(c);
    log::info!("save89: new game cash ${c}");
}
/// shop87: pay `price` -> true when the player had the cash (deducted + saved). Always true when off.
pub(crate) fn spend87(price: i64) -> bool {
    if !on() { return true; }
    let c = cash87();
    if c < price { log::info!("shop87: cannot pay ${price} (cash ${c})"); return false; }
    set_cash(c - price);
    log::info!("shop87: paid ${price} -> cash ${}", c - price);
    true
}

/// shop87: store menu open (movement keys belong to the menu). Also covers the next67 clothing list.
pub(crate) fn modal87() -> bool { on() && (ST.with(|s| s.borrow().open.is_some()) || crate::sr2_store67::open67()) }
/// shop87: plastic surgeon used -> sr2_map opens the SR2 creator (once).
pub(crate) fn take_creator87() -> bool { on() && ST.with(|s| std::mem::take(&mut s.borrow_mut().creator)) }

fn tag<'a>(s: &'a str, t: &str) -> Option<&'a str> { s.split(&format!("<{t}>")).nth(1).and_then(|r| r.split(&format!("</{t}>")).next()).map(str::trim) }
fn blocks<'a>(s: &'a str, t: &str) -> Vec<&'a str> { s.split(&format!("<{t}>")).skip(1).filter_map(|r| r.split(&format!("</{t}>")).next()).collect() }
fn read(inst: &Sr2Install, f: &str) -> String { inst.read(f).map(|d| String::from_utf8_lossy(&d).to_string()).unwrap_or_default() }
fn pretty(n: &str) -> String {
    n.replace('_', " ").split_whitespace().map(|w| { let mut c = w.chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default() }).collect::<Vec<_>>().join(" ")
}

fn load_counters(st: &mut St) {
    st.tried = true;
    let Some(inst) = Sr2Install::find_default() else { return };
    let Some(d) = inst.read("shops_sr2_city.cts") else { log::warn!("shop87: shops_sr2_city.cts missing"); return };
    let Ok(c) = sr_cutscene::parse(&d) else { log::warn!("shop87: shops_sr2_city.cts parse failed"); return };
    let navs: HashMap<String, Vec3> = c.scene().navpoints.into_iter().filter_map(|p| Some((p.name.to_ascii_lowercase(), p.position?))).collect();
    let skip = ["clothing store", "jewelry store", "tattoo parlor", "double callback", "store ownership"]; // next67 (+ tattoo via next67 when shop87 on)
    for t in c.objects_named("Trigger") {
        let Some(name) = t.name.clone() else { continue };
        let act = t.field("Trigger action").and_then(|d| d.value.as_text()).unwrap_or("").to_ascii_lowercase();
        if act.is_empty() || skip.contains(&act.as_str()) { continue; }
        let k = name.to_ascii_lowercase();
        let nav = t.field("Start nav").and_then(|d| d.value.as_text()).map(|n| n.to_ascii_lowercase()).unwrap_or_else(|| k.clone());
        let Some(&pos) = navs.get(&nav) else { continue };
        st.counters.push(Counter { name: k, pos, action: act });
    }
    let mut kinds: HashMap<&str, usize> = HashMap::new();
    for c in &st.counters { *kinds.entry(c.action.as_str()).or_default() += 1; }
    log::info!("shop87: {} store counters from shops_sr2_city.cts {kinds:?}", st.counters.len());
}

fn shop_name(c: &Counter) -> &'static str {
    let key = c.name.rsplit('$').next().unwrap_or("");
    match c.action.as_str() {
        "weapon store" => "Friendly_Fire",
        "melee weapon store" => "Brass_Knuckles",
        "freckle bitches" => "Freckle_Bitch's",
        "charred hard burgers" => "Charred_Hard_Burgers",
        "company of gyros" => "Company_Gyros",
        "hot coffee" => "Hot_Coffee",
        "phuc mi phuc yue" => "Phuc_Mi_Phuc_Yu",
        "night club" => "Night_Club",
        "music store" => "Scratch_That",
        "plastic surgeon" => "Image_as_Designed",
        "liquor store" => if key.contains("gas") { "Gas_Station" } else { "Brown_Baggers" },
        "car dealership" => if key.contains("bike") { "Bike_Dealer" } else if key.contains("boat") { "Boat_Dealer" } else { "Rim_Jobs" },
        _ => "",
    }
}

fn load_lines(st: &mut St, ci: usize) {
    st.lines.clear();
    st.sel = 0;
    let c = st.counters[ci].clone();
    let Some(inst) = Sr2Install::find_default() else { return };
    let strings = crate::sr2_wear::load_strings(&inst);
    let txt = |k: &str| crate::sr2_wear::display_text(&strings, k);
    let sn = shop_name(&c);
    let names = read(&inst, "shop_names.xtbl");
    st.title = blocks(&names, "Shop_Names").into_iter().find(|b| tag(b, "Name").is_some_and(|n| n.eq_ignore_ascii_case(sn)))
        .and_then(|b| tag(b, "Localized_Name")).and_then(|k| txt(k)).unwrap_or_else(|| pretty(if sn.is_empty() { &c.action } else { sn }));
    match c.action.as_str() {
        "weapon store" | "melee weapon store" => {
            let melee = c.action.starts_with("melee");
            let inv = read(&inst, "items_inventory.xtbl");
            let items: Vec<&str> = blocks(&inv, "Inventory_Item");
            let ammo = read(&inst, "ammo.xtbl");
            let ammos: Vec<&str> = blocks(&ammo, "Ammo");
            let sw = read(&inst, "store_weapons.xtbl");
            for e in blocks(&sw, "Entry") {
                let (Some(w), Some(u)) = (tag(e, "Weapon"), tag(e, "Unlocked")) else { continue };
                if u != "true" { continue; }
                let it = items.iter().find(|b| tag(b, "Name").is_some_and(|n| n.eq_ignore_ascii_case(w)));
                let cat = it.and_then(|b| tag(b, "Category")).unwrap_or("");
                if melee != cat.eq_ignore_ascii_case("Melee") { continue; } // GUESSED: Brass Knuckles = the Melee rows, Friendly Fire = the rest
                let cost: i64 = it.and_then(|b| tag(b, "Cost")).and_then(|v| v.parse().ok()).unwrap_or(0);
                let label = it.and_then(|b| tag(b, "DisplayName")).and_then(|k| txt(k)).unwrap_or_else(|| pretty(w));
                match crate::sr2_weap75::firearm87(w) {
                    Some((at, _max, _slot)) => {
                        if crate::sr2_weap75::owned87(w).is_some() {
                            let a = ammos.iter().find(|b| tag(b, "Name").is_some_and(|n| n.eq_ignore_ascii_case(&at)));
                            let store = a.and_then(|b| tag(b, "store"));
                            let acost: i64 = store.and_then(|s| tag(s, "cost")).and_then(|v| v.parse().ok()).unwrap_or(100);
                            let clip: u32 = store.and_then(|s| tag(s, "clip_size")).and_then(|v| v.parse().ok()).unwrap_or(12);
                            let an = store.and_then(|s| tag(s, "display_name")).and_then(|k| txt(k)).unwrap_or_else(|| at.clone());
                            st.lines.push(Line { label: format!("{label} - {an} x{clip}"), price: acost, act: Act::Ammo(w.to_string(), clip) });
                        } else {
                            st.lines.push(Line { label, price: cost, act: Act::Gun(w.to_string()) });
                        }
                    }
                    None => st.lines.push(Line { label: format!("{label} (n/a)"), price: cost, act: Act::Na(format!("{label}: not available yet")) }),
                }
            }
        }
        "plastic surgeon" => st.lines.push(Line { label: "Change your look".into(), price: 0, act: Act::Na("creator".into()) }),
        "music store" | "car dealership" => st.lines.push(Line { label: "Closed (not available yet)".into(), price: 0, act: Act::Na("This store is not available yet".into()) }),
        a => {
            let key = match a { "freckle bitches" => "freckle bitch's", "liquor store" => "liquor", x => x };
            let dr = read(&inst, "drugs.xtbl");
            for b in blocks(&dr, "Drug") {
                if !tag(b, "Store").is_some_and(|s| s.eq_ignore_ascii_case(key)) { continue; }
                let n = tag(b, "Name").unwrap_or("");
                let label = tag(b, "DisplayName").and_then(|k| txt(k)).unwrap_or_else(|| pretty(n));
                let cost: i64 = tag(b, "Cost").and_then(|v| v.parse().ok()).unwrap_or(0);
                let act = match tag(b, "Health_Restore").and_then(|v| v.parse::<f32>().ok()) { Some(h) => Act::Food(h), None => Act::Drink };
                st.lines.push(Line { label, price: cost, act });
            }
        }
    }
    log::info!("shop87: store {} ({}) '{}' {} lines {:?}", c.name, c.action, st.title, st.lines.len(), st.lines.iter().map(|l| (&l.label, l.price)).collect::<Vec<_>>());
}

fn buy(st: &mut St) {
    let Some(l) = st.lines.get(st.sel).cloned() else { return };
    if let Act::Na(m) = &l.act {
        if m == "creator" { log::info!("shop87: plastic surgeon -> SR2 creator"); st.creator = true; st.open = None; return; }
        st.msg = Some((m.clone(), 2.5));
        return;
    }
    if cash87() < l.price { st.msg = Some(("You don't have enough cash".into(), 2.5)); log::info!("shop87: '{}' ${} refused (cash ${})", l.label, l.price, cash87()); return; }
    let ok = match &l.act {
        Act::Gun(w) => crate::sr2_weap75::give87(w),
        Act::Ammo(w, n) => crate::sr2_weap75::owned87(w).is_some_and(|(r, max, _)| r < max) && crate::sr2_weap75::ammo87(w, *n),
        Act::Food(h) => {
            let p = crate::sr2_combat::PLAYER;
            if let (Some(hp), Some(m)) = (crate::sr2_combat::health(p), crate::sr2_combat::max_health(p)) { crate::sr2_combat::set_health(p, (hp + h).min(m)); log::info!("shop87: food +{h} hp {hp} -> {}", (hp + h).min(m)); }
            true
        }
        Act::Drink => true,
        Act::Na(_) => false,
    };
    if !ok { st.msg = Some(("You can't carry any more".into(), 2.5)); log::info!("shop87: '{}' not given", l.label); return; }
    spend87(l.price);
    log::info!("shop87: BOUGHT '{}' ${} ({:?}) cash now ${}", l.label, l.price, l.act, cash87());
    st.msg = Some((format!("Purchased: {}  -${}", l.label, l.price), 3.0));
    if matches!(l.act, Act::Gun(_)) { if let Some(ci) = st.open { let sel = st.sel; load_lines(st, ci); st.sel = sel.min(st.lines.len().saturating_sub(1)); } } // the gun row becomes its ammo row
}

/// shop87 frame (sr2_map update, after next67). `feet` = walker feet (engine coords). Returns a QA teleport (engine feet).
pub(crate) fn frame87(feet: Vec3, dt: f32) -> Option<Vec3> {
    if !on() { return None; }
    let rp = Vec3::new(-feet.x, feet.y, feet.z); // engine -> retail
    let mut tp = None;
    let mut keys = Vec::new();
    ST.with(|s| {
        let mut st = s.borrow_mut();
        if !st.tried { load_counters(&mut st); }
        // QA: STILWATER_SHOP87_QA="t:goto=<counter key>;t:key=E;..." (goto = stand at that counter)
        st.qa_t += dt;
        if let Ok(spec) = std::env::var("STILWATER_SHOP87_QA") {
            for (i, it) in spec.split(';').enumerate() {
                let Some((t, cmd)) = it.split_once(':') else { continue };
                let Ok(t) = t.trim().parse::<f32>() else { continue };
                if st.qa_t < t || st.qa_done.contains(&i) { continue; }
                st.qa_done.push(i);
                if let Some(k) = cmd.strip_prefix("goto=") {
                    let k = k.trim().to_ascii_lowercase();
                    match st.counters.iter().find(|c| c.name.ends_with(&k)) { Some(c) => { log::info!("shop87 QA: goto {} {:?}", c.name, c.pos); tp = Some(Vec3::new(-c.pos.x, c.pos.y + 0.1, c.pos.z)); } None => log::info!("shop87 QA: counter {k} not found") }
                } else if let Some(k) = cmd.strip_prefix("key=") { keys.push(k.trim().to_string()); }
                else if let Some(v) = cmd.strip_prefix("hurt=") { if let Ok(h) = v.trim().parse::<f32>() { crate::sr2_combat::set_health(crate::sr2_combat::PLAYER, h); log::info!("shop87 QA: player hp -> {h}"); } }
            }
        }
        if let Some((_, t)) = st.msg.as_mut() { *t -= dt; }
        if st.msg.as_ref().is_some_and(|m| m.1 <= 0.0) { st.msg = None; }
        let near = st.counters.iter().enumerate().map(|(i, c)| (i, (c.pos - rp).length())).filter(|c| c.1 < 1.6).min_by(|a, b| a.1.total_cmp(&b.1)).map(|c| c.0);
        if near.is_some() && near != st.near { log::info!("shop87: at counter {:?} -> 'Press E to shop'", near.map(|i| (&st.counters[i].name, &st.counters[i].action))); }
        st.near = near;
        if let Some(o) = st.open && (st.counters[o].pos - rp).length() > 3.0 { log::info!("shop87: walked away -> store closed"); st.open = None; }
        st.log_t -= dt;
        if st.log_t <= 0.0 && !st.counters.is_empty() {
            st.log_t = 5.0;
            let (d, n) = st.counters.iter().map(|c| ((c.pos - rp).length(), &c.name)).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
            log::info!("shop87: nearest counter {n} {d:.1} m, open {:?}, cash ${}", st.open.map(|o| &st.counters[o].name), cash87());
        }
    });
    for k in keys {
        let code = match k.as_str() { "E" => winit::keyboard::KeyCode::KeyE, "Up" => winit::keyboard::KeyCode::ArrowUp, "Down" => winit::keyboard::KeyCode::ArrowDown, "Enter" => winit::keyboard::KeyCode::Enter, "Esc" => winit::keyboard::KeyCode::Escape, _ => continue };
        let used = key87(code);
        log::info!("shop87 QA: key {k} used {used}");
    }
    tp
}

/// shop87: key in SR2 walk mode. E at a counter opens the store; Up/Down pick, Enter/Space buy, Esc/E/Backspace leave.
pub(crate) fn key87(code: winit::keyboard::KeyCode) -> bool {
    use winit::keyboard::KeyCode as K;
    if !on() { return false; }
    let mut want90: Option<(String, String, Option<String>)> = None; // store90
    let used = ST.with(|s| {
        let mut st = s.borrow_mut();
        let st = &mut *st;
        if st.open.is_none() {
            if code == K::KeyE && let Some(ci) = st.near {
                if store90_on() && crate::sr2_store89::on() && kind90(&st.counters[ci].action).is_some() { let (t, k) = title90(&st.counters[ci]); want90 = Some((st.counters[ci].action.clone(), t, k)); return true; } // store90: retail vint store
                load_lines(st, ci);
                st.open = Some(ci);
                log::info!("shop87: store {} OPEN ({} lines, cash ${})", st.counters[ci].name, st.lines.len(), cash87());
                return true;
            }
            return false;
        }
        let n = st.lines.len();
        match code {
            K::ArrowUp | K::KeyW => { st.sel = st.sel.checked_sub(1).unwrap_or(n.saturating_sub(1)); }
            K::ArrowDown | K::KeyS => { st.sel = if n == 0 { 0 } else { (st.sel + 1) % n }; }
            K::Escape | K::KeyE | K::Backspace => { log::info!("shop87: store closed"); st.open = None; }
            K::Enter | K::Space => buy(st),
            _ => return false,
        }
        true
    });
    // store90: open the retail weapon_store / liquor_store screen (outside the ST borrow); failure -> old list
    if let Some((a, t, k)) = want90 {
        if crate::sr2_store89::start90(&a, &t, k.as_deref()) { log::info!("store90: E at a '{a}' counter -> retail store screen '{t}'"); return true; }
        ST.with(|s| { let mut st = s.borrow_mut(); let st = &mut *st; if let Some(ci) = st.near { load_lines(st, ci); st.open = Some(ci); } });
    }
    used
}

/// shop87: prompt, store menu and cash line (GUESSED layout, same look as next67).
pub(crate) fn draw87(out: &mut Vec<sr_ui::UiQuad>, font: &sr_ui::FontAtlas, w: f32, h: f32) {
    if !on() { return; }
    ST.with(|s| {
        let st = s.borrow();
        let px = (crate::sr2_vint::ui_h88(w, h) * 0.03).max(14.0); // hud88: 16:9 frame height (was h)
        let white = [1.0, 1.0, 1.0, 0.95];
        if let Some((m, _)) = &st.msg { sr_ui::text(out, font, m, w * 0.5, h * 0.80, px * 0.8, white, sr_ui::Align::Center); }
        let Some(o) = st.open else {
            if let Some(n) = st.near && !crate::sr2_store67::prompt94_on() { sr_ui::text(out, font, &format!("Press E to shop ({})", pretty(shop_name(&st.counters[n]))), w * 0.5, h * 0.72, px * 0.8, white, sr_ui::Align::Center); }
            return;
        };
        let _ = o;
        let (fx88, fw88) = crate::sr2_vint::ui_x88(w, h); // hud88: panel in the 16:9 frame (was raw w: 1024 px wide on 21:9)
        let (x, y, pw) = (fx88 + fw88 * 0.06, h * 0.18, fw88 * 0.40);
        let lh = px * 1.25;
        let rows = ((h * if store90_on() { 0.44 } else { 0.70 } - lh * 4.0) / lh).floor().max(4.0) as usize; // store90: panel ends above the minimap (was 0.70 = over it)
        let first = if st.lines.len() <= rows { 0 } else { st.sel.saturating_sub(rows / 2).min(st.lines.len() - rows) };
        let ph = lh * (st.lines.len().min(rows) as f32 + 4.0);
        out.push(sr_ui::UiQuad::solid(x, y, pw, ph, [0.02, 0.02, 0.03, 0.82]));
        out.push(sr_ui::UiQuad::solid(x, y, pw, lh * 1.4, [0.42, 0.12, 0.55, 0.95]));
        sr_ui::text(out, font, &st.title, x + px * 0.6, y + lh * 0.2, px, white, sr_ui::Align::Left);
        let cash = cash87();
        sr_ui::text(out, font, &format!("${cash}"), x + pw - px * 0.6, y + lh * 0.2, px, [0.55, 0.95, 0.45, 1.0], sr_ui::Align::Right);
        for (i, l) in st.lines.iter().enumerate().skip(first).take(rows) {
            let ly = y + lh * ((i - first) as f32 + 1.8);
            if i == st.sel { out.push(sr_ui::UiQuad::solid(x + 4.0, ly - lh * 0.1, pw - 8.0, lh, [0.95, 0.75, 0.1, 0.85])); }
            let grey = matches!(l.act, Act::Na(_)) || l.price > cash;
            let c = if i == st.sel { [0.0, 0.0, 0.0, 1.0] } else if grey { [0.6, 0.6, 0.6, 0.9] } else { white };
            sr_ui::text(out, font, &l.label, x + px * 0.6, ly, px * 0.8, c, sr_ui::Align::Left);
            if l.price > 0 { sr_ui::text(out, font, &format!("${}", l.price), x + pw - px * 0.6, ly, px * 0.8, c, sr_ui::Align::Right); }
        }
        sr_ui::text(out, font, "Up/Down select   Enter buy   Esc exit", x + px * 0.6, y + ph - lh * 1.2, px * 0.65, [0.8, 0.8, 0.8, 0.9], sr_ui::Align::Left);
    });
}

// ---------------- store90 (session 90): data side of the retail weapon_store / liquor_store vint screens (sr2_store89.rs) ----------------
// RETAIL (VERIFIED, weapon_store.lua / liquor_store.lua in patch.vpp_pc, dump _engine_scratch/s89/store89/x):
// - weapon_store.lua tabs = Weapon_store_horz_menu ammo / pistol / smg / shotgun / rifle / special / thrown (melee only in the melee store,
//   weapon_store_is_melee_store); rows from data responder weapon_store_populate_weapons(category) / weapon_store_populate_ammo.
// - weapons.xtbl <Category>WPNCAT_PISTOL / SUB_MACHINE_GUN / SHOTGUN / RIFLE / SPECIAL / THROWN / MELEE = the tab; items_inventory.xtbl <Bitmap>
//   = icon, <Cost> = price; ammo.xtbl <store> cost / clip_size / ammo_icon / display_name.
// - liquor_store.lua = 'the store for all food/drug/liquor': liquor_store_get_menu_data(title_crc, type 0 food / 1 drug) +
//   liquor_store_add_items(display_name, crc, bitmap, price, benefit); drugs.xtbl <Store> / <Bitmap> / <Cost> / Health_Restore.
// GUESSED: only weapons our gun75 inventory can hold are listed (firearms; melee / thrown rows hidden -> the retail
//   'no weapons available' text); food heals Health_Restore hp at once (retail: food inventory slots, hud_inventory_food);
//   benefit shown = Health_Restore; store type drug = no Health_Restore on any row; ammo rows = one per owned firearm.

/// store90: STILWATER_STORE90 (default ON, =0 = old shop87 list menus for weapon / food / liquor counters).
pub(crate) fn store90_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_STORE90").map_or(true, |v| v.trim() != "0"))
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Ware90 {
    pub name: String,
    pub label: String,
    pub label_key: String,
    pub icon: String,
    pub price: i64,
    /// weapon tab (pistol / smg / ...), "" for food
    pub cat: String,
    pub heal: Option<f32>,
    pub ammo_label: String,
    pub ammo_icon: String,
    pub ammo_price: i64,
    pub clip: u32,
}

/// store90: counter kinds that use a retail vint store (weapon_store / liquor_store).
pub(crate) fn kind90(action: &str) -> Option<&'static str> {
    match action {
        "weapon store" | "melee weapon store" => Some("weapon_store"),
        "plastic surgeon" | "music store" | "car dealership" | "" => None,
        _ => Some("liquor_store"),
    }
}

/// store90: shop_names title (text, string key) of a counter.
fn title90(c: &Counter) -> (String, Option<String>) {
    let Some(inst) = Sr2Install::find_default() else { return (pretty(&c.action), None) };
    let strings = crate::sr2_wear::load_strings(&inst);
    let sn = shop_name(c);
    let names = read(&inst, "shop_names.xtbl");
    let key = blocks(&names, "Shop_Names").into_iter().find(|b| tag(b, "Name").is_some_and(|n| n.eq_ignore_ascii_case(sn))).and_then(|b| tag(b, "Localized_Name")).map(str::to_string);
    let t = key.as_deref().and_then(|k| crate::sr2_wear::display_text(&strings, k)).unwrap_or_else(|| pretty(if sn.is_empty() { &c.action } else { sn }));
    (t, key)
}

/// store90: the rows of a weapon / food / liquor store (retail tables, see above).
pub(crate) fn wares90(action: &str) -> Vec<Ware90> {
    let Some(inst) = Sr2Install::find_default() else { return Vec::new() };
    let strings = crate::sr2_wear::load_strings(&inst);
    let txt = |k: &str| crate::sr2_wear::display_text(&strings, k);
    let mut out = Vec::new();
    if kind90(action) == Some("weapon_store") {
        let melee = action.starts_with("melee");
        // gun75 loads its weapons table on a thread: wait for it (<= 2 s, normally loaded long before a store opens)
        for _ in 0..40 { if !crate::sr2_weap75::on() || crate::sr2_weap75::firearm87("glock").is_some() { break; } std::thread::sleep(std::time::Duration::from_millis(50)); }
        let inv = read(&inst, "items_inventory.xtbl");
        let items: Vec<&str> = blocks(&inv, "Inventory_Item");
        let ammo = read(&inst, "ammo.xtbl");
        let ammos: Vec<&str> = blocks(&ammo, "Ammo");
        let wx = read(&inst, "weapons.xtbl");
        let sw = read(&inst, "store_weapons.xtbl");
        for e in blocks(&sw, "Entry") {
            let (Some(w), Some(u)) = (tag(e, "Weapon"), tag(e, "Unlocked")) else { continue };
            if u != "true" { continue; }
            let rec = wx.find(&format!("<Name>{w}</Name>")).map(|a| { let r = &wx[a..]; &r[..r.find("</Weapon>").unwrap_or(r.len())] }).unwrap_or("");
            let wc = blocks(rec, "Category").into_iter().map(str::trim).find(|c| c.starts_with("WPNCAT_")).unwrap_or("");
            let cat = match wc { "WPNCAT_PISTOL" => "pistol", "WPNCAT_SUB_MACHINE_GUN" => "smg", "WPNCAT_SHOTGUN" => "shotgun", "WPNCAT_RIFLE" => "rifle", "WPNCAT_SPECIAL" => "special", "WPNCAT_THROWN" => "thrown", "WPNCAT_MELEE" => "melee", _ => "" };
            if melee != (cat == "melee") { continue; }
            let Some((at, _max, _slot)) = crate::sr2_weap75::firearm87(w) else { log::info!("store90: {w} ({cat}) hidden: not a gun75 inventory weapon"); continue };
            let it = items.iter().find(|b| tag(b, "Name").is_some_and(|n| n.eq_ignore_ascii_case(w)));
            let key = it.and_then(|b| tag(b, "DisplayName")).unwrap_or(w).to_string();
            let label = txt(&key).or_else(|| txt(&format!("WPN_{}", w.to_ascii_uppercase()))).unwrap_or_else(|| pretty(w));
            let a = ammos.iter().find(|b| tag(b, "Name").is_some_and(|n| n.eq_ignore_ascii_case(&at)));
            let store = a.and_then(|b| tag(b, "store"));
            out.push(Ware90 {
                name: w.to_string(), label, label_key: key,
                icon: it.and_then(|b| tag(b, "Bitmap")).unwrap_or("").to_string(),
                price: it.and_then(|b| tag(b, "Cost")).and_then(|v| v.parse().ok()).unwrap_or(0),
                cat: cat.to_string(), heal: None,
                ammo_label: store.and_then(|s| tag(s, "display_name")).and_then(|k| txt(k)).unwrap_or_else(|| at.clone()),
                ammo_icon: store.and_then(|s| tag(s, "ammo_icon")).unwrap_or("").to_string(),
                ammo_price: store.and_then(|s| tag(s, "cost")).and_then(|v| v.parse().ok()).unwrap_or(100),
                clip: store.and_then(|s| tag(s, "clip_size")).and_then(|v| v.parse().ok()).unwrap_or(12),
            });
        }
    } else {
        let key = match action { "freckle bitches" => "freckle bitch's", "liquor store" => "liquor", x => x };
        let dr = read(&inst, "drugs.xtbl");
        for b in blocks(&dr, "Drug") {
            if !tag(b, "Store").is_some_and(|s| s.eq_ignore_ascii_case(key)) { continue; }
            let n = tag(b, "Name").unwrap_or("");
            let k = tag(b, "DisplayName").unwrap_or(n).to_string();
            out.push(Ware90 {
                name: n.to_string(), label: txt(&k).unwrap_or_else(|| pretty(n)), label_key: k,
                icon: tag(b, "Bitmap").unwrap_or("").to_string(),
                price: tag(b, "Cost").and_then(|v| v.parse().ok()).unwrap_or(0),
                heal: tag(b, "Health_Restore").and_then(|v| v.parse::<f32>().ok()),
                ..Default::default()
            });
        }
    }
    log::info!("store90: {action}: {} rows {:?}", out.len(), out.iter().map(|w| (&w.label, w.price, &w.cat)).collect::<Vec<_>>());
    out
}

/// store90: buy a weapon row (cash checked first, charged only when the inventory took it).
pub(crate) fn buy_weapon90(w: &Ware90) -> bool {
    if cash87() < w.price { log::info!("store90: {} ${} refused (cash ${})", w.name, w.price, cash87()); return false; }
    if crate::sr2_weap75::owned87(&w.name).is_some() { return buy_ammo90(w); } // retail thrown rows: buying again = more ammo
    if !crate::sr2_weap75::give87(&w.name) { log::info!("store90: {} not given by the inventory", w.name); return false; }
    spend87(w.price);
    log::info!("store90: BOUGHT weapon '{}' ${} cash now ${}", w.label, w.price, cash87());
    true
}
/// store90: buy one store clip of a weapon's ammo.
pub(crate) fn buy_ammo90(w: &Ware90) -> bool {
    if cash87() < w.ammo_price { return false; }
    if !crate::sr2_weap75::owned87(&w.name).is_some_and(|(r, max, _)| r < max) || !crate::sr2_weap75::ammo87(&w.name, w.clip) { log::info!("store90: ammo for {} not added (full / not owned)", w.name); return false; }
    spend87(w.ammo_price);
    log::info!("store90: BOUGHT ammo '{}' x{} ${} cash now ${}", w.ammo_label, w.clip, w.ammo_price, cash87());
    true
}
/// store90: buy food / a drink (food heals at once, GUESSED).
pub(crate) fn buy_food90(w: &Ware90) -> bool {
    if !spend87(w.price) { return false; }
    if let Some(h) = w.heal {
        let p = crate::sr2_combat::PLAYER;
        if let (Some(hp), Some(m)) = (crate::sr2_combat::health(p), crate::sr2_combat::max_health(p)) { crate::sr2_combat::set_health(p, (hp + h).min(m)); log::info!("store90: food +{h} hp {hp} -> {}", (hp + h).min(m)); }
    }
    log::info!("store90: BOUGHT '{}' ${} cash now ${}", w.label, w.price, cash87());
    true
}

/// store90 QA only: engine feet of the first shop87 counter whose name contains `sub` (e.g. su_gun, ma_freckle, rl_liq).
pub(crate) fn counter90(sub: &str) -> Option<Vec3> {
    let sub = sub.to_ascii_lowercase();
    ST.with(|s| s.borrow().counters.iter().find(|c| c.name.contains(&sub)).map(|c| Vec3::new(-c.pos.x, c.pos.y + 0.1, c.pos.z)))
}

/// prompt94: at a shop87 counter with no store list open (prompt drawn by the retail HUD help region).
/// prompt95: retail '$Trigger action' (store kind) of the counter the player stands at.
pub(crate) fn near_action95() -> Option<String> { if !on() { return None; } ST.with(|s| { let st = s.borrow(); st.near.and_then(|i| st.counters.get(i).map(|c| c.action.clone())) }) }
pub(crate) fn near94() -> bool { on() && ST.with(|s| { let st = s.borrow(); st.near.is_some() && st.open.is_none() }) }
