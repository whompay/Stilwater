// SPDX-License-Identifier: Apache-2.0
//! In-game HUD (H toggles it): loads the game's HUD textures and fonts,
//! fills an [`sr_ui::HudState`] each frame and hands the quads to the
//! renderer's overlay (drawn after the 3D pass, also in screenshots).
//!
//! Shown: round minimap bottom-left (`mapsaintsrow.tga`, rotating with the
//! camera, player arrow, north badge) with a health arc, cash and clock top
//! right, a debug line top left (fps, position, yaw, chunk, mode). Health and
//! cash come from combat.rs (`HudLayer::game`), placeholders without it.
//! combat adds: police notoriety stars under the clock, the weapon icon with
//! magazine / reserve rounds, and a reticle while aiming.

use crate::assets::Assets;
use crate::world::World;
use glam::Vec3;
use sr_render::Renderer;
use sr_ui::{Align, FontAtlas, Hud, HudState, Sprite, UiQuad};

pub struct HudLayer {
    pub visible: bool,
    pub hud: Hud,
    pub state: HudState,
    /// combat: player health / cash / notoriety / weapon (None: placeholders).
    pub game: Option<crate::combat::GameHud>,
    /// lc01: mission objective / help / blips / cutscene card / end screen.
    pub mission: Option<crate::mission::hud::MissionHud>,
    /// hud16: cash shown for a while after it changes (retail).
    cash_seen: Option<i64>,
    cash_changed: std::time::Instant,
    /// hud18: static radar icons (stores, cribs, activities), set once their data loads.
    pub pois: Vec<sr_ui::RadarBlip>,
    /// hud18: story mission starts (id, icon); the next one per storyline is shown.
    pub mission_starts: Vec<(String, sr_ui::RadarBlip)>,
    pub missions_done: Vec<String>,
    /// hud18: moving radar dots this frame (enemies, cops), filled by the app.
    pub dots: Vec<sr_ui::RadarBlip>,
    /// homie30: follower slots (portrait, health, revive timer), filled by the app from Peds homies.
    pub followers: Vec<sr_ui::FollowerSlot>,
    /// world120 (#75): retail cash font outline layer (px_thinoutline under px_thin) + STILWATER_CASH120=dbg candidates.
    cash120_out: Option<FontAtlas>,
    cash120_dbg: Vec<(String, FontAtlas)>,
}

/// world120 (#75): STILWATER_CASH120=0 = old cash (px_hdg 30 px, heavy black outline).
/// loot125 #132: STILWATER_AMMO125=0 = old (an empty firearm shows 'x1' like fists).
fn ammo125_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_AMMO125").map_or(true, |v| v.trim() != "0"))
}
/// play122 #103: STILWATER_AMMO122=0 = old ammo text (px_hdg 22 px).
fn ammo122_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_AMMO122").map_or(true, |v| v.trim() != "0"))
}

/// ui178 #103: DEFAULT OFF (never looked at in game), STILWATER_AMMO178=1 = on, off = old (rounds beside the disc in place of the respect multiplier).
fn ammo178_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_AMMO178").is_ok_and(|v| v.trim() == "1"))
}

fn cash120_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_CASH120").is_ok_and(|v| v.trim() == "0"))
}
fn env_f32_120(k: &str, d: f32) -> f32 {
    std::env::var(k).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(d)
}

impl HudLayer {
    /// Upload the HUD textures and fonts that exist; missing ones degrade
    /// to plain colours (logged).
    pub fn new(assets: &Assets, renderer: &mut Renderer) -> Self {
        let mut hud = Hud::new();
        for (peg, tex) in sr_ui::HUD_TEXTURES {
            match assets.texture(tex, &[peg.to_owned()]) {
                Some(t) => {
                    renderer.upload_overlay_texture(&t);
                    hud.add_texture(tex);
                }
                None => log::warn!("hud: texture {tex} ({peg}) not found"),
            }
        }
        // combat: weapon icons (sheet 02) and reticles (sheet 04)
        for tex in [Some(SHEET_RETICLES), crate::item168::timer178_on().then_some("hud_sheet_08.tga")].into_iter().flatten() { // ui178: + drug timer sheet // hud16: sheet 02 is in sr_ui::HUD_TEXTURES now
            match assets.texture(tex, &[sr_ui::SHEET_TEXTURE.0.to_owned()]) {
                Some(t) => {
                    renderer.upload_overlay_texture(&t);
                    hud.add_texture(tex);
                }
                None => log::warn!("hud: texture {tex} not found"),
            }
        }
        if crate::item168::on() { // wheel168 (#307): generated kbm arrow-keys glyph of the item radial (GUESSED art)
            let (w, h, px) = sr_ui::keys168_rgba();
            renderer.upload_overlay_texture(&sr_render::texture::TextureData::from_rgba(sr_ui::KEYS168_TEXTURE, w, h, px));
            hud.add_texture(sr_ui::KEYS168_TEXTURE);
        }
        hud.font_debug = load_font(assets, renderer, &mut hud, sr_ui::FONT_DEBUG);
        hud.font_big = load_font(assets, renderer, &mut hud, sr_ui::FONT_BIG);
        hud.font_big_outline = load_font(assets, renderer, &mut hud, sr_ui::FONT_BIG_OUTLINE);
        hud.font_subtitle = load_font(assets, renderer, &mut hud, sr_ui::FONT_SUBTITLE); // cutscene10: subtitles
        // front14 (s13-hud_1to1): the FPS/POS/CHUNK line is a developer overlay, not retail HUD.
        // STILWATER_HUD_DEBUG=1 (or --flow-test logs) brings it back.
        hud.config.show_debug = std::env::var("STILWATER_HUD_DEBUG").as_deref() == Ok("1");
        // hud16: STILWATER_HUD_DUMP=1 writes every texture of the interface PEGs to out/hudpeg/*.png (research).
        if std::env::var("STILWATER_HUD_DUMP").as_deref() == Ok("1") {
            dump_interface_pegs(assets);
        }
        // world120 (#75): retail cash = thin regular font, light grey, soft dark outline (bench_results frames).
        let cash120_out = if cash120_on() { load_font(assets, renderer, &mut hud, "px_thinoutline.vf3_xbox2") } else { None };
        let mut cash120_dbg = Vec::new();
        if std::env::var("STILWATER_CASH120").is_ok_and(|v| v.trim() == "dbg") {
            for n in ["px_thin", "px_thinvar", "px_digital", "timemono", "px_giantvar", "ige_regular", "cellfont", "px_hdg"] {
                if let Some(f) = load_font(assets, renderer, &mut hud, &format!("{n}.vf3_xbox2")) {
                    log::info!("cash120: font {n} height {} (nominal)", f.font.height());
                    cash120_dbg.push((n.to_owned(), f));
                }
            }
        }
        log::info!("hud: {} textures/atlases resident (H toggles the HUD)", hud.textures.len());
        Self { visible: true, hud, state: HudState::default(), game: None, mission: None, cash_seen: None, cash_changed: std::time::Instant::now(), pois: Vec::new(), dots: Vec::new(), mission_starts: Vec::new(), missions_done: Vec::new(), followers: Vec::new(), cash120_out, cash120_dbg } // homie30: followers
    }

    /// world120 (#75): retail money text. VERIFIED from retail recomp frames (_release_test bench_results
    /// dt3_f_a_run1.png '$448.80', g_on1_run2.png '$160.00', 1920x1080 -> /1.5 = 720p): right edge x 1175 (= xtbl
    /// XBox2 Money X 536 from the centre), digit top y 186, digit height 16 px, stroke ~2 px, regular-weight sans,
    /// fill rgb (211,206,211), thin dark outline. GUESSED: the font (px_thin + px_thinoutline, the retail menu body
    /// font) - retail draw call not found. STILWATER_CASH120_PX / _Y tune size / line top (720p px).
    fn cash120_quads(&self, w: f32, h: f32, a: f32, out: &mut Vec<UiQuad>) {
        let s = (h / sr_ui::REFERENCE_HEIGHT).max(0.25);
        // world120b: tuned vs retail dt3_f_a_run1 (1080p glyph boxes: digits 24-25 px tall, pitch 20, right edge 1762,
        // bottom 302); 12300 at PX 24 gave digits 22 tall, pitch 17, right edge 1751 (font trailing bearing) -> 27 / x 1182 / y 179.
        let px = env_f32_120("STILWATER_CASH120_PX", 27.0) * s;
        let [place_x, y] = sr_ui::place([env_f32_120("STILWATER_CASH120_X", 1182.0), env_f32_120("STILWATER_CASH120_Y", 179.0)], w, h);
        if !self.cash120_dbg.is_empty() {
            // candidate fonts, one line each at the left (research view)
            for (k, (n, f)) in self.cash120_dbg.iter().enumerate() {
                let yy = (120.0 + 34.0 * k as f32) * s;
                sr_ui::text(out, f, &format!("$160.00 $448.80 {n}"), 40.0 * s, yy, px, [0.83, 0.81, 0.83, 1.0], Align::Left);
            }
        }
        if a <= 0.01 {
            return;
        }
        let Some(f) = self.hud.font_subtitle.as_ref().or(self.hud.font_big.as_ref()) else { return };
        let t = format!("${}.00", sr_ui::group_thousands(self.state.cash));
        let o = (1.0 * s).max(1.0);
        if let Some(ol) = &self.cash120_out {
            sr_ui::text(out, ol, &t, place_x, y, px, [0.0, 0.0, 0.0, 0.85 * a], Align::Right);
        } else {
            for (dx, dy) in [(-o, 0.0), (o, 0.0), (0.0, -o), (0.0, o), (o, o)] {
                sr_ui::text(out, f, &t, place_x + dx, y + dy, px, [0.0, 0.0, 0.0, 0.8 * a], Align::Right);
            }
        }
        sr_ui::text(out, f, &t, place_x, y, px, [0.83, 0.81, 0.83, a], Align::Right);
    }

    /// play122 #103 AMMO122: the ammo / count text beside the weapon disc in the retail style. Retail frames
    /// (bench_results dt3_f_a_run1 / g_on1_run2 / a_on1, 1080p) show the 'x1' there in a REGULAR-weight light font with a
    /// thin dark outline (like the cash), top-left at cluster centre + (47, ~+7) 720p px = user_interface.xtbl XBox2 HIN
    /// 'Respect Multiplier' (47, 2, scale .81) (VERIFIED); we drew it in the heavy px_hdg 22 px. Glyph height ~12 px
    /// (1080p 18 px / 1.5) -> px 20 (GUESSED, same font guess as cash120: px_thin + px_thinoutline). No retail frame
    /// with a firearm was found, so the 'mag/reserve' text uses the same slot + style (GUESSED; xtbl 'Ammo' part (0, 8,
    /// .87) may mean retail draws it inside the disc - not confirmed). STILWATER_AMMO122=0 = old.
    fn ammo122_quads(&self, t: &str, w: f32, h: f32, out: &mut Vec<UiQuad>) {
        let s = (h / sr_ui::REFERENCE_HEIGHT).max(0.25);
        let Some(f) = self.hud.font_subtitle.as_ref().or(self.hud.font_big.as_ref()) else { return };
        let [cx, cy] = sr_ui::place(sr_ui::layout::CLUSTER_CENTRE, w, h);
        let px = env_f32_120("STILWATER_AMMO122_PX", 20.0) * s;
        let (x, y) = (cx + 47.0 * s, cy + env_f32_120("STILWATER_AMMO122_Y", 2.0) * s);
        if let Some(ol) = &self.cash120_out {
            sr_ui::text(out, ol, t, x, y, px, [0.0, 0.0, 0.0, 0.85], Align::Left);
        } else {
            let o = (1.0 * s).max(1.0);
            for (dx, dy) in [(-o, 0.0), (o, 0.0), (0.0, -o), (0.0, o)] {
                sr_ui::text(out, f, t, x + dx, y + dy, px, [0.0, 0.0, 0.0, 0.8], Align::Left);
            }
        }
        sr_ui::text(out, f, t, x, y, px, [0.95, 0.94, 0.95, 1.0], Align::Left);
    }

    /// ui178 #103 AMMO178: the rounds of the weapon in hand, INSIDE the weapon disc. VERIFIED (exe sub_822DD428, user_interface.xtbl
    /// XBox2 HIN part 'Ammo' (0, 8) scale .87): centred, top at centre + 8, font px_thin over px_thinoutline, grey 200;
    /// "magazine/reserve", one sum for thrown weapons and the rocket launchers, nothing for melee and fists. The 'x1' beside the disc is
    /// the respect multiplier (sub_822DD948, part (47, 2) .81), not ammo.
    fn ammo178_quads(&self, w: f32, h: f32, out: &mut Vec<UiQuad>) {
        let Some(g) = self.game.as_ref().filter(|g| g.weapon_firearm125) else { return };
        let Some((name, mag, reserve, _)) = &g.weapon else { return };
        let Some(f) = self.hud.font_subtitle.as_ref().or(self.hud.font_big.as_ref()) else { return };
        let n = name.to_ascii_lowercase();
        let t = if g.thrown178 || n == "rpg_launcher" || n == "rpg_laser" { format!("{}", mag + reserve) } else { format!("{mag}/{reserve}") };
        let s = (h / sr_ui::REFERENCE_HEIGHT).max(0.25);
        let [cx, cy] = sr_ui::place(sr_ui::layout::CLUSTER_CENTRE, w, h);
        let px = f.font.height() as f32 * 0.87 * s;
        let y = cy + 8.0 * s;
        if let Some(ol) = &self.cash120_out { sr_ui::text(out, ol, &t, cx, y, ol.font.height() as f32 * 0.87 * s, [0.0, 0.0, 0.0, 1.0], Align::Center); }
        sr_ui::text(out, f, &t, cx, y, px, [0.784, 0.784, 0.784, 1.0], Align::Center);
    }

    /// ui178 (#44): user_interface.xtbl XBox2 'Drug Effects' (320, -285) from the centre: Buff Top (-33), Timer Top (4), Buff Bottom
    /// (45), Timer Bottom (80) with hud_sheet_08 drugtimer_empty / _fill (VERIFIED tables; the final exe never draws them). GUESSED: the
    /// item's own icon (the alcohol icon cell is empty), the fill runs out clockwise. Only with STILWATER_DRUGTIMER178=1.
    fn timers178(&self, t: &[Option<(String, f32)>; 2], w: f32, h: f32, out: &mut Vec<UiQuad>) {
        let s = (h / sr_ui::REFERENCE_HEIGHT).max(0.25);
        let [cx, cy] = sr_ui::place([960.0, 75.0], w, h);
        const EMPTY: Sprite = Sprite { texture: "hud_sheet_08.tga", px: [415, 392, 34, 34], atlas: [512, 512] };
        const FILL: Sprite = Sprite { texture: "hud_sheet_08.tga", px: [447, 392, 34, 34], atlas: [512, 512] };
        for (k, (bm, left)) in t.iter().enumerate().filter_map(|(k, x)| Some((k, x.as_ref()?))) {
            let (ix, tx) = ([-33.0, 45.0][k], [4.0, 80.0][k]);
            if let Some(i) = sr_ui::drug_icon(bm) { out.extend(self.hud.sprite_at(&i, cx + ix * s, cy, s * 0.75, [1.0; 4])); }
            out.push(UiQuad::sprite_centered(&EMPTY, cx + tx * s, cy, 34.0 * s, 34.0 * s, [1.0; 4]));
            let a = std::f32::consts::TAU * (1.0 - left);
            out.push(UiQuad::sprite_centered(&FILL, cx + tx * s, cy, 34.0 * s, 34.0 * s, [1.0; 4]).masked(sr_ui::UiMask::Arc { start: a, end: std::f32::consts::TAU }));
        }
    }

    pub fn toggle(&mut self, renderer: &mut Renderer) {
        self.visible = !self.visible;
        if !self.visible {
            renderer.clear_overlay();
        }
    }

    /// Fill the state from the frame and push the quads to the renderer.
    #[allow(clippy::too_many_arguments)]
    pub fn update(&mut self, renderer: &mut Renderer, world: &World, fps: f32, pos: Vec3, yaw_deg: f32, mode: &str, hour: f32) {
        if !self.visible {
            // hud107 (USER: pause menu stuck on screen with the HUD off): the overlay keeps the last quads it was
            // given (pause menu, cutscene letterbox) - a hidden HUD must clear it every frame, not leave them up.
            if crate::app::trainer184::open() { let (w, h) = renderer.size(); let mut q = Vec::new(); crate::app::trainer184::quads(&self.hud, w as f32, h as f32, &mut q); renderer.set_overlay(&q); return; } // trainer184: also with the HUD off
            if hud107_on() { renderer.clear_overlay(); }
            return;
        }
        let s = &mut self.state;
        s.fps = fps;
        s.position = pos.to_array();
        s.yaw_deg = yaw_deg;
        s.mode = mode.to_owned();
        s.hour = hour;
        s.chunk = chunk_at(world, pos);
        if let Some(g) = &self.game {
            s.health = g.health; // combat
            s.cash = g.cash;
            // hud16: cluster weapon + ammo, notoriety icons on the radar.
            s.police = g.police;
            s.gang = g.gang;
            s.gang_kind = if std::env::var("STILWATER_GANGICON142").map_or(true, |v| v.trim() != "0") { g.gang_kind142 } else { 0 }; // hud142 GANGICON142 (#221): was never set = LC cross always
            if let Some(k) = std::env::var("STILWATER_GANGICON142_QA").ok().and_then(|v| v.trim().parse::<u8>().ok()) { s.gang = 3; if std::env::var("STILWATER_GANGICON142").map_or(true, |v| v.trim() != "0") { s.gang_kind = k; } } // hud142 QA only: 3 icons of gang k
            s.police_fill = if crate::police::on33() { g.police_fill } else { 0.0 }; // police33
            s.gang_fill = if crate::police::on33() { g.gang_fill } else { 0.0 }; // police33
            if let Some(v) = std::env::var("STILWATER_NOTOCOL145_QA").ok().filter(|v| !v.trim().is_empty()) { // play145 QA only: "gang_fill,police_fill"
                let f: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                if f.len() == 2 { s.gang_fill = f[0]; s.police_fill = f[1]; s.police = 2; }
            }
            s.weapon = g.weapon.as_ref().map(|w| w.0.clone());
            s.wsel = g.wsel.clone(); // hud17: retail weapon radial
            s.wsel_alpha = g.wsel_open;
            s.witems = g.witems.clone(); // hud32
            s.drug168 = g.drug168.clone(); // wheel168
            let bars178 = crate::respect178::hud_text(); // act178: the text beside the disc = number of full respect bars (sub_822DD948), not a constant
            s.ammo_text = match &g.weapon {
                None if bars178.is_some() => bars178.unwrap_or_default(),
                Some((_, 0, 0, false)) if bars178.is_some() && !(g.weapon_firearm125 && ammo125_on()) => bars178.unwrap_or_default(),
                None => "x1".to_owned(),
                Some((_, _, _, true)) => "RELOAD".to_owned(),
                Some((_, 0, 0, _)) if !(g.weapon_firearm125 && ammo125_on()) => "x1".to_owned(), // loot125 #132: an EMPTY firearm showed 'x1' (= the fists text), now 0/0
                Some((_, mag, reserve, _)) => format!("{mag}/{reserve}"),
            };
        }
        if ammo178_on() { // ui178 #103: beside the disc = full respect bars (nothing at 0), the rounds are drawn inside the disc
            let n = crate::activity145::progress().bars();
            self.state.ammo_text = if n > 0 { format!("x{n}") } else { String::new() };
        }
        let s = &mut self.state;
        // hud16: retail shows the cash for ~4 s after it changes (and at start), then fades.
        if self.cash_seen != Some(s.cash) {
            self.cash_seen = Some(s.cash);
            self.cash_changed = std::time::Instant::now();
        }
        let t = self.cash_changed.elapsed().as_secs_f32();
        s.cash_alpha = if std::env::var("STILWATER_HUD_CASH").as_deref() == Ok("1") { 1.0 } else { (1.0 - (t - 4.0) / 0.5).clamp(0.0, 1.0) };
        // hud17: retail radar zoom: tight on foot (retail bl_* refs: ~65 m radius,
        // roads ~10% of the disc), wider in a car; eased in real time (fps-independent).
        let target = if mode == "DRIVE" { 125.0 } else { 65.0 };
        let k = 1.0 - (-2.5 / fps.max(1.0)).exp();
        let cur = &mut self.hud.config.map_view_m;
        *cur += (target - *cur) * if (*cur - target).abs() > 200.0 { 1.0 } else { k };
        // hud18: radar blips = static icons, then moving dots on top.
        s.blips.clear();
        s.blips.extend(self.pois.iter().cloned());
        s.blips.extend(crate::radar_pois::next_missions(&self.mission_starts, &self.missions_done));
        s.blips.extend(self.dots.iter().cloned());
        s.followers = self.followers.clone(); // homie30
        s.follower_max = crate::recruit167::hud_max(s.followers.len()); // recruit167: + empty slots
        let (w, h) = renderer.size();
        // shop30: the retail store screen replaces the HUD (radar, health, objective)
        let store = self.game.as_ref().is_some_and(|g| g.shop.as_ref().is_some_and(|v| v.store.is_some()));
        let cash_a120 = self.state.cash_alpha;
        if cash120_on() { self.state.cash_alpha = 0.0; } // world120: cash drawn below in the retail style
        let ammo122 = if ammo122_on() { std::mem::take(&mut self.state.ammo_text) } else { String::new() }; // play122 #103
        let bare172 = crate::app::hoop172_bare(); // hoop172: basketball game = scorebug only (no radar / health / weapon / crosshair / cash)
        let mut quads = if store || bare172 { Vec::new() } else { self.hud.build(&self.state, w, h) };
        self.state.cash_alpha = cash_a120;
        if !ammo122.is_empty() && !store && !bare172 { // hoop172
            self.ammo122_quads(&ammo122, w as f32, h as f32, &mut quads);
        }
        if ammo122_on() { self.state.ammo_text = ammo122; }
        if ammo178_on() && !store && !bare172 { self.ammo178_quads(w as f32, h as f32, &mut quads); } // ui178 #103
        if cash120_on() && !store && !bare172 { // hoop172
            self.cash120_quads(w as f32, h as f32, cash_a120, &mut quads);
        }
        if crate::item168::timer178_on() && !store && !bare172 && let Some(g) = &self.game { // ui178: the cut retail timer bars, testing only
            self.timers178(&g.timers178, w as f32, h as f32, &mut quads);
        }
        if let Some(g) = self.game.as_ref().filter(|_| !bare172) { // hoop172
            game_quads(&self.hud, g, w, h, mode_on_foot55(&self.state.mode), &mut quads); // combat; feedback55: on-foot flag for XHAIR55
        }
        crate::death33::quads_under(w, h, &mut quads); // death33: fade to black
        if let Some(m) = self.mission.as_ref().filter(|_| !store) {
            crate::mission::hud::quads(&self.hud, &self.state, m, w, h, &mut quads); // lc01
        }
        if !store { crate::app::sr1_phone114::hud_quads(&self.hud, w as f32, h as f32, &mut quads); } // fix117 PHONE117
        if !store { crate::voice167::hud_quads(&self.hud, w as f32, h as f32, &mut quads); } // voice167 #304: mission line subtitles
        crate::death33::quads_over(&self.hud, w, h, &mut quads); // death33: YOU'RE SMOKED!
        if let (Some((t, a)), Some(f)) = (crate::sfx::radio_hud33(), self.hud.font_big.as_ref()) { // audio33: radio station name, top centre (GUESSED placement/size)
            let (wf, hf) = (w as f32, h as f32);
            let px = 30.0 * hf / 720.0;
            let y = hf * 0.08;
            let o = (px * 0.07).max(1.0);
            for (dx, dy) in [(-o, 0.0), (o, 0.0), (0.0, -o), (0.0, o), (o, o)] { sr_ui::text(&mut quads, f, &t, wf * 0.5 + dx, y + dy, px, [0.0, 0.0, 0.0, 0.6 * a], Align::Center); }
            sr_ui::text(&mut quads, f, &t, wf * 0.5, y, px, [1.0, 1.0, 1.0, a], Align::Center);
        }
        if let Some(f) = self.hud.font_debug.as_ref().or(self.hud.font_big.as_ref()) { crate::fps70::draw(&mut quads, f, w as f32, h as f32, 0); } // fix176: short notes (bug report saved) in SR1 too
        if crate::replay170::hud_on() { crate::replay170::rec_quads(&self.hud, w, h, &mut quads); } // dir170 (#309): REC marker / clip saved note
        crate::app::trainer184::quads(&self.hud, w as f32, h as f32, &mut quads); // trainer184
        if crate::director::on() { crate::director::quads(&self.hud, w, h, &mut quads); } // dev144: director overlay (#147)
        renderer.set_overlay(&quads);
    }
}

/// hud16: research dump of the interface PEGs (names containing "interface" or "hud").
fn dump_interface_pegs(assets: &Assets) {
    let dir = std::path::Path::new("out/hudpeg");
    let _ = std::fs::create_dir_all(dir);
    for name in assets.names() {
        let l = name.to_ascii_lowercase();
        if !l.ends_with(".peg_xbox2") || !(l.contains("interface") || l.contains("hud") || l.contains("wpn") || l.contains("weapon")) {
            continue;
        }
        let Some(data) = assets.peg(&name) else { continue };
        let Ok(entries) = sr_formats::peg::entries(&data) else { continue };
        for e in &entries {
            match sr_formats::peg::decode(&data, e) {
                Ok(t) => {
                    let out = dir.join(format!("{}__{}.png", l.trim_end_matches(".peg_xbox2"), e.name.to_ascii_lowercase()));
                    let r = sr_render::save_png(&out, t.width as u32, t.height as u32, &t.rgba);
                    log::info!("hud16 dump {} {}x{} fmt {:#x} -> {:?} {:?}", e.name, t.width, t.height, e.format, out, r.err());
                }
                Err(err) => log::warn!("hud16 dump {} {}: {err}", name, e.name),
            }
        }
    }
}

fn load_font(assets: &Assets, renderer: &mut Renderer, hud: &mut Hud, name: &str) -> Option<FontAtlas> {
    let data = assets.read(name).map_err(|e| log::warn!("hud: font {name}: {e}")).ok()?;
    let font = sr_font::Font::parse(&data).map_err(|e| log::warn!("hud: font {name}: {e}")).ok()?;
    let Some(tex) = assets.texture(&font.bitmap_name, &[font.peg_entry_name()]) else {
        log::warn!("hud: atlas {} of {name} not found", font.bitmap_name);
        return None;
    };
    renderer.upload_overlay_texture(&tex);
    hud.add_texture(&tex.name);
    Some(FontAtlas::new(font, tex.width, tex.height))
}

/// Name of the chunk whose streaming rectangle contains `pos` (the one whose
/// centre is nearest when rectangles overlap), else the nearest loaded bounds.
fn chunk_at(world: &World, pos: Vec3) -> Option<String> {
    let mut best: Option<(f32, &str)> = None;
    for s in &world.slots {
        let Some((lo, hi)) = s.rect.or(s.bounds) else { continue };
        if pos.x < lo.x || pos.x > hi.x || pos.z < lo.z || pos.z > hi.z {
            continue;
        }
        let c = (lo + hi) * 0.5;
        let d = (pos.x - c.x).hypot(pos.z - c.z);
        if best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, &s.name));
        }
    }
    best.map(|(_, n)| n.trim_end_matches(".bbchunk_xbox2").to_owned())
}

// ---------------------------------------------------------------- combat

/// Weapon icons and reticles in interface-backend.peg (verified by decoding;
/// rectangles measured as connected components of the alpha channel).
const SHEET_RETICLES: &str = "hud_sheet_04.tga";
/// Bracket reticle (white, and red variant below it).
const RETICLE: Sprite = Sprite { texture: SHEET_RETICLES, px: [453, 3, 38, 41], atlas: [512, 128] };
const RETICLE_RED: Sprite = Sprite { texture: SHEET_RETICLES, px: [453, 51, 38, 41], atlas: [512, 128] };

/// feedback55: XHAIR55 reticles of hud_sheet_04 (retail sprites; rects measured from the decoded sheet
/// out/hud16_peg_hud_sheet_04.jpg, +2 px margin): (white, red when on target).
const fn xs(x: u16, y: u16, w: u16, h: u16) -> Sprite { Sprite { texture: SHEET_RETICLES, px: [x, y, w, h], atlas: [512, 128] } }
const XHAIR55: [(Sprite, Sprite); 5] = [
    (xs(262, 6, 36, 36), xs(262, 54, 36, 36)),  // 0 small ring + dot
    (xs(307, 3, 42, 42), xs(307, 51, 42, 42)),  // 1 ring with ticks + dot
    (xs(355, 3, 42, 42), xs(355, 51, 42, 42)),  // 2 wide ring
    (xs(406, 6, 36, 36), xs(406, 54, 36, 36)),  // 3 four-tick cross
    (RETICLE, RETICLE_RED),                     // 4 corner brackets + dot
];

/// feedback55: STILWATER_XHAIR55=0 = old (bracket reticle only while aiming).
fn xhair55_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_XHAIR55").map_or(true, |v| v.trim() != "0"))
}

fn mode_on_foot55(mode: &str) -> bool { mode != "DRIVE" }

/// feedback55: reticle per weapon from its retail weapons.xtbl Weapon_Class (pistol / smg / rifle / shotgun /
/// launcher; thrown + melee + props have none). Class -> sprite mapping GUESSED (no retail table found).
fn xhair55_kind(name: &str) -> Option<usize> {
    let n = name.to_ascii_lowercase();
    xhair55_class(&n).or_else(|| n.strip_suffix('l').and_then(xhair55_class)) // left-hand variants (glockL, ak47L, ...)
}

/// play122 #100 XHAIR122: hud_sheet_04 names (bitmap_sheets.xtbl, VERIFIED) reticule_a..e (+ _1 = red, reticule_sniper_*
/// separate) and the exe's weapon-class string table (thrown launcher rifle shotgun smg pistol unarmed, stored reversed
/// like the WPNCAT_* table -> enum unarmed, pistol, smg, shotgun, rifle, launcher, thrown) give a = pistol (small CIRCLE +
/// dot, the USER's retail circle), b = smg, c = shotgun, d = rifle, e = launcher. Index = class - 1 is GUESSED (the HUD draw
/// code was not traced). STILWATER_XHAIR122=0 = old s55 mapping (pistols/SMGs = corner brackets).
fn xhair122_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_XHAIR122").map_or(true, |v| v.trim() != "0"))
}

fn xhair55_class(n: &str) -> Option<usize> {
    if xhair122_on() { // play122
        return Some(match n {
            "glock" | "beretta" | "desert eagle" | "desert_eagle" | "desert_eagle_gold" | "magnum" | "tanya_pistol" => 0, // pistol -> reticule_a
            "mac10" | "tec9" | "tec9b" => 1,                                               // smg -> reticule_b
            "pump_action_shotgun" | "spas12" | "spas12b" | "twelve_gauge" | "pimpcane" => 2, // shotgun -> reticule_c
            "ak47" | "m16" | "sniper_rifle" => 3,                                          // rifle -> reticule_d
            "rpg_laser" | "rpg_launcher" => 4,                                             // launcher -> reticule_e
            _ => return None,
        });
    }
    Some(match n {
        "sniper_rifle" => 0,
        "ak47" | "m16" => 1,
        "pump_action_shotgun" | "spas12" | "spas12b" | "twelve_gauge" => 2,
        "rpg_laser" | "rpg_launcher" => 3,
        "glock" | "beretta" | "desert eagle" | "desert_eagle" | "desert_eagle_gold" | "magnum" | "tanya_pistol" | "mac10" | "tec9" | "tec9b" => 4,
        _ => return None,
    })
}

/// Icon of a weapon in hud_sheet_02 (hud16: retail cell table in sr_ui).
#[allow(dead_code)]
fn weapon_icon(name: &str) -> Option<Sprite> {
    sr_ui::weapon_icon(name)
}

/// Notoriety stars (top right, under the clock), weapon + ammo (under
/// them), reticle (screen centre) while aiming. Layout is ours.
fn game_quads(hud: &Hud, g: &crate::combat::GameHud, w: u32, h: u32, on_foot: bool, out: &mut Vec<UiQuad>) {
    let (w, h) = (w as f32, h as f32);
    let s = (h / sr_ui::REFERENCE_HEIGHT).max(0.25);
    let margin = hud.config.margin * s;
    let has = |t: &str| hud.has_texture(t);
    // hud16: stars, weapon icon and ammo moved to sr_ui::Hud (retail radar slots + top-right cluster).
    let _ = margin;
    // play2: weapon slot strip (bottom centre) after a switch / new weapon.
    if !g.slots.is_empty() && g.wsel.is_empty() { // hud17: radial replaces the strip
        let n = g.slots.len() as f32;
        let (cw, ch) = (120.0 * s, 44.0 * s);
        let x0 = w * 0.5 - cw * n * 0.5;
        let y = h - margin - ch - 60.0 * s;
        for (i, (label, weapon, sel)) in g.slots.iter().enumerate() {
            let x = x0 + cw * i as f32;
            let bg = if *sel { [0.85, 0.65, 0.15, 0.85] } else { [0.0, 0.0, 0.0, 0.55] };
            out.push(UiQuad::solid(x + 2.0 * s, y, cw - 4.0 * s, ch, bg));
            if let Some(f) = &hud.font_big {
                sr_ui::text(out, f, label, x + 6.0 * s, y + 3.0 * s, 14.0 * s, [0.8, 0.8, 0.8, 1.0], Align::Left);
                sr_ui::text(out, f, weapon, x + 6.0 * s, y + 21.0 * s, 15.0 * s, [1.0; 4], Align::Left);
            }
        }
    }
    // play2: store / crib menu (left) and its prompt line (bottom centre).
    if let Some(v) = &g.shop {
        shop_quads(hud, v, w, h, s, out);
    }
    // feedback55: XHAIR55 - per-weapon retail reticle, shown whenever a firearm is out on foot.
    if xhair55_on() {
        if on_foot {
            if let Some(i) = g.weapon.as_ref().and_then(|w| xhair55_kind(&w.0)) {
                let (white, red) = XHAIR55[i];
                let ry134 = h * 0.5 * (1.0 - crate::combat::reticle_up134()); // aim134: retail reticle above centre (0 = centre when off)
                let sp = if g.on_target { red } else { white };
                let size = 36.0 * s * sp.px[2] as f32 / 38.0;
                if has(sp.texture) {
                    out.push(UiQuad::sprite_centered(&sp, w * 0.5, ry134, size, size * sp.px[3] as f32 / sp.px[2] as f32, [1.0, 1.0, 1.0, if g.aiming { 0.95 } else { 0.8 }]));
                } else {
                    out.push(UiQuad::solid(w * 0.5 - 2.0, ry134 - 2.0, 4.0, 4.0, [1.0, 1.0, 1.0, 0.9]));
                }
            }
        }
        return;
    }
    // Reticle.
    if g.aiming {
        let sp = if g.on_target { RETICLE_RED } else { RETICLE };
        let size = 36.0 * s;
        if has(sp.texture) {
            out.push(UiQuad::sprite_centered(&sp, w * 0.5, h * 0.5, size, size * 41.0 / 38.0, [1.0, 1.0, 1.0, 0.9]));
        } else {
            out.push(UiQuad::solid(w * 0.5 - 2.0, h * 0.5 - 2.0, 4.0, 4.0, [1.0, 1.0, 1.0, 0.9]));
        }
    }
}

/// play2: store menu panel (layout ours, GUESSED vs the retail store screens).
fn shop_quads(hud: &Hud, v: &crate::shops::ShopView, w: f32, h: f32, s: f32, out: &mut Vec<UiQuad>) {
    if let Some(st) = &v.store {
        if let Some(q) = crate::shops::surgeon143::quads(hud.font_big.as_ref(), w, h) { out.extend(q); return; } // cam143: surgeon pages
        crate::store_ui::quads(hud, st, w, h, out); // shop30: retail store screen
        return;
    }
    let Some(f) = &hud.font_big else { return };
    if !v.lines.is_empty() {
        let (x, mut y, pw) = (60.0 * s, 140.0 * s, 460.0 * s);
        let row = 30.0 * s;
        let ph = row * (v.lines.len() as f32 + 2.6);
        out.push(UiQuad::solid(x, y, pw, ph, [0.0, 0.0, 0.0, 0.7]));
        sr_ui::text(out, f, &v.title, x + 14.0 * s, y + 8.0 * s, 24.0 * s, [1.0, 0.85, 0.25, 1.0], Align::Left);
        y += row * 1.4;
        for (t, p, sel) in &v.lines {
            if *sel {
                out.push(UiQuad::solid(x + 6.0 * s, y - 2.0 * s, pw - 12.0 * s, row - 2.0 * s, [0.55, 0.15, 0.75, 0.85]));
            }
            sr_ui::text(out, f, t, x + 16.0 * s, y + 3.0 * s, 18.0 * s, [1.0; 4], Align::Left);
            sr_ui::text(out, f, p, x + pw - 16.0 * s, y + 3.0 * s, 18.0 * s, [0.6, 1.0, 0.6, 1.0], Align::Right);
            y += row;
        }
        sr_ui::text(out, f, &v.footer, x + 14.0 * s, y + 6.0 * s, 14.0 * s, [0.8, 0.8, 0.8, 1.0], Align::Left);
    }
    if crate::mission::hud::hud33_on() && v.prompt.is_some() {
        crate::mission::hud::prompt33(out, hud, v.prompt.as_deref().unwrap_or(""), w, h); // hud33: retail help-style prompt
    } else if let Some(p) = v.prompt.as_ref().filter(|p| p.contains('{')) {
        // pad27: "{Interact} Gun store" -> button glyph of the current device + text
        let (px, gh) = (20.0 * s, 28.0 * s);
        let cap = px * 0.68;
        let yc = h - 170.0 * s + px * 0.56;
        let x = w * 0.5 - crate::input_device::rich_w(f, p, gh, cap) * 0.5;
        if let Some(o) = &hud.font_big_outline {
            crate::input_device::draw_rich(out, o, p, x, yc, gh, cap, [0.0, 0.0, 0.0, 1.0]);
        }
        crate::input_device::draw_rich(out, f, p, x, yc, gh, cap, [1.0; 4]);
    } else if let Some(p) = &v.prompt {
        let px = 20.0 * s;
        let y = h - 170.0 * s;
        let x = w * 0.5 - p.len() as f32 * px * 0.25;
        if let Some(o) = &hud.font_big_outline {
            sr_ui::text(out, o, p, x, y, px, [0.0, 0.0, 0.0, 1.0], Align::Left);
        }
        sr_ui::text(out, f, p, x, y, px, [1.0; 4], Align::Left);
    }
}

// ---------------------------------------------------------------- hud18 radar blips

/// hud18: radar icon for a store / crib `$Trigger action` (retail hud_sheet_03 cells).
pub fn site_icon(kind: &crate::shops::SiteKind) -> Option<&'static str> {
    use crate::shops::SiteKind;
    Some(match kind {
        SiteKind::Guns => "map_store_gun",
        SiteKind::Food => "map_store_food",
        SiteKind::Crib => "map_other_crib",
        SiteKind::Other(a) => match a.as_str() {
            "clothing store" => "map_store_clothing_mid",
            "liquor store" => "map_store_liqour",
            "jewelry store" => "map_store_jewelry",
            "tattoo parlor" => "map_store_tattoo",
            "hair salon" => "map_store_hairsalon",
            "plastic surgeon" => "map_store_surgeon",
            "music store" => "map_store_music",
            "car mechanic" => "map_store_mechanic",
            "car dealer" | "car dealership" => "map_store_cardealer_low",
            "movie store" | "video store" => "map_store_movie",
            "forgive and forget" => "map_store_forgive",
            _ => return None, // crib clothing / crib weapons: inside the crib
        },
    })
}

/// hud18: retail radar range for static icons (GUESSED: retail pins nearby
/// store / activity icons to the ring edge, far ones are not shown).
pub const POI_RANGE_M: f32 = 300.0;
/// hud18: icon size vs 1:1 at 720p (retail bl_28: a 38 px store icon ~0.22 x the disc diameter).
pub const POI_SCALE: f32 = 0.8; // s27: user "icons on minimap too small": 38 px cell -> 30 px at 720p = 0.21 x the 144 px disc (retail u07 ~0.18-0.22; was 0.5 = 0.13)

/// hud18: radar icons for the loaded stores / cribs (one per site; sites closer
/// than 15 m with the same icon are merged, e.g. a store's two door triggers).
pub fn site_blips(sites: &[crate::shops::Site]) -> Vec<sr_ui::RadarBlip> {
    let mut out: Vec<sr_ui::RadarBlip> = Vec::new();
    for site in sites {
        let Some(name) = site_icon(&site.kind) else { continue };
        let Some(sprite) = sr_ui::map_icon(name) else { continue };
        let (x, z) = (site.centre.x, site.centre.z);
        if out.iter().any(|b| b.sprite == sprite && (b.x - x).hypot(b.z - z) < 15.0) {
            continue;
        }
        // hud18: only the crib is pinned to the ring; stores show only while on the disc.
        // radar19: no ring pinning for cribs either: 21 crib sites (all of them, owned or not) were
        // pinned around the ring edge 300 m out and read as icons in the wrong place.
        out.push(sr_ui::RadarBlip { x, z, sprite, scale: POI_SCALE, range: POI_RANGE_M, clamp: false, colour: [1.0; 4] });
    }
    out
}

/// hud18: a moving radar dot (retail map_other_blip_human red = hostile,
/// map_other_blip_vehicle blue = police); shown only while on the disc.
pub fn dot(p: Vec3, icon: &str) -> Option<sr_ui::RadarBlip> {
    let sprite = sr_ui::map_icon(icon)?;
    Some(sr_ui::RadarBlip { x: p.x, z: p.z, sprite, scale: 1.0, range: 1000.0, clamp: false, colour: [1.0; 4] })
}

/// hud107: STILWATER_HUD107=0 = old (hidden HUD leaves the last overlay on screen; H is undone by the Options HUD row).
pub fn hud107_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_HUD107").as_deref() != Ok("0"))
}
