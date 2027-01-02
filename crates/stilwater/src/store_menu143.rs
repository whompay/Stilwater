// SPDX-License-Identifier: Apache-2.0
//! app143: the store menu of clothing stores, jewelry stores, tattoo parlors, hair salons and the crib wardrobe
//! (child module of shops.rs). Data model: store_app143.rs. Try-on = the body is rebuilt for the highlighted line.
//!
//! Tabs = customization_icons.xtbl (HEAD, UPPER BODY ...; tattoos by body part, VERIFIED strings TAT_REG_*), rows =
//! the store's items, an item with several styles opens a second list (Style rows, left / right = Wear option).
//! What the player wears over the browsed category is hidden during the try-on (customization_categories.xtbl
//! `Obscure_Grid`, VERIFIED data, that it drives the try-on is GUESSED from its names).
//! GUESSED: row texts WORN / "from" price, tattoo removal is free, hair at the table price 0 = FREE.

use super::*;
use crate::creator::PlayerLook;
use crate::store_app143::{self as data, Outfit, Stock, Wardrobe};
use std::sync::Arc;

/// Seconds a line stays highlighted before the body is rebuilt for it (key repeat does not queue builds).
const SETTLE: f32 = 0.12;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum StockLine {
    /// Item with several styles (item, variants on sale here).
    Item(usize, Vec<usize>),
    /// Item with one style.
    Single(usize, usize),
    /// A style of the open item.
    Style(usize, usize),
    Tattoo(usize),
    /// Dialog only: take this tattoo off.
    TattooOff(usize),
    Hair(usize),
    /// Crib menu: open the wardrobe.
    Wardrobe,
}

#[derive(Clone, Debug, Default)]
pub(super) struct LookMenu {
    wardrobe: bool,
    title: String,
    /// First level lines while an item is open, and where the cursor was.
    parent: Option<(Vec<Line>, usize, usize)>,
    /// Wear option of the open item.
    choice: usize,
}

#[derive(Default)]
pub struct LookState {
    /// The look of the running game (saved text it was read from).
    pub look: PlayerLook,
    src: Option<String>,
    shown: Option<PlayerLook>,
    want: Option<PlayerLook>,
    want_t: f32,
    commit: bool,
}

fn same(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// Hair / beard / ... field of the look for a customization category.
fn hair_field<'a>(l: &'a mut PlayerLook, cat: &str) -> Option<&'a mut String> {
    Some(match cat.to_ascii_lowercase().as_str() {
        "hair" => &mut l.hair,
        "beard" => &mut l.beard,
        "mustache" => &mut l.mustache,
        "sideburns" => &mut l.sideburns,
        "eyebrows" => &mut l.eyebrows,
        _ => return None,
    })
}

impl Shops {
    /// act178: respect of the clothes the player wears (respect178.rs).
    pub(crate) fn style178(&self) -> i64 { self.stock143().map_or(0, |s| self.looks143.look.wardrobe.style(s)) }
    pub(super) fn stock143(&self) -> Option<&Arc<Stock>> {
        self.cat.stock143.as_ref().filter(|_| data::on())
    }

    /// Lines + state of an appearance store; None = not one of ours (old code goes on).
    pub(super) fn look_menu143(&self, site: usize, wardrobe: bool) -> Option<(Vec<Line>, LookMenu)> {
        let s = self.stock143()?;
        let SiteKind::Other(a) = &self.cat.sites[site].kind else {
            return wardrobe.then(|| self.wardrobe143(s));
        };
        if a == "crib clothing" || wardrobe {
            return Some(self.wardrobe143(s));
        }
        if !matches!(a.as_str(), "clothing store" | "hair salon" | "tattoo parlor" | "jewelry store") {
            return None;
        }
        let Some(store) = s.store_of(&self.cat.sites[site].label) else {
            log::warn!("app143: no customization_stores entry for {:?}", self.cat.sites[site].label);
            return None;
        };
        let lines = s.sorted(store.items.clone()).into_iter().filter(|(i, _)| crate::sr2clothes188::suits(&s.items[*i], &self.looks143.look)).map(|(i, v)| self.item_line143(s, i, v)).collect();
        Some((lines, LookMenu { title: self.txt(&store.display, &store.name.replace('_', " ")), ..Default::default() }))
    }

    fn item_line143(&self, s: &Stock, i: usize, v: Vec<usize>) -> Line {
        let it = &s.items[i];
        Line::Stock(if !it.region.is_empty() {
            StockLine::Tattoo(i)
        } else if hair_field(&mut PlayerLook::default(), &it.category).is_some() {
            StockLine::Hair(i)
        } else if v.len() == 1 && data::wear_choices(s, &self.looks143.look.wardrobe, i).len() < 2 {
            StockLine::Single(i, v[0])
        } else {
            StockLine::Item(i, v)
        })
    }

    fn wardrobe143(&self, s: &Stock) -> (Vec<Line>, LookMenu) {
        let w = &self.looks143.look.wardrobe;
        let mut list: Vec<(usize, Vec<usize>)> = Vec::new();
        for (i, it) in s.items.iter().enumerate().filter(|(_, it)| it.region.is_empty() && crate::sr2clothes188::suits(it, &self.looks143.look)) {
            let v: Vec<usize> = (0..it.variants.len()).filter(|&v| w.owns(&it.name, &it.variants[v].name)).collect();
            if !v.is_empty() {
                list.push((i, v));
            }
        }
        let lines = s.sorted(list).into_iter().map(|(i, v)| self.item_line143(s, i, v)).collect();
        (lines, LookMenu { wardrobe: true, title: self.txt("WARDROBE_TITLE", "WARDROBE"), ..Default::default() })
    }

    /// Tab key of one of our lines.
    pub(super) fn tab143(&self, l: &StockLine) -> String {
        let Some(s) = self.stock143() else { return String::new() };
        match l {
            StockLine::Item(i, _) | StockLine::Single(i, _) | StockLine::Tattoo(i) | StockLine::TattooOff(i) | StockLine::Hair(i) => s.tab_key(&s.items[*i]),
            StockLine::Style(i, _) => s.items[*i].display.clone(),
            StockLine::Wardrobe => String::new(),
        }
    }

    fn item_of(l: &StockLine) -> Option<usize> {
        match l {
            StockLine::Item(i, _) | StockLine::Single(i, _) | StockLine::Style(i, _) | StockLine::Tattoo(i) | StockLine::TattooOff(i) | StockLine::Hair(i) => Some(*i),
            StockLine::Wardrobe => None,
        }
    }

    /// Camera category of a line: customization category, or the tattoo region.
    pub(super) fn cam_category143(&self, l: &Line) -> String {
        let (Some(s), Line::Stock(l)) = (self.stock143(), l) else { return String::new() };
        Self::item_of(l).map_or(String::new(), |i| if s.items[i].region.is_empty() { s.items[i].category.clone() } else { s.items[i].region.clone() })
    }

    fn worn143(&self, s: &Stock, l: &StockLine) -> bool {
        let look = &self.looks143.look;
        match l {
            StockLine::Item(i, vs) => vs.iter().any(|v| look.wardrobe.wears(&s.items[*i].name, &s.items[*i].variants[*v].name)),
            StockLine::Single(i, v) | StockLine::Style(i, v) => look.wardrobe.wears(&s.items[*i].name, &s.items[*i].variants[*v].name),
            StockLine::Tattoo(i) | StockLine::TattooOff(i) => look.wardrobe.tattoos.get(&s.items[*i].region).is_some_and(|t| same(t, &s.items[*i].name)),
            StockLine::Hair(i) => hair_field(&mut look.clone(), &s.items[*i].category).is_some_and(|f| same(f, &s.items[*i].name)),
            StockLine::Wardrobe => false,
        }
    }

    fn price143(&self, s: &Stock, l: &StockLine) -> i64 {
        let w = &self.looks143.look.wardrobe;
        match l {
            StockLine::Item(i, vs) => vs.iter().map(|v| s.items[*i].variants[*v].price).min().unwrap_or(0),
            StockLine::Single(i, v) | StockLine::Style(i, v) if w.owns(&s.items[*i].name, &s.items[*i].variants[*v].name) => 0,
            StockLine::Single(i, v) | StockLine::Style(i, v) => s.items[*i].variants[*v].price,
            StockLine::Tattoo(i) if !self.worn143(s, l) => s.items[*i].variants.first().map_or(0, |v| v.price),
            StockLine::Hair(i) if !self.worn143(s, l) => s.items[*i].variants.first().map_or(0, |v| v.price),
            _ => 0,
        }
    }

    fn style_name143(&self, s: &Stock, i: usize, v: usize) -> String {
        s.items[i].variants.get(v).map_or(String::new(), |v| self.txt(&v.display, &pretty(&v.name)))
    }

    /// Name for the dialogs: "Baseball Caps - Black/Gray".
    fn full_name143(&self, s: &Stock, l: &StockLine) -> String {
        match l {
            StockLine::Single(i, v) | StockLine::Style(i, v) if s.items[*i].variants.len() > 1 => format!("{} - {}", self.txt(&s.items[*i].display, &s.items[*i].name), self.style_name143(s, *i, *v)),
            l => Self::item_of(l).map_or(String::new(), |i| self.txt(&s.items[i].display, &s.items[i].name)),
        }
    }

    /// shop30 `retail_line` of our lines: (name, right column, price, info lines).
    pub(super) fn line143(&self, l: &StockLine, m: Option<&LookMenu>) -> (String, String, i64, Vec<(String, String)>) {
        let Some(s) = self.stock143() else { return Default::default() };
        if *l == StockLine::Wardrobe {
            return (self.txt("WARDROBE_TITLE", "WARDROBE"), String::new(), 0, Vec::new());
        }
        let i = Self::item_of(l).unwrap_or(0);
        let it = &s.items[i];
        let w = &self.looks143.look.wardrobe;
        let price = self.price143(s, l);
        let worn = self.worn143(s, l);
        let money = |p: i64| if p > 0 { format!("${p}") } else { self.txt("STORE_FREE", "FREE") };
        let owned = match l {
            StockLine::Item(_, vs) => vs.iter().all(|v| w.owns(&it.name, &it.variants[*v].name)),
            StockLine::Single(_, v) | StockLine::Style(_, v) => w.owns(&it.name, &it.variants[*v].name),
            _ => worn,
        };
        let name = match l {
            StockLine::Style(_, v) => self.style_name143(s, i, *v),
            _ => self.txt(&it.display, &it.name),
        };
        let right = if worn { "WORN".into() } else if owned { self.txt("STORE_OWNED", "OWNED") } else { money(price) };
        let mut info = Vec::new();
        if !owned {
            info.push((self.txt("STORE_PRICE", "Cost"), money(price)));
        }
        if let StockLine::Item(_, vs) = l {
            info.push((self.txt("CUST_ITEM_STYLE", "Style"), vs.len().to_string()));
        }
        if let (StockLine::Style(..), Some(m)) = (l, m) {
            let c = data::wear_choices(s, w, i);
            if let Some((k, _)) = c.get(m.choice.min(c.len().saturating_sub(1))) {
                let t = self.txt(k, &pretty(k.trim_start_matches("CUST_WEAR_")));
                info.push((self.txt("CUST_ITEM_WEAR", "Wear"), if c.len() > 1 { format!("< {t} >") } else { t }));
            } else {
                info.push((self.txt("CUST_ITEM_WEAR", "Wear"), "-".into()));
            }
        }
        let respect = match l {
            StockLine::Item(_, vs) => vs.iter().map(|v| it.variants[*v].respect).max(),
            StockLine::Single(_, v) | StockLine::Style(_, v) => Some(it.variants[*v].respect),
            StockLine::Tattoo(_) => it.variants.first().map(|v| v.respect),
            _ => None,
        };
        if let Some(r) = respect.filter(|r| *r > 0) {
            info.push((self.txt("SUCCESS_RESPECT_TEXT", "Respect"), format!("+{r}")));
        }
        (name, right, price, info)
    }

    /// Text of the purchase / remove question; None = the generic one.
    pub(super) fn ask143(&self, l: &StockLine) -> Option<(String, String)> {
        let s = self.stock143()?;
        let i = Self::item_of(l)?;
        let name = self.full_name143(s, l);
        let region = || {
            let k = data::REGIONS.iter().find(|(n, _)| same(n, &s.items[i].region)).map_or("", |r| r.1);
            self.txt(k, &s.items[i].region)
        };
        let price = format!("${}", self.price143(s, l));
        let title = self.txt("STORE_TITLE_PURCHASING", "PURCHASING");
        Some(match l {
            StockLine::TattooOff(_) => (self.txt("MENU_TITLE_CONFIRM", "CONFIRM"), self.txt("TATTOO_REMOVE", "Do you wish to remove the tattoo from your %s?").replacen("%s", &region(), 1)),
            StockLine::Tattoo(_) => (title, self.txt("TATTOO_CONFIRM_PURCHASE_FULL", "Do you wish to purchase a(n) \"%s\" tattoo on the %s for %s?").replacen("%s", &name, 1).replacen("%s", &region(), 1).replacen("%s", &price, 1)),
            _ => (title, self.txt("STORE_TEXT_CONFIRM_PURCHASE_FULL", "Do you wish to purchase \"%s\" for %s?").replacen("%s", &name, 1).replacen("%s", &price, 1)),
        })
    }

    pub(super) fn leave143(&self, m: &LookMenu, site: usize) -> String {
        if m.wardrobe {
            return self.txt("WARDROBE_LEAVE_FULL", "Do you really want to leave the wardrobe?");
        }
        if self.cat.sites[site].kind == SiteKind::Other("tattoo parlor".into()) {
            return self.txt("TATTOO_LEAVE_FULL", "Do you really want to leave Rusty's Needle?");
        }
        format!("Do you really want to leave {}?", m.title)
    }

    /// Title and legend of our screens.
    pub(super) fn screen143(&self, m: &Menu, out: &mut StoreScreen) {
        let Some(k) = &m.look143 else { return };
        out.title = k.title.to_uppercase();
        let Some(Line::Stock(l)) = m.lines.get(m.sel) else { return };
        let Some(s) = self.stock143() else { return };
        out.accept = match l {
            StockLine::Item(..) | StockLine::Wardrobe => self.txt("CONTROL_SELECT", "SELECT"),
            _ if self.worn143(s, l) && !self.rewear143(s, l, k) => self.txt("CONTROL_REMOVE", "REMOVE"),
            StockLine::Single(i, v) | StockLine::Style(i, v) if self.looks143.look.wardrobe.owns(&s.items[*i].name, &s.items[*i].variants[*v].name) => self.txt("WARDROBE_CONTROL_WEAR", "WEAR"),
            _ => self.txt("CONTROL_PURCHASE", "PURCHASE"),
        };
    }

    /// The worn style is highlighted with another wear option (accept = change the option, not take it off).
    fn rewear143(&self, s: &Stock, l: &StockLine, m: &LookMenu) -> bool {
        let StockLine::Style(i, _) = l else { return false };
        let w = &self.looks143.look.wardrobe;
        let c = data::wear_choices(s, w, *i);
        c.get(m.choice).is_some_and(|(wear, slot)| w.worn.get(slot).is_none_or(|x| !same(&x.item, &s.items[*i].name) || x.wear != *wear))
    }

    /// Keys that only our menus know: (sound, line to confirm). None = the normal store keys.
    pub(super) fn key143(&self, m: &mut Menu, code: KeyCode, combat: &Combat) -> Option<(Option<&'static str>, Option<Line>)> {
        let s = self.stock143()?.clone();
        let accept = matches!(code, KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space);
        let back = matches!(code, KeyCode::Escape | KeyCode::Backspace);
        let side = match code {
            KeyCode::KeyA | KeyCode::ArrowLeft | KeyCode::KeyQ => -1,
            KeyCode::KeyD | KeyCode::ArrowRight | KeyCode::KeyE => 1,
            _ => 0,
        };
        let Some(Line::Stock(line)) = m.lines.get(m.sel).cloned() else {
            return (back && m.look143.as_ref().is_some_and(|k| k.parent.is_some())).then(|| (None, None));
        };
        if line == StockLine::Wardrobe {
            return accept.then(|| (Some("SYS_MENU_SELECT"), Some(Line::Stock(line))));
        }
        let k = m.look143.as_mut()?;
        if k.parent.is_some() {
            if back {
                let (lines, tab, sel) = k.parent.take()?;
                (m.lines, m.tab, m.sel) = (lines, tab, sel);
                return Some((Some("SYS_MENU_BACK"), None));
            }
            if side != 0 {
                let n = Self::item_of(&line).map_or(0, |i| data::wear_choices(&s, &self.looks143.look.wardrobe, i).len()) as i32;
                if n < 2 {
                    return Some((None, None));
                }
                k.choice = (k.choice as i32 + side).rem_euclid(n) as usize;
                return Some((Some("SYS_MENU_LR"), None));
            }
        }
        if !accept {
            return None;
        }
        if let StockLine::Item(i, vs) = &line {
            let w = &self.looks143.look.wardrobe;
            let it = &s.items[*i];
            // cursor on the worn style, wear option as worn
            let at = vs.iter().position(|v| w.wears(&it.name, &it.variants[*v].name)).unwrap_or(0);
            let choice = data::wear_choices(&s, w, *i).iter().position(|(wear, slot)| w.worn.get(slot).is_some_and(|x| same(&x.item, &it.name) && x.wear == *wear)).unwrap_or(0);
            let lines = vs.iter().map(|v| Line::Stock(StockLine::Style(*i, *v))).collect();
            let old = std::mem::replace(&mut m.lines, lines);
            k.parent = Some((old, m.tab, m.sel));
            k.choice = choice;
            (m.tab, m.sel) = (0, at);
            return Some((Some("SYS_MENU_SELECT"), None));
        }
        if matches!(line, StockLine::Tattoo(_)) && self.worn143(&s, &line) {
            let i = Self::item_of(&line)?;
            m.dialog = Some(Dialog::Confirm { line: Line::Stock(StockLine::TattooOff(i)), yes: true });
            return Some((Some("SYS_MENU_SELECT"), None));
        }
        let price = self.price143(&s, &line);
        if price <= 0 {
            return Some((Some("SYS_MENU_SELECT"), Some(Line::Stock(line))));
        }
        if combat.ctl.wallet.cash < price {
            m.dialog = Some(Dialog::Funds(self.full_name143(&s, &line)));
            return Some((Some("SYS_STORE_NO_PURCHASE"), None));
        }
        m.dialog = Some(Dialog::Confirm { line: Line::Stock(line), yes: true });
        Some((Some("SYS_MENU_SELECT"), None))
    }

    /// Accepted line: pay, own, wear / take off.
    pub(super) fn confirm143(&mut self, l: &StockLine, combat: &mut Combat) {
        let Some(s) = self.stock143().cloned() else { return };
        if *l == StockLine::Wardrobe {
            let site = self.menu.as_ref().map_or(0, |m| m.site);
            self.menu = Some(self.build_look_menu143(site, true, combat));
            return;
        }
        let Some(i) = Self::item_of(l) else { return };
        let it = &s.items[i];
        let name = self.full_name143(&s, l);
        let price = self.price143(&s, l);
        if combat.ctl.wallet.cash < price {
            return;
        }
        let mut look = self.looks143.look.clone();
        let choice = self.menu.as_ref().and_then(|m| m.look143.as_ref()).map_or(0, |k| k.choice);
        let mut notice = None;
        match l {
            StockLine::Single(_, v) | StockLine::Style(_, v) => {
                let var = it.variants[*v].name.clone();
                let takes_off = self.worn143(&s, l) && !self.menu.as_ref().and_then(|m| m.look143.as_ref()).is_some_and(|k| self.rewear143(&s, l, k));
                look.wardrobe.owned.insert((it.name.clone(), var.clone()));
                if takes_off {
                    look.wardrobe.worn.retain(|_, w| !(same(&w.item, &it.name) && same(&w.variant, &var)));
                } else if let Some(w) = data::put_on(&s, &look.wardrobe, i, *v, choice) {
                    look.wardrobe = w;
                } else {
                    let key = s.categories.get(&it.category.to_ascii_lowercase()).map_or(String::new(), |c| c.1.clone());
                    notice = Some(self.txt(&key, &self.txt("CUSTOM_CANNOT_WEAR_STRING", "You currently cannot wear this article of clothing.")));
                }
            }
            StockLine::Tattoo(_) => {
                look.wardrobe.tattoos.insert(it.region.clone(), it.name.clone());
            }
            StockLine::TattooOff(_) => {
                look.wardrobe.tattoos.remove(&it.region);
            }
            StockLine::Hair(_) => {
                let off = self.worn143(&s, l);
                if let Some(f) = hair_field(&mut look, &it.category) {
                    *f = if off { String::new() } else { it.name.clone() };
                }
            }
            StockLine::Item(..) | StockLine::Wardrobe => return,
        }
        combat.ctl.wallet.remove(price);
        log::info!("app143: {l:?} {name:?} price ${price} cash ${}: worn {:?} tattoos {:?}", combat.ctl.wallet.cash, look.wardrobe.worn.values().map(|w| format!("{}/{}/{}", w.item, w.variant, w.wear)).collect::<Vec<_>>(), look.wardrobe.tattoos);
        self.looks143.look = look;
        self.looks143.commit = true;
        if let Some(t) = notice
            && let Some(m) = self.menu.as_mut()
        {
            m.dialog = Some(Dialog::Notice(self.cat.strings.get("MENU_TITLE_NOTICE").unwrap_or("NOTICE").to_owned(), t));
        }
    }

    pub(super) fn build_look_menu143(&self, site: usize, wardrobe: bool, combat: &Combat) -> Menu {
        let (mut lines, look) = self.look_menu143(site, wardrobe).map_or((Vec::new(), None), |(l, k)| (l, Some(k)));
        if lines.is_empty() {
            lines.push(Line::Info(if wardrobe { self.txt("WARDROBE_NONE", "None") } else { "No stock available".into() }));
        }
        let mut m = Menu { site, sel: 0, lines, tab: 0, dialog: None, awaiting_stock: false, look143: look };
        m.sel = self.first_in_tab(&m, combat, self.tabs_of(&m, combat).first().map(String::as_str));
        m
    }

    /// The look to show for the highlighted line.
    fn try_on143(&self) -> PlayerLook {
        let base = &self.looks143.look;
        let (Some(m), Some(s)) = (&self.menu, self.stock143()) else { return base.clone() };
        let (Some(k), Some(Line::Stock(l))) = (&m.look143, m.lines.get(m.sel)) else { return base.clone() };
        let Some(i) = Self::item_of(l) else { return base.clone() };
        let it = &s.items[i];
        let mut look = base.clone();
        let w = &base.wardrobe;
        let put = |v: usize, c: usize| data::put_on(s, w, i, v, c);
        match l {
            StockLine::Item(_, vs) if !self.worn143(s, l) => {
                if let Some(x) = vs.first().and_then(|v| put(*v, 0)) { look.wardrobe = x; }
            }
            StockLine::Single(_, v) if !self.worn143(s, l) => {
                if let Some(x) = put(*v, 0) { look.wardrobe = x; }
            }
            StockLine::Style(_, v) => {
                if let Some(x) = put(*v, k.choice) { look.wardrobe = x; }
            }
            StockLine::Tattoo(_) => { look.wardrobe.tattoos.insert(it.region.clone(), it.name.clone()); }
            StockLine::Hair(_) => {
                if let Some(f) = hair_field(&mut look, &it.category) { *f = it.name.clone(); }
            }
            _ => {}
        }
        look.wardrobe.hidden = self.hidden143(s, &look.wardrobe, it);
        look
    }

    /// Slots taken off while this item is looked at.
    fn hidden143(&self, s: &Stock, w: &Wardrobe, it: &data::Item) -> std::collections::BTreeSet<String> {
        if !it.region.is_empty() {
            // tattoos: GUESSED, the covering clothes are off in the parlor
            let legs = it.region.to_ascii_lowercase().contains("leg");
            let top = ["coat", "overshirt", "undershirt"];
            let all = ["coat", "overshirt", "undershirt", "pants", "belts", "shoes", "socks"];
            return if legs { all.iter().chain(&["suit"]).map(|x| x.to_string()).collect() } else { top.iter().chain(&["suit"]).map(|x| x.to_string()).collect() };
        }
        let o: Outfit = data::resolve(s, w);
        let mut set: std::collections::BTreeSet<String> = s.obscure.get(&it.category.to_ascii_lowercase()).into_iter().flatten().filter(|(slot, flag)| {
            flag.is_empty() || o.pieces.iter().any(|p| p.slot == *slot && s.items[p.item].wears[p.wear].active.contains(flag))
        }).map(|(slot, _)| slot.clone()).collect();
        crate::sr2clothes188::hide_more(it, &mut set); // sr2clothes188
        set
    }

    /// app.rs, each frame after `update`: follow the saved look, show the try-on, store what was bought.
    /// Returns a look to build (preview or bought; true = the hair changed); the saved text is updated in place when something was bought.
    pub fn look_frame143(&mut self, dt: f32, saved: &mut String, building: bool) -> Option<(PlayerLook, bool)> {
        if !data::on() || !self.loaded() {
            return None;
        }
        if self.looks143.src.as_ref() != Some(saved) {
            // creator, new game, loaded save, surgeon: they build the body themselves
            let look = if saved.trim().is_empty() { self.cat.default_look143.clone().unwrap_or_default() } else { PlayerLook::from_text(saved).unwrap_or_default() };
            self.looks143.shown = Some(look.clone());
            self.looks143.want = Some(look.clone());
            self.looks143.look = look;
            self.looks143.src = Some(saved.clone());
        }
        if std::mem::take(&mut self.looks143.commit) {
            *saved = self.looks143.look.to_text();
            self.looks143.src = Some(saved.clone());
        }
        self.cam_req143.category = self.menu.as_ref().and_then(|m| m.lines.get(m.sel)).map_or(String::new(), |l| self.cam_category143(l));
        let want = self.try_on143();
        if self.looks143.want.as_ref() != Some(&want) {
            self.looks143.want = Some(want.clone());
            self.looks143.want_t = 0.0;
        }
        self.looks143.want_t += dt;
        let settled = self.looks143.want_t >= SETTLE || self.menu.is_none();
        if building || !settled || self.looks143.shown.as_ref() == Some(&want) {
            return None;
        }
        let hair = self.looks143.shown.as_ref().is_none_or(|s| s.hair != want.hair || s.hair_colour != want.hair_colour);
        self.looks143.shown = Some(want.clone());
        Some((want, hair))
    }
}
