// SPDX-License-Identifier: Apache-2.0
//! sr2play55: first SR2 player creator (SR2 mode only, F2). Retail SR2 runs its creator in Lua/vint
//! (not run yet); this one uses the retail SR2 tables as the option lists:
//! player_presets (gender x race), player_creation_skin_colors (skin_A1..C6),
//! player_creation_hair_color (16), player_creation Morph_Info + player_creation_morph_groups
//! (body / face sliders), customization_items (hair styles, eyebrows, facial hair, clothes by slot;
//! gender from the mesh name cm<Kind>_<u|m|w>..., GUESSED as wear51).
//! Live preview = the SR2 player body (rebuilt on its loader thread). Enter saves (saves/sr2_player.txt).

use crate::sr2_player::Sr2Look;
use crate::sr2_wear as wear;
use sr_formats::sr2_tables::Sr2Install;
use winit::keyboard::KeyCode;

const RACES: [&str; 4] = ["white", "black", "hispanic", "asian"];
const TABS: [&str; 4] = ["BODY", "FACE", "HAIR", "CLOTHES"];
const CLOTH_SLOTS: [&str; 10] = ["headwear", "eyewear", "coat", "overshirt", "undershirt", "suit", "bottoms", "shoes", "gloves", "socks"];
const FACIAL_SLOTS: [&str; 4] = ["beard", "mustache", "sideburns", "5 o-clock shadow"];

/// One option item: (item name, variant, label, mesh gender char u/m/w).
#[derive(Clone, Debug)]
pub(crate) struct Opt {
    pub item: String,
    pub variant: String,
    pub label: String,
    pub g: char,
    /// sr2ui59: customization slot (head hair, eyebrows, beard, mustache, sideburns, ...)
    pub slot: String,
}

/// Retail slider: (group, morph info name, initial value).
#[derive(Clone, Debug)]
pub(crate) struct Slider {
    pub group: String,
    pub name: String,
    pub initial: f32,
}

#[derive(Default)]
pub(crate) struct Lists { // sr2ui59: pub(crate) for the retail creator UI natives (sr2_pcr59.rs)
    pub presets: Vec<wear::Preset>,
    pub skins: Vec<String>,
    pub hair_colors: Vec<String>,
    pub hair: Vec<Opt>,
    pub brows: Vec<Opt>,
    pub facial: Vec<Opt>,
    pub sliders: Vec<Slider>,
    pub clothes: Vec<(String, Vec<Opt>)>,
}

pub(crate) fn gender_of(it: &wear::CustItem) -> char {
    // sr2play55: item names 'male ...' / 'female ...' (eyebrows, hair: mesh hEyeb_E etc. has no u/m/w letter)
    let n = it.name.to_ascii_lowercase();
    if n.starts_with("female ") || n.starts_with("women's ") { return 'w'; }
    if n.starts_with("male ") || n.starts_with("men's ") { return 'm'; }
    match wear::pick_wear(it).and_then(|w| w.mesh.split('_').nth(1).and_then(|s| s.chars().next())) { Some(c @ ('m' | 'w')) => c, Some('f') => 'w', _ => 'u' }
}

pub(crate) fn load_lists() -> Lists {
    let t0 = std::time::Instant::now();
    let mut l = Lists::default();
    let Some(inst) = Sr2Install::find_default() else { return l };
    for g in ["male", "female"] {
        for r in RACES {
            if let Some(p) = crate::sr2_player::preset(&inst, &format!("{g}_{r}")) && p.name.eq_ignore_ascii_case(&format!("{g}_{r}")) { l.presets.push(p); }
        }
    }
    if let Ok(x) = inst.xtbl("player_creation_skin_colors") { l.skins = x.records().iter().filter_map(|r| r.str("Name").map(String::from)).filter(|n| n.starts_with("skin_")).collect(); }
    if let Ok(x) = inst.xtbl("player_creation_hair_color") { l.hair_colors = x.records().iter().filter_map(|r| r.str("Name").map(String::from)).collect(); }
    if let Ok(x) = inst.xtbl("player_creation_morph_groups") {
        let mut init = std::collections::HashMap::new();
        if let Ok(pc) = inst.xtbl("player_creation") {
            for r in pc.records() {
                let mut mi = Vec::new();
                wear::texts(r, &mut mi, "Morph_Info");
                for m in mi { if let Some(n) = m.str("Name") { init.insert(n.to_ascii_lowercase(), m.f32("Initial_Value").unwrap_or(0.5)); } }
            }
        }
        for g in x.records() {
            let gname = g.str("Name").unwrap_or("").to_string();
            if gname.eq_ignore_ascii_case("Global Gender") { continue; } // gender = preset (male/female clothes)
            let mut items = Vec::new();
            wear::texts(g, &mut items, "morph_name");
            for it in items {
                let n = it.text().trim().to_ascii_lowercase();
                if n.is_empty() { continue; }
                l.sliders.push(Slider { group: gname.clone(), initial: init.get(&n).copied().unwrap_or(0.5), name: n });
            }
        }
    }
    let items = wear::load_items(&inst);
    let strings = wear::load_strings(&inst);
    let meshes = inst.vpps.iter().find(|v| v.path.as_deref().and_then(std::path::Path::file_name).is_some_and(|n| n.eq_ignore_ascii_case("meshes.vpp_pc")));
    let has_mesh = |it: &wear::CustItem| wear::pick_wear(it).is_some_and(|w| meshes.is_none_or(|m| m.find(&format!("{}.cmesh_pc", w.mesh)).is_some()));
    let label = |it: &wear::CustItem, v: Option<&wear::WearVariant>| {
        let n = wear::display_text(&strings, &it.display).unwrap_or_else(|| it.name.clone());
        match v { Some(v) if it.variants.len() > 1 => format!("{n} ({})", wear::display_text(&strings, &v.display).unwrap_or_else(|| v.name.clone())), _ => n }
    };
    let ok = |it: &wear::CustItem| !it.name.is_empty() && !it.name.to_ascii_lowercase().contains("placeholder") && !it.name.to_ascii_lowercase().contains("test ") && has_mesh(it);
    for it in items.iter().filter(|i| ok(i)) {
        let slot = it.slot.to_ascii_lowercase();
        let one = || Opt { item: it.name.clone(), variant: String::new(), label: label(it, None), g: gender_of(it), slot: slot.clone() };
        if slot == "head hair" { l.hair.push(one()); }
        else if slot == "eyebrows" { l.brows.push(one()); }
        else if FACIAL_SLOTS.contains(&slot.as_str()) { l.facial.push(one()); }
        else if let Some(s) = CLOTH_SLOTS.iter().find(|s| **s == slot) {
            let e = match l.clothes.iter().position(|(n, _)| n == s) { Some(i) => i, None => { l.clothes.push((s.to_string(), Vec::new())); l.clothes.len() - 1 } };
            if it.variants.is_empty() { l.clothes[e].1.push(one()); }
            for v in &it.variants { l.clothes[e].1.push(Opt { item: it.name.clone(), variant: v.name.clone(), label: label(it, Some(v)), g: gender_of(it), slot: slot.clone() }); }
        }
    }
    l.clothes.sort_by_key(|(s, _)| CLOTH_SLOTS.iter().position(|x| x == s));
    for v in [&mut l.hair, &mut l.brows, &mut l.facial] { v.sort_by_cached_key(|o| o.label.to_ascii_lowercase()); }
    for (lab, v) in [("hair", &l.hair), ("brows", &l.brows), ("facial", &l.facial)] { log::info!("sr2play55 creator: {lab} u/m/w {}/{}/{}", v.iter().filter(|o| o.g == 'u').count(), v.iter().filter(|o| o.g == 'm').count(), v.iter().filter(|o| o.g == 'w').count()); }
    log::info!("sr2play55 creator: lists {} presets, {} skins, {} hair colours, {} hair, {} brows, {} facial, {} sliders, clothes {:?} in {:.0} ms", l.presets.len(), l.skins.len(), l.hair_colors.len(), l.hair.len(), l.brows.len(), l.facial.len(), l.sliders.len(), l.clothes.iter().map(|(s, v)| (s.as_str(), v.len())).collect::<Vec<_>>(), t0.elapsed().as_secs_f32() * 1000.0);
    l
}

enum Kind {
    /// options, current index (0 = default / none where noted)
    Choice(Vec<String>, usize),
    /// value 0..1
    Slider(f32),
}

struct Row {
    label: String,
    kind: Kind,
}

/// sr2play55: the SR2 creator state.
pub(crate) struct Sr2Creator {
    lists: Lists,
    pub look: Sr2Look,
    orig: Sr2Look,
    tab: usize,
    row: usize,
    /// body turn (radians) added to the player facing while open
    pub spin: f32,
    pub done: Option<bool>,
    /// sr2ui59: retail SR2 creator screen (pcr01 vint + Lua); None = old debug panel
    pub pcr59: Option<crate::sr2_pcr59::PcrUi>,
}

impl Sr2Creator {
    pub(crate) fn open(look: Sr2Look) -> Self {
        let pcr59 = if crate::sr2_pcr59::on() { crate::sr2_pcr59::PcrUi::open(look.clone()).map_err(|e| log::warn!("sr2ui59: retail creator failed, debug panel instead: {e:#}")).ok() } else { None }; // sr2ui59
        Sr2Creator { lists: load_lists(), orig: look.clone(), look, tab: 0, row: 0, spin: 0.0, done: None, pcr59 }
    }

    fn preset(&self) -> Option<&wear::Preset> {
        self.lists.presets.iter().find(|p| p.name.eq_ignore_ascii_case(&self.look.preset)).or(self.lists.presets.first())
    }
    fn female(&self) -> bool { self.preset().is_some_and(|p| p.female) }
    fn fits(&self, o: &Opt) -> bool { o.g == 'u' || (o.g == 'w') == self.female() }

    /// Current value of slider `s` (look, else preset morph, else retail initial).
    fn slider_value(&self, s: &Slider) -> f32 {
        if let Some((_, v)) = self.look.sliders.iter().find(|(n, _)| *n == s.name) { return *v; }
        if let Some(p) = self.preset() && let Some((_, v)) = p.morphs.iter().find(|(n, _)| n.eq_ignore_ascii_case(&s.name)) { return *v; }
        s.initial
    }

    /// Worn facial list (eyebrows first) - look's or the preset's.
    fn facial(&self) -> Vec<String> {
        self.look.facial.clone().unwrap_or_else(|| self.preset().map(|p| p.facial.clone()).unwrap_or_default())
    }
    fn facial_in(&self, list: &[Opt]) -> Option<String> {
        self.facial().into_iter().find(|f| list.iter().any(|o| o.item.eq_ignore_ascii_case(f)))
    }

    fn opts<'a>(&'a self, v: &'a [Opt]) -> Vec<&'a Opt> { v.iter().filter(|o| self.fits(o)).collect() }

    fn rows(&self) -> Vec<Row> {
        let mut r = Vec::new();
        let p = self.preset();
        match self.tab {
            0 => {
                let race = p.map(|p| p.name.split('_').nth(1).unwrap_or("white").to_string()).unwrap_or_default();
                r.push(Row { label: "Gender".into(), kind: Kind::Choice(vec!["Male".into(), "Female".into()], self.female() as usize) });
                r.push(Row { label: "Race (preset)".into(), kind: Kind::Choice(RACES.iter().map(|s| s.to_string()).collect(), RACES.iter().position(|x| *x == race).unwrap_or(0)) });
                let skin = if self.look.skin.is_empty() { p.map(|p| p.skin.clone()).unwrap_or_default() } else { self.look.skin.clone() };
                r.push(Row { label: "Skin tone".into(), kind: Kind::Choice(self.lists.skins.clone(), self.lists.skins.iter().position(|s| s.eq_ignore_ascii_case(&skin)).unwrap_or(0)) });
                for s in self.lists.sliders.iter().filter(|s| s.group == "Global Body") { r.push(Row { label: s.name.clone(), kind: Kind::Slider(self.slider_value(s)) }); }
            }
            1 => {
                for s in self.lists.sliders.iter().filter(|s| s.group != "Global Body") { r.push(Row { label: format!("{}: {}", s.group, s.name), kind: Kind::Slider(self.slider_value(s)) }); }
            }
            2 => {
                let hair = self.opts(&self.lists.hair);
                let cur = match self.look.hair.as_str() { "" => p.map(|p| p.hair.clone()).unwrap_or_default(), "-" => String::new(), h => h.to_string() };
                let mut names = vec!["(bald)".to_string()];
                names.extend(hair.iter().map(|o| o.label.clone()));
                r.push(Row { label: "Hair style".into(), kind: Kind::Choice(names, hair.iter().position(|o| o.item.eq_ignore_ascii_case(&cur)).map_or(0, |i| i + 1)) });
                let hc = if self.look.hair_color.is_empty() { p.map(|p| p.hair_color.clone()).unwrap_or_default() } else { self.look.hair_color.clone() };
                r.push(Row { label: "Hair colour".into(), kind: Kind::Choice(self.lists.hair_colors.clone(), self.lists.hair_colors.iter().position(|s| s.eq_ignore_ascii_case(&hc)).unwrap_or(0)) });
                for (label, list) in [("Eyebrows", &self.lists.brows), ("Facial hair", &self.lists.facial)] {
                    let o = self.opts(list);
                    let cur = self.facial_in(list);
                    let mut names = vec!["(none)".to_string()];
                    names.extend(o.iter().map(|x| x.label.clone()));
                    r.push(Row { label: label.into(), kind: Kind::Choice(names, cur.and_then(|c| o.iter().position(|x| x.item.eq_ignore_ascii_case(&c))).map_or(0, |i| i + 1)) });
                }
            }
            _ => {
                for (slot, list) in &self.lists.clothes {
                    let o = self.opts(list);
                    let worn = self.look.clothes.iter().find(|(i, _)| list.iter().any(|x| x.item.eq_ignore_ascii_case(i)));
                    let mut names = vec!["(retail default)".to_string()];
                    names.extend(o.iter().map(|x| x.label.clone()));
                    let cur = worn.and_then(|(i, v)| o.iter().position(|x| x.item.eq_ignore_ascii_case(i) && (v.is_empty() || x.variant.eq_ignore_ascii_case(v)))).map_or(0, |i| i + 1);
                    r.push(Row { label: slot.clone(), kind: Kind::Choice(names, cur) });
                }
            }
        }
        r
    }

    fn set_preset(&mut self, female: bool, race: &str) {
        let name = format!("{}_{race}", if female { "female" } else { "male" });
        if name == self.look.preset { return; }
        let gender_change = self.female() != female;
        self.look.preset = name;
        // new face preset: its skin / hair / facial hair; race sliders follow the preset
        self.look.skin.clear();
        self.look.hair.clear();
        self.look.hair_color.clear();
        self.look.facial = None;
        self.look.sliders.retain(|(n, _)| !RACES.contains(&n.as_str()) && n != "asian" && n != "black" && n != "white");
        if gender_change { self.look.clothes.clear(); }
    }

    fn set_slider(&mut self, name: &str, v: f32) {
        let v = (v * 100.0).round() / 100.0;
        match self.look.sliders.iter_mut().find(|(n, _)| n == name) { Some(x) => x.1 = v, None => self.look.sliders.push((name.to_string(), v)) }
    }

    fn change(&mut self, d: i32) {
        let rows = self.rows();
        let Some(row) = rows.get(self.row) else { return };
        let step = |cur: usize, n: usize| ((cur as i32 + d).rem_euclid(n.max(1) as i32)) as usize;
        match (&row.kind, self.tab) {
            (Kind::Slider(v), _) => {
                let s = self.lists.sliders.iter().filter(|s| if self.tab == 0 { s.group == "Global Body" } else { s.group != "Global Body" }).nth(if self.tab == 0 { self.row - 3 } else { self.row }).cloned();
                if let Some(s) = s { self.set_slider(&s.name, (v + 0.1 * d as f32).clamp(0.0, 1.0)); }
            }
            (Kind::Choice(o, cur), 0) => {
                let n = step(*cur, o.len());
                let race = self.preset().map(|p| p.name.split('_').nth(1).unwrap_or("white").to_string()).unwrap_or_else(|| "white".into());
                match self.row {
                    0 => self.set_preset(n == 1, &race),
                    1 => { let f = self.female(); self.set_preset(f, RACES[n]); }
                    _ => self.look.skin = o[n].clone(),
                }
            }
            (Kind::Choice(o, cur), 2) => {
                let n = step(*cur, o.len());
                match self.row {
                    0 => self.look.hair = if n == 0 { "-".into() } else { self.opts(&self.lists.hair).get(n - 1).map(|x| x.item.clone()).unwrap_or_default() },
                    1 => self.look.hair_color = o[n].clone(),
                    k => {
                        let list = if k == 2 { &self.lists.brows } else { &self.lists.facial };
                        let pick = if n == 0 { None } else { self.opts(list).get(n - 1).map(|x| x.item.clone()) };
                        let mut f: Vec<String> = self.facial().into_iter().filter(|x| !list.iter().any(|o| o.item.eq_ignore_ascii_case(x))).collect();
                        if let Some(p) = pick { f.push(p); }
                        self.look.facial = Some(f);
                    }
                }
            }
            (Kind::Choice(o, cur), _) => {
                let n = step(*cur, o.len());
                let Some((_, list)) = self.lists.clothes.get(self.row) else { return };
                let list = list.clone();
                self.look.clothes.retain(|(i, _)| !list.iter().any(|x| x.item.eq_ignore_ascii_case(i)));
                if n > 0 && let Some(x) = self.opts(&list).get(n - 1) { self.look.clothes.push((x.item.clone(), x.variant.clone())); }
            }
        }
    }

    /// Key press. Returns true if used.
    pub(crate) fn key(&mut self, code: KeyCode) -> bool {
        if let Some(p) = self.pcr59.as_mut() { return p.key(code); } // sr2ui59
        let n = self.rows().len().max(1);
        match code {
            KeyCode::ArrowUp | KeyCode::KeyW => self.row = (self.row + n - 1) % n,
            KeyCode::ArrowDown | KeyCode::KeyS => self.row = (self.row + 1) % n,
            KeyCode::ArrowLeft | KeyCode::KeyA => self.change(-1),
            KeyCode::ArrowRight | KeyCode::KeyD => self.change(1),
            KeyCode::KeyQ | KeyCode::PageUp => { self.tab = (self.tab + TABS.len() - 1) % TABS.len(); self.row = 0; }
            KeyCode::KeyE | KeyCode::PageDown | KeyCode::Tab => { self.tab = (self.tab + 1) % TABS.len(); self.row = 0; }
            KeyCode::KeyZ => self.spin -= 0.4,
            KeyCode::KeyX => self.spin += 0.4,
            KeyCode::Backspace => self.look = self.orig.clone(),
            KeyCode::Enter | KeyCode::NumpadEnter => self.done = Some(true),
            KeyCode::Escape | KeyCode::F2 => self.done = Some(false),
            _ => return false,
        }
        true
    }

    /// Camera framing: (distance, look height) - the face tab zooms on the head.
    pub(crate) fn framing(&self) -> (f32, f32) {
        if let Some(p) = &self.pcr59 { return if p.focus() == "body" { (2.9, 1.0) } else { (1.0, 1.62) }; } // sr2ui59: retail store_set_camera_pos
        if self.tab == 1 || self.tab == 2 { (1.0, 1.62) } else { (2.9, 1.0) }
    }

    /// Draw the panel (SR1 creator colours GUESSED: dark panel, purple selection).
    pub(crate) fn draw(&self, out: &mut Vec<sr_ui::UiQuad>, font: &sr_ui::FontAtlas, _w: f32, h: f32, building: bool) {
        if let Some(p) = &self.pcr59 { p.draw(out, _w, h); return; } // sr2ui59
        let (x, y0, pw) = (24.0, 24.0, 470.0);
        out.push(sr_ui::UiQuad::solid(x, y0, pw, h - 48.0, [0.02, 0.02, 0.04, 0.78]));
        let white = [1.0, 1.0, 1.0, 1.0];
        let dim = [0.7, 0.7, 0.75, 1.0];
        sr_ui::text(out, font, "SAINTS ROW 2 - CREATE YOUR CHARACTER", x + 14.0, y0 + 10.0, 20.0, white, sr_ui::Align::Left);
        let tw = (pw - 28.0) / TABS.len() as f32;
        for (i, t) in TABS.iter().enumerate() {
            let tx = x + 14.0 + tw * i as f32;
            if i == self.tab { out.push(sr_ui::UiQuad::solid(tx, y0 + 40.0, tw - 4.0, 26.0, [0.45, 0.18, 0.62, 0.95])); }
            sr_ui::text(out, font, t, tx + (tw - 4.0) * 0.5, y0 + 44.0, 18.0, if i == self.tab { white } else { dim }, sr_ui::Align::Center);
        }
        let rows = self.rows();
        let line = 26.0;
        let top = y0 + 78.0;
        let max_rows = (((h - 48.0) - 78.0 - 70.0) / line).max(1.0) as usize;
        let first = self.row.saturating_sub(max_rows.saturating_sub(1));
        for (k, r) in rows.iter().enumerate().skip(first).take(max_rows) {
            let y = top + (k - first) as f32 * line;
            if k == self.row { out.push(sr_ui::UiQuad::solid(x + 8.0, y - 2.0, pw - 16.0, line - 2.0, [0.45, 0.18, 0.62, 0.55])); }
            let cut = |t: &str, n: usize| if t.chars().count() > n { format!("{}.", t.chars().take(n - 1).collect::<String>()) } else { t.to_string() };
            sr_ui::text(out, font, &cut(&r.label, 26), x + 16.0, y + 2.0, 17.0, white, sr_ui::Align::Left);
            match &r.kind {
                Kind::Choice(o, c) => {
                    let v = o.get(*c).map_or(String::new(), |s| cut(s, 22));
                    sr_ui::text(out, font, &format!("< {v} >"), x + pw - 16.0, y + 2.0, 17.0, if k == self.row { white } else { dim }, sr_ui::Align::Right);
                }
                Kind::Slider(v) => {
                    let (bx, bw) = (x + pw - 186.0, 170.0);
                    out.push(sr_ui::UiQuad::solid(bx, y + 9.0, bw, 6.0, [0.25, 0.25, 0.3, 1.0]));
                    out.push(sr_ui::UiQuad::solid(bx, y + 9.0, bw * v.clamp(0.0, 1.0), 6.0, [0.75, 0.45, 0.95, 1.0]));
                    out.push(sr_ui::UiQuad::solid(bx + bw * v.clamp(0.0, 1.0) - 3.0, y + 4.0, 6.0, 16.0, white));
                }
            }
        }
        let hy = y0 + (h - 48.0) - 58.0;
        sr_ui::text(out, font, "Up/Down select   Left/Right change   Q/E tab   Z/X turn", x + 14.0, hy, 15.0, dim, sr_ui::Align::Left);
        sr_ui::text(out, font, "Enter save   Esc cancel   Backspace undo all", x + 14.0, hy + 20.0, 15.0, dim, sr_ui::Align::Left);
        if building { sr_ui::text(out, font, "updating...", x + pw - 16.0, y0 + 12.0, 15.0, [1.0, 0.85, 0.3, 1.0], sr_ui::Align::Right); }
    }
}

impl Sr2Creator {
    /// sr2ui59: per-frame tick of the retail creator screen (Lua, tweens, textures, look sync, exit).
    pub(crate) fn frame59(&mut self, renderer: &mut sr_render::Renderer, keys: &std::collections::HashSet<KeyCode>, dt: f32) {
        let Some(p) = self.pcr59.as_mut() else { return };
        p.frame(dt, keys);
        self.spin += p.take_spin63(); // mouse63: drag the 3D view = rotate the character
        p.upload(renderer);
        let l = p.look();
        if l != self.look { self.look = l; }
        if p.finished() && self.done.is_none() { self.done = Some(true); }
    }

    /// mouse63: true when the retail (vint) creator screen is up and takes the mouse.
    pub(crate) fn mouse63(&self) -> bool { self.pcr59.is_some() }
    pub(crate) fn mouse_move63(&mut self, x: f32, y: f32) { if let Some(p) = self.pcr59.as_mut() { p.mouse_move(x, y); } }
    pub(crate) fn mouse_button63(&mut self, left: bool, pressed: bool) -> bool { self.pcr59.as_mut().is_some_and(|p| p.mouse_button(left, pressed)) }
    pub(crate) fn wheel63(&mut self, steps: f32) -> bool { self.pcr59.as_mut().is_some_and(|p| p.wheel(steps)) }

    /// The look when the creator was opened (Esc restores it).
    pub(crate) fn original(&self) -> &Sr2Look { &self.orig }
}

#[cfg(test)]
mod pcr58_tests {
    /// sr2pcr58: dump the retail SR2 player-creation UI files (pcr01 vint/lua, menu art pegs, fonts, strings)
    /// to _engine_scratch/s58/pcr/x + a member listing (names only) of every interface-ish file.
    #[test]
    #[ignore]
    fn sr2pcr58_dump() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let out = std::path::PathBuf::from("../../_engine_scratch/s58/pcr/x");
        std::fs::create_dir_all(&out).unwrap();
        let mut list = String::new();
        let mut n = 0;
        for v in &inst.vpps {
            let vn = v.path.as_ref().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let lvn = vn.to_ascii_lowercase();
            if lvn.starts_with("chunks") || lvn.starts_with("music") || lvn.starts_with("audio") || lvn.starts_with("anims") { continue; }
            for e in &v.entries {
                let l = e.name.to_ascii_lowercase();
                let iface = l.ends_with(".vint_doc") || l.ends_with(".vf3_pc") || l.ends_with(".lua") || l.ends_with(".le_strings")
                    || (l.ends_with("peg_pc") && (l.starts_with("ui_") || l.contains("menu") || l.contains("pcr") || l.contains("cust") || l.contains("btn") || l.contains("font") || l.contains("fnt") || l.contains("hud") || l.contains("store") || l.contains("interface") || l.contains("pause") || l.contains("main") || l.contains("swatch")));
                if !iface { continue; }
                list.push_str(&format!("{vn}\t{}\t{}\n", e.name, e.size));
                let want = l.contains("pcr") || l.contains("menu_base") || l.contains("menu_") && l.ends_with(".vint_doc") || l.ends_with(".vf3_pc") || l.contains("swatch") || l.contains("btn") || l.contains("store_common") || l.contains("cust") && !l.ends_with(".lua");
                if want && e.size < 6_000_000 {
                    let name = if out.join(&e.name).exists() { format!("{}.{vn}", e.name) } else { e.name.clone() };
                    if let Ok(d) = v.read(e) { std::fs::write(out.join(&name), d).unwrap(); n += 1; }
                }
            }
        }
        std::fs::write(out.join("list.txt"), &list).unwrap();
        // strings used by pcr01.lua / menu_base.lua
        let strings = crate::sr2_wear::load_strings(&inst);
        let mut s = String::new();
        for f in ["pcr01.lua", "menu_base.lua"] {
            let Some(d) = inst.read(f) else { continue };
            let t = String::from_utf8_lossy(&d).to_string();
            let mut seen = std::collections::BTreeSet::new();
            for part in t.split('"').skip(1).step_by(2) {
                if part.len() > 2 && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && seen.insert(part.to_string()) {
                    if let Some(x) = crate::sr2_wear::display_text(&strings, part) { s.push_str(&format!("{f}\t{part}\t{x}\n")); }
                }
            }
        }
        for k in ["CONTROL_SELECT", "CONTROL_BACK", "MENU_BACK", "PLAYER_CREATION_RANDOMIZE", "CONTROL_ZOOM_AND_ROTATE", "CUST_MENU_EXIT", "PLAYER_CREATION_TITLE", "CUST_PLAYER_CREATION", "PLASTIC_SURGEON", "MENU_TITLE_CONFIRM", "PCR_EXIT_CONFIRM", "CUST_EXIT_CONFIRM"] {
            if let Some(x) = crate::sr2_wear::display_text(&strings, k) { s.push_str(&format!("extra\t{k}\t{x}\n")); }
        }
        std::fs::write(out.join("strings.txt"), &s).unwrap();
        println!("sr2pcr58 dump: {n} files, {} list lines, {} strings", list.lines().count(), s.lines().count());
    }

    /// sr2pcr58: bitmap -> peg index of the SR2 UI pegs + PNGs of the bitmaps the creator vint docs use.
    #[test]
    #[ignore]
    fn sr2pcr58_pegs() {
        use sr_formats::sr2_peg;
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let base = std::path::PathBuf::from("../../_engine_scratch/s58/pcr");
        let wanted: Vec<String> = std::fs::read_to_string(base.join("x/wanted.txt")).unwrap_or_default().lines().map(|l| l.trim().to_ascii_lowercase()).filter(|l| !l.is_empty()).collect();
        std::fs::create_dir_all(base.join("img")).unwrap();
        let mut idx = String::new();
        let mut got = 0;
        for v in &inst.vpps {
            let vn = v.path.as_ref().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            if !(vn.starts_with("pegs") || vn.starts_with("common") || vn.starts_with("patch")) { continue; }
            for e in &v.entries {
                let l = e.name.to_ascii_lowercase();
                if !l.ends_with(".peg_pc") || l.ends_with(".g_peg_pc") { continue; }
                let Ok(d) = v.read(e) else { continue };
                let Ok(p) = sr2_peg::parse(&d) else { continue };
                let stem = &e.name[..e.name.len() - 7];
                let mut g: Option<Vec<u8>> = None;
                for b in &p.entries {
                    idx.push_str(&format!("{vn}\t{}\t{}\t{}x{}\t{}\n", e.name, b.name, b.width, b.height, b.format));
                    let bn = b.name.to_ascii_lowercase();
                    let bs = bn.trim_end_matches(".tga").trim_end_matches(".dds").to_string();
                    let fnt = l.starts_with("fnt_") || l.starts_with("ui_pcr") || l.starts_with("ui_pc_");
                    if wanted.contains(&bs) || fnt {
                        if g.is_none() { g = inst.read(&format!("{stem}.g_peg_pc")); }
                        if let Some(g) = &g && let Ok(img) = sr2_peg::decode(g, b, 0, 0) {
                            let _ = sr_render::save_png(&base.join(format!("img/{bs}.png")), img.width as u32, img.height as u32, &img.rgba);
                            got += 1;
                        }
                    }
                }
            }
        }
        std::fs::write(base.join("x/pegindex.txt"), &idx).unwrap();
        println!("sr2pcr58 pegs: {} index lines, {got} images", idx.lines().count());
    }

    /// sr2pcr58: find the bitmap sheet table (sub-rects of ui_bms_* sheets) + dump the interface-backend sheets.
    #[test]
    #[ignore]
    fn sr2pcr58_sheets() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let base = std::path::PathBuf::from("../../_engine_scratch/s58/pcr");
        let mut n = 0;
        for v in &inst.vpps {
            let vn = v.path.as_ref().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            if vn.starts_with("chunks") || vn.starts_with("music") || vn.starts_with("audio") || vn.starts_with("anims") { continue; }
            for e in &v.entries {
                let l = e.name.to_ascii_lowercase();
                if (l.contains("sheet") || l.contains("bms") || l.contains("bitmap")) && !l.ends_with("peg_pc") {
                    println!("sr2pcr58 sheet member {vn} {} {}", e.name, e.size);
                    if let Ok(d) = v.read(e) { std::fs::write(base.join("x").join(&e.name), d).unwrap(); n += 1; }
                }
            }
        }
        let peg = inst.read("interface-backend.peg_pc").and_then(|d| sr_formats::sr2_peg::parse(&d).ok());
        let g = inst.read("interface-backend.g_peg_pc");
        if let (Some(p), Some(g)) = (peg, g) {
            for b in &p.entries {
                if let Ok(img) = sr_formats::sr2_peg::decode(&g, b, 0, 0) {
                    let _ = sr_render::save_png(&base.join(format!("img/{}.png", b.name.trim_end_matches(".tga"))), img.width as u32, img.height as u32, &img.rgba);
                }
            }
        }
        println!("sr2pcr58 sheets: {n} members");
    }
}
