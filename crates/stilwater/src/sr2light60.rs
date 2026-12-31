// SPDX-License-Identifier: Apache-2.0
//! sr2light60: SR2 character lighting like retail (user "lighting feels off": flat over-bright skin, pink floor pool
//! in the creator). STILWATER_SR2LIGHT60=0 = old.
//! - materials: retail normal-map strength + Blinn specular per SR2 shader family (PS constants, see `material`).
//! - cutscenes: the light set honours LightLevel / LightCharacter, the per-shot LightsEnabled list, the per-shot
//!   per-character LightsEnabled list and the scene CharacterExclusions (TSSP01-01.xtbl TODs/Lights), linear
//!   attenuation start..end, and Char_Ambient_Color (Lightset Ambient_Grid) on characters instead of the TOD ambient.
//! - creator: Player-Creation-Lightset lights are character-only (retail LightLevel=0) -> no floor pool.
use glam::{Quat, Vec3};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

/// Master switch (default ON once verified).
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SR2LIGHT60").map_or(true, |v| v.trim() != "0"))
}

fn env_f32(name: &str, d: f32) -> f32 {
    std::env::var(name).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(d)
}

/// Retail PS constants of an SR2 character material -> (EntityDraw::light60, light60c).
/// consts_b index = (cN - 24) * 4 (VERIFIED register order, sr2look58).
/// - sr2-skin1 (skin1_mc.txt ps#2): c25 = (pigment k, spec map lerp, power, alpha), c26 = spec colour, c27.x = normal k.
/// - bb-simple1 (Carlos body, accessories): same layout GUESSED (consts 0,1,40,0.2 / 1,1,1 / 1 fit).
/// - bb-cloth2 (cloth2_ms.txt ps#1): c30 = spec colour, c31 = (power, alpha, normal k).
/// - sr2-hair2/3 (hair2_ms.txt ps#1): c34 = spec colour, c35 = (power, alpha, normal k); retail spec is Kajiya
///   anisotropic, ours Blinn (GUESSED stand-in).
/// Other families on a character: receiver only (no spec, full normal map) GUESSED.
pub fn material(fam: &str, cb: &[f32]) -> ([f32; 4], [f32; 4]) {
    let g = |i: usize| cb.get(i).copied().filter(|v| v.is_finite()).unwrap_or(0.0);
    let col = |i: usize| [g(i).clamp(0.0, 4.0), g(i + 1).clamp(0.0, 4.0), g(i + 2).clamp(0.0, 4.0)];
    let ka = env_f32("STILWATER_SR2LIGHT60_SPEC", 1.0);
    match fam {
        "sr2-skin1" | "bb-simple1" if cb.len() >= 13 => {
            let c = col(8);
            ([g(6).clamp(1.0, 256.0), (g(7) * ka).clamp(0.0, 2.0), g(12).clamp(0.0, 2.0), 1.0], [c[0], c[1], c[2], g(5).clamp(0.0, 1.0)])
        }
        "bb-cloth2" if cb.len() >= 31 => {
            let c = col(24);
            ([g(28).clamp(1.0, 256.0), (g(29) * ka).clamp(0.0, 2.0), g(30).clamp(0.0, 2.0), 2.0], [c[0], c[1], c[2], 0.0])
        }
        "sr2-hair2" | "sr2-hair3" if cb.len() >= 47 => {
            let c = col(40);
            ([g(44).clamp(1.0, 256.0), (g(45) * ka).clamp(0.0, 2.0), g(46).clamp(0.0, 2.0), 3.0], [c[0], c[1], c[2], 0.0])
        }
        _ => ([1.0, 0.0, 1.0, 2.0], [0.0; 4]),
    }
}

/// Per-cutscene light masks from `<NAME>.xtbl` (TODs/TOD/Lights, Shots/Shot/TODs, Characters) + `<NAME>-Lightset.xtbl`
/// Ambient_Grid.
#[derive(Debug, Default)]
pub(crate) struct CsMasks {
    /// TOD light list order (= LightsEnabled index order), lower-case names.
    pub names: Vec<String>,
    /// CharacterExclusions per light (true = actor slot excluded), Characters order.
    pub excl: Vec<Vec<bool>>,
    /// per shot: shot LightsEnabled (None = all) and per actor slot LightsEnabled (None = all).
    pub shots: Vec<(Option<Vec<bool>>, Vec<Option<Vec<bool>>>)>,
    pub chars: Vec<String>,
    /// Char_Ambient_Color / Level_Ambient_Color per slate (lower-case), first grid as fallback.
    pub char_amb: Vec<(String, [f32; 3])>,
    /// light83: every <TOD> of the xtbl (retail TSSP01-02 has 4 by game time), its lights/exclusions/per-shot masks.
    pub tods83: Vec<Tod83>,
    /// light83: every <LightSet> of the Lightset xtbl (one per TOD) with its own lights + Ambient_Grid.
    pub sets83: Vec<Set83>,
    /// light83: xtbl <Navpoints> Pos per slate (lower-case), scene coords (cutcam82: TSSP01-02 slate = (0,-1.498,0)).
    pub navs83: HashMap<String, (Vec3, f32)>, // (Pos, FiddleOrient deg)
}

/// light83: one xtbl <TOD> (StartTime..EndTime = game HHMM).
#[derive(Debug, Default, Clone)]
pub(crate) struct Tod83 {
    pub name: String,
    pub start: u32,
    pub end: u32,
    pub names: Vec<String>,
    pub excl: Vec<Vec<bool>>,
    pub shots: Vec<(Option<Vec<bool>>, Vec<Option<Vec<bool>>>)>,
}

/// light83: one Lightset <LightSet> (StartTime..EndTime = game HHMM).
#[derive(Debug, Default, Clone)]
pub(crate) struct Set83 {
    pub name: String,
    pub start: u32,
    pub end: u32,
    pub lights: Vec<crate::sr2_cutscene::CsLight>,
    /// (slate lower-case, Char_Ambient_Color)
    pub char_amb: Vec<(String, [f32; 3])>,
    /// light86e: (slate lower-case, Level_Ambient_Color) - the level ambient while the cutscene plays.
    pub lvl_amb: Vec<(String, [f32; 3])>,
}

/// light83: STILWATER_LIGHT83=0 = old sr2light60 frame (all LightSets' lights at once = 4x in TSSP01-02). Default ON.
pub fn light83_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_LIGHT83").map_or(true, |v| v.trim() != "0"))
}

fn v3g(s: &str) -> Vec3 { let a = v3(s); Vec3::new(a[0], a[1], a[2]) }

/// light83: Lightset <Light> element -> CsLight (same fields as sr2_cutscene::parse_lightset).
fn light83(e: &sr_formats::sr2_tables::XElem) -> crate::sr2_cutscene::CsLight {
    let at: Vec<f32> = e.get("Attenuation").unwrap_or("").split_whitespace().filter_map(|x| x.parse().ok()).collect();
    crate::sr2_cutscene::CsLight {
        name: e.get("Name").unwrap_or("").trim().into(),
        slate: e.get("Slate_Name").unwrap_or("").trim().into(),
        pos: e.get("Position").map_or(Vec3::ZERO, v3g),
        color: e.get("Color").map_or(Vec3::ONE, v3g),
        mult: e.f32("Multiplier").unwrap_or(1.0),
        atten: (at.first().copied().unwrap_or(0.0), at.get(1).copied().unwrap_or(3.0)),
        level: e.i32("LightLevel").unwrap_or(1) != 0,
        character: e.i32("LightCharacter").unwrap_or(1) != 0,
    }
}

fn bools(s: &str) -> Vec<bool> { s.split_whitespace().map(|x| x != "0").collect() }
fn v3(s: &str) -> [f32; 3] {
    let f: Vec<f32> = s.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    [f.first().copied().unwrap_or(0.0), f.get(1).copied().unwrap_or(0.0), f.get(2).copied().unwrap_or(0.0)]
}

pub(crate) fn parse_masks(xtbl: &[u8], lightset: Option<&[u8]>) -> Option<CsMasks> {
    let root = sr_formats::sr2_tables::parse_xml(xtbl).ok()?;
    let cs = root.at("Table/Cutscene").or_else(|| root.at("Cutscene"))?;
    let mut m = CsMasks::default();
    if let Some(c) = cs.child("Characters") {
        m.chars = c.children_named("Character").map(|e| e.get("Name").unwrap_or("").to_ascii_lowercase()).collect();
    }
    if let Some(l) = cs.at("TODs/TOD/Lights") {
        for e in &l.children {
            if e.name.eq_ignore_ascii_case("Light") { m.names.push(e.text().trim().to_ascii_lowercase()); m.excl.push(Vec::new()); }
            else if e.name.eq_ignore_ascii_case("CharacterExclusions") && let Some(x) = m.excl.last_mut() { *x = bools(e.text()); }
        }
    }
    if let Some(sh) = cs.child("Shots") {
        for s in sh.children_named("Shot") {
            let shot_le = s.get("TODs/TOD/LightsEnabled").map(bools);
            let mut per = vec![None; m.chars.len()];
            if let Some(cc) = s.child("Characters") {
                for c in cc.children_named("Character") {
                    let n = c.get("Name").unwrap_or("").to_ascii_lowercase();
                    if let Some(i) = m.chars.iter().position(|x| *x == n) { per[i] = c.get("TODs/TOD/LightsEnabled").map(bools); }
                }
            }
            m.shots.push((shot_le, per));
        }
    }
    // light83: all TODs (each shot / character carries one TODs/TOD per xtbl TOD, same order).
    if let Some(tt) = cs.child("TODs") {
        for (ti, t) in tt.children_named("TOD").enumerate() {
            let mut d = Tod83 { name: t.get("Name").unwrap_or("").trim().to_ascii_lowercase(), start: t.i32("StartTime").unwrap_or(0).max(0) as u32, end: t.i32("EndTime").unwrap_or(2359).max(0) as u32, ..Default::default() };
            if let Some(l) = t.child("Lights") {
                for e in &l.children {
                    if e.name.eq_ignore_ascii_case("Light") { d.names.push(e.text().trim().to_ascii_lowercase()); d.excl.push(Vec::new()); }
                    else if e.name.eq_ignore_ascii_case("CharacterExclusions") && let Some(x) = d.excl.last_mut() { *x = bools(e.text()); }
                }
            }
            if let Some(sh) = cs.child("Shots") {
                for s in sh.children_named("Shot") {
                    let shot_le = s.child("TODs").and_then(|x| x.children_named("TOD").nth(ti)).and_then(|x| x.get("LightsEnabled")).map(bools);
                    let mut per = vec![None; m.chars.len()];
                    if let Some(cc) = s.child("Characters") {
                        for c in cc.children_named("Character") {
                            let n = c.get("Name").unwrap_or("").to_ascii_lowercase();
                            if let Some(i) = m.chars.iter().position(|x| *x == n) { per[i] = c.child("TODs").and_then(|x| x.children_named("TOD").nth(ti)).and_then(|x| x.get("LightsEnabled")).map(bools); }
                        }
                    }
                    d.shots.push((shot_le, per));
                }
            }
            m.tods83.push(d);
        }
    }
    if let Some(nn) = cs.child("Navpoints") {
        for n in nn.children_named("Navpoint") {
            let v = Vec3::new(n.f32("Pos/X").unwrap_or(0.0), n.f32("Pos/Y").unwrap_or(0.0), n.f32("Pos/Z").unwrap_or(0.0));
            let fid = n.f32("FiddleOrient").filter(|f| f.is_finite()).unwrap_or(0.0);
            if let Some(nm) = n.get("Name") && v.is_finite() { m.navs83.insert(nm.trim().to_ascii_lowercase(), (v, fid)); }
        }
    }
    if let Some(ls) = lightset.and_then(|d| sr_formats::sr2_tables::parse_xml(d).ok()) {
        ls.walk(&mut |e, _| {
            if !e.name.eq_ignore_ascii_case("LightSet") { return; }
            let mut d = Set83 { name: e.get("Name").unwrap_or("").trim().to_ascii_lowercase(), start: e.i32("StartTime").unwrap_or(0).max(0) as u32, end: e.i32("EndTime").unwrap_or(2359).max(0) as u32, ..Default::default() };
            if let Some(l) = e.child("Lights") { d.lights = l.children_named("Light").filter(|x| x.child("Position").is_some()).map(light83).collect(); }
            e.walk(&mut |a, _| {
                if a.name.eq_ignore_ascii_case("Ambient_Grid") && let Some(c) = a.get("Char_Ambient_Color") { d.char_amb.push((a.get("Slate_Name").unwrap_or("").trim().to_ascii_lowercase(), v3(c))); }
                if a.name.eq_ignore_ascii_case("Ambient_Grid") && let Some(c) = a.get("Level_Ambient_Color") { d.lvl_amb.push((a.get("Slate_Name").unwrap_or("").trim().to_ascii_lowercase(), v3(c))); } // light86e
            });
            m.sets83.push(d);
        });
    }
    if let Some(ls) = lightset.and_then(|d| sr_formats::sr2_tables::parse_xml(d).ok()) {
        ls.walk(&mut |e, _| {
            if e.name.eq_ignore_ascii_case("Ambient_Grid") && let Some(c) = e.get("Char_Ambient_Color") {
                m.char_amb.push((e.get("Slate_Name").unwrap_or("").to_ascii_lowercase(), v3(c)));
            }
        });
    }
    Some(m)
}

type Cache = Mutex<HashMap<String, Option<Arc<CsMasks>>>>;
fn cache() -> &'static Cache { static C: OnceLock<Cache> = OnceLock::new(); C.get_or_init(|| Mutex::new(HashMap::new())) }

/// Masks of a cutscene (loaded once on a thread; None while loading / missing).
pub(crate) fn masks(name: &str) -> Option<Arc<CsMasks>> {
    let key = name.to_ascii_lowercase();
    let mut c = cache().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(v) = c.get(&key) { return v.clone(); }
    c.insert(key.clone(), None);
    std::thread::spawn(move || {
        let inst = sr_formats::sr2_tables::Sr2Install::find_default();
        let up = key.to_ascii_uppercase();
        let m = inst.as_ref().and_then(|i| {
            let x = i.read(&format!("{up}.xtbl")).or_else(|| i.read(&format!("{key}.xtbl")))?;
            // light86e: + retail <SceneLightset> (TSSP-INTRO2 -> TSSP-Intro-02-lightset.xtbl, intro86e helper); =0 old name only
            let l = if on86() { crate::sr2_cutscene::read_lightset86(i, &up, &x) } else { i.read(&format!("{up}-Lightset.xtbl")) };
            parse_masks(&x, l.as_deref())
        });
        match &m {
            Some(m) => {
                log::info!("sr2light60: {key}: {} TOD lights, {} shots, chars {:?}, char ambient {:?}", m.names.len(), m.shots.len(), m.chars, m.char_amb);
                log::info!("light83: {key}: TODs {:?}, LightSets {:?}, navs {:?}", m.tods83.iter().map(|t| (t.name.as_str(), t.start, t.end, t.names.len())).collect::<Vec<_>>(), m.sets83.iter().map(|t| (t.name.as_str(), t.start, t.end, t.lights.len(), t.char_amb.first().map(|x| x.1))).collect::<Vec<_>>(), m.navs83);
            }
            None => log::warn!("sr2light60: {key}: no light masks (xtbl missing/bad)"),
        }
        if let Some(m) = m { cache().lock().unwrap_or_else(|e| e.into_inner()).insert(key, Some(Arc::new(m))); }
    });
    None
}

/// One cutscene frame: replaces the light set the old code wrote. `slate_of(name)` = (engine-unflipped game origin, yaw).
/// Returns false while the masks load (old light set stays for that frame).
pub(crate) fn cutscene_frame(renderer: &mut sr_render::Renderer, name: &str, shot: usize, shot_slate: &str, lights: &[crate::sr2_cutscene::CsLight], slate_of: &dyn Fn(&str) -> (Vec3, f32)) -> bool {
    crate::sr2_grade86::cs_note(name, shot, shot_slate); // grade86: retail cutscene grade (Lightset Ambient_Grid tone fields)
    let Some(m) = masks(name) else { return false };
    if light83_on() && !m.tods83.is_empty() && !m.sets83.is_empty() { frame83(renderer, &m, name, shot, shot_slate, slate_of); return true; }
    let engine = |v: Vec3| Vec3::new(-v.x, v.y, v.z);
    let k = env_f32("STILWATER_SR2_CS_LIGHTK", 1.0);
    let (shot_le, per) = m.shots.get(shot).cloned().unwrap_or((None, Vec::new()));
    let mut ll = [sr_render::PointLight::default(); sr_render::PointLight::MAX];
    let mut tags = [sr_render::LightTag60::default(); sr_render::PointLight::MAX];
    let mut n = 0;
    let mut used = Vec::new();
    for l in lights {
        if n >= ll.len() { break; }
        let ln = l.name.to_ascii_lowercase();
        let j = m.names.iter().position(|x| *x == ln);
        // per-shot LightsEnabled (VERIFIED list in TSSP01-01.xtbl: 3-9 of 23 lights per shot)
        if let (Some(j), Some(le)) = (j, shot_le.as_ref()) && !le.get(j).copied().unwrap_or(true) { continue; }
        let group = (l.level as u8) | ((l.character as u8) << 1);
        if group == 0 { continue; }
        let mut excl = 0u32;
        for slot in 0..m.chars.len().min(24) {
            let ex = j.and_then(|j| m.excl.get(j)).and_then(|e| e.get(slot)).copied().unwrap_or(false);
            let off = j.is_some_and(|j| per.get(slot).and_then(|p| p.as_ref()).is_some_and(|p| !p.get(j).copied().unwrap_or(true)));
            if ex || off { excl |= 1 << slot; }
        }
        let (origin, yaw) = slate_of(&l.slate);
        let pos = engine(origin + Quat::from_rotation_y(yaw) * l.pos);
        let end = l.atten.1.max(0.5);
        ll[n] = sr_render::PointLight { position: pos, color: l.color, radius: end, intensity: l.mult * k };
        tags[n] = sr_render::LightTag60 { position: pos, group, excl, start: l.atten.0.clamp(0.0, end - 0.01) };
        used.push(l.name.clone());
        n += 1;
    }
    renderer.lighting.local_lights = ll;
    renderer.lighting.light_tags60 = tags;
    let sl = shot_slate.to_ascii_lowercase();
    let amb = m.char_amb.iter().find(|(s, _)| *s == sl).or(m.char_amb.first()).map(|x| x.1).unwrap_or([0.0; 3]);
    renderer.lighting.char_ambient60 = amb.map(|c| c * env_f32("STILWATER_SR2LIGHT60_AMB", 1.0));
    static LAST: Mutex<Option<(String, usize)>> = Mutex::new(None);
    let mut g = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if g.as_ref() != Some(&(name.to_string(), shot)) {
        log::info!("sr2light60: {name} shot {shot}: {n} lights {used:?}, char ambient {amb:?}");
        *g = Some((name.to_string(), shot));
    }
    true
}

/// light83: game hour -> retail HHMM (StartTime/EndTime units). STILWATER_LIGHT83_HOUR=<h> overrides (QA).
pub(crate) fn hhmm83(hour: f32) -> u32 {
    let h = std::env::var("STILWATER_LIGHT83_HOUR").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(hour).rem_euclid(24.0);
    let mins = (h * 60.0).floor() as u32;
    (mins / 60) * 100 + mins % 60
}

/// light83: index of the TOD / LightSet covering `t` (HHMM): first range start..=end that holds it, else the one with the
/// latest start <= t, else 0.
fn pick83(ranges: &[(u32, u32)], t: u32) -> usize {
    ranges.iter().position(|&(a, b)| a <= t && t <= b)
        .or_else(|| ranges.iter().enumerate().filter(|(_, r)| r.0 <= t).max_by_key(|(_, r)| r.0).map(|x| x.0))
        .unwrap_or(0)
}

/// light83: light-set light position (engine coords). STILWATER_LIGHT83_NAV (default see `nav83`): 1 = scene coords like
/// the csc camera (slate + R(yaw) * (pos - navpoint)), 0 = slate-local like actor Pos (slate + R(yaw) * pos).
fn nav83() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_LIGHT83_NAV").map_or(NAV83_DEFAULT, |v| v.trim() != "0"))
}
/// VERIFIED (light83_probe dump, 114 retail Lightsets): light Y sits on the navpoint frame like the csc camera - TSSE03-02
/// nav y 388.27 / lights median 390.55, TSSE04-03 372.74 / 373.88, RO02-01 -23.08 / -21.45, BR11-02 (104 lights) nav -8.46,
/// actors +8.46, lights 1.19 = 1.2 m above the actors only in scene coords (slate-local would be 7 m under their feet).
const NAV83_DEFAULT: bool = true;

/// light83: one cutscene frame from the retail TOD-matched LightSet only (each light once), that TOD's per-shot /
/// per-character LightsEnabled + CharacterExclusions, and that set's Char_Ambient_Color.
fn frame83(renderer: &mut sr_render::Renderer, m: &CsMasks, name: &str, shot: usize, shot_slate: &str, slate_of: &dyn Fn(&str) -> (Vec3, f32)) {
    let engine = |v: Vec3| Vec3::new(-v.x, v.y, v.z);
    let k = env_f32("STILWATER_SR2_CS_LIGHTK", 1.0);
    let now = hhmm83(renderer.lighting.tod.hour);
    let ti = pick83(&m.tods83.iter().map(|t| (t.start, t.end)).collect::<Vec<_>>(), now);
    let tod = &m.tods83[ti];
    let si = m.sets83.iter().position(|s| s.name == tod.name).unwrap_or_else(|| pick83(&m.sets83.iter().map(|t| (t.start, t.end)).collect::<Vec<_>>(), now));
    let set = &m.sets83[si];
    let (shot_le, per) = tod.shots.get(shot).cloned().unwrap_or((None, Vec::new()));
    let mut ll = [sr_render::PointLight::default(); sr_render::PointLight::MAX];
    let mut tags = [sr_render::LightTag60::default(); sr_render::PointLight::MAX];
    let mut n = 0;
    let mut used = Vec::new();
    for l in &set.lights {
        if n >= ll.len() { break; }
        let ln = l.name.to_ascii_lowercase();
        if ln.starts_with('#') { continue; } // #TEMPLATEnn placeholders
        let j = tod.names.iter().position(|x| *x == ln);
        if let (Some(j), Some(le)) = (j, shot_le.as_ref()) && !le.get(j).copied().unwrap_or(true) { continue; }
        let group = (l.level as u8) | ((l.character as u8) << 1);
        if group == 0 || l.mult <= 0.0 { continue; }
        let mut excl = 0u32;
        for slot in 0..m.chars.len().min(24) {
            let ex = j.and_then(|j| tod.excl.get(j)).and_then(|e| e.get(slot)).copied().unwrap_or(false);
            let off = j.is_some_and(|j| per.get(slot).and_then(|p| p.as_ref()).is_some_and(|p| !p.get(j).copied().unwrap_or(true)));
            if ex || off { excl |= 1 << slot; }
        }
        // a character light that excludes every actor and lights no level reaches nobody
        if group == 2 && m.chars.len() < 24 && excl == (1u32 << m.chars.len()) - 1 { continue; }
        let (origin, yaw) = slate_of(&l.slate);
        let (nav, fid) = if nav83() { m.navs83.get(&l.slate.to_ascii_lowercase()).copied().unwrap_or((Vec3::ZERO, 0.0)) } else { (Vec3::ZERO, 0.0) };
        // same turned-navpoint rule as the cut83 camera (FiddleOrient: scene -> navpoint-local un-rotates); STILWATER_LIGHT83_FIDDLE=0 off
        let qf = if fid != 0.0 && std::env::var("STILWATER_LIGHT83_FIDDLE").map_or(true, |v| v.trim() != "0") { Quat::from_rotation_y(-fid.to_radians()) } else { Quat::IDENTITY };
        let pos = engine(origin + Quat::from_rotation_y(yaw) * (qf * (l.pos - nav)));
        let end = l.atten.1.max(0.5);
        ll[n] = sr_render::PointLight { position: pos, color: l.color, radius: end, intensity: l.mult * k };
        tags[n] = sr_render::LightTag60 { position: pos, group, excl, start: l.atten.0.clamp(0.0, end - 0.01) };
        used.push(if on86() { format!("{}@{:.1},{:.1},{:.1}", l.name, pos.x, pos.y, pos.z) } else { l.name.clone() }); // light86e: + engine position
        n += 1;
    }
    renderer.lighting.local_lights = ll;
    renderer.lighting.light_tags60 = tags;
    let sl = shot_slate.to_ascii_lowercase();
    let amb = set.char_amb.iter().find(|(s, _)| *s == sl).or(set.char_amb.first()).map(|x| x.1).unwrap_or([0.0; 3]);
    renderer.lighting.char_ambient60 = amb.map(|c| c * env_f32("STILWATER_SR2LIGHT60_AMB", 1.0));
    if on86() {
        let lvl = set.lvl_amb.iter().find(|(s, _)| *s == sl).or(set.lvl_amb.first()).map(|x| x.1);
        frame86(renderer, name, lvl, m.sets83.len() == 1 && set.start == 0 && set.end >= 2359);
    }
    static LAST: Mutex<Option<(String, usize, usize)>> = Mutex::new(None);
    let mut g = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if g.as_ref() != Some(&(name.to_string(), shot, ti)) {
        log::info!("light83: {name} shot {shot} hhmm {now} TOD {} ({}..{}) set {}: {n} lights {used:?}, char ambient {amb:?}, nav {}", tod.name, tod.start, tod.end, set.name, nav83());
        *g = Some((name.to_string(), shot, ti));
    }
}

/// light86e: STILWATER_LIGHT86E=0 = old (cutscene level = TOD ambient + TOD sun/back fill, grade at the game clock,
/// props in the Characters list lit as level, TSSP-INTRO2 without its <SceneLightset>). Default ON.
pub fn on86() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_LIGHT86E").map_or(true, |v| v.trim() != "0"))
}

/// light86e: Level_Ambient_Color gain (GUESSED calibration: our scene is not exposed like retail's HDR target; 1.0 left the
/// TSSP01-01 ward at mean luma 70 vs 120 before (sun + Tod_Back fill gone); 2.5 = 85-150, job 10984/10986).
const LVL86: f32 = 2.5;

/// light86e: SR2 grade exposure x this while an interior cutscene pins the grade (GUESSED calibration, job 10988: 1.0 left the
/// TSSP01-01 ward at mean luma ~65 vs 90 before, 1.4 = ~85 with bright warm whites like the retail footage; 1.8 blows the sheets).
pub fn exp86() -> f32 { env_f32("STILWATER_LIGHT86E_EXP", 1.4).clamp(0.1, 8.0) }

/// light86e: TOD fields this module overrides while a cutscene plays: (game TOD before, what we wrote).
static SAVED86: Mutex<Option<(sr_render::tod::TodKey, sr_render::tod::TodKey)>> = Mutex::new(None);
/// light86e: grade hour pin (hours x 100, -1 = none) for sr2look64 while an interior cutscene plays.
static GRADE86: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
/// light86e: when frame86 last ran (the grade pin only holds while cutscene frames keep coming).
static SEEN86: Mutex<Option<std::time::Instant>> = Mutex::new(None);

/// light86e: STILWATER_LIGHT86E_LIT=1 = interior cutscene grade uses the retail Tint literally (same hue as the default
/// luma-1 tint, ~23 % darker: job 10985 ward mean luma 66 vs 84). Default off.
pub fn literal86() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_LIGHT86E_LIT").is_ok_and(|v| v.trim() == "1"))
}

/// light86e: retail grade hour for the frame (sr2look64::frame): the pinned interior-cutscene hour, else `hour`.
pub fn grade_hour86(hour: f32) -> f32 {
    let g = GRADE86.load(std::sync::atomic::Ordering::Relaxed);
    // stale pin (cutscene dropped without its end, e.g. quit to menu) -> game clock
    let fresh = SEEN86.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|t| t.elapsed().as_secs_f32() < 1.0);
    if g >= 0 && fresh { g as f32 / 100.0 } else { hour }
}

/// light86e: one cutscene frame of the retail Lightset ambient model.
/// - VERIFIED data: every retail cutscene Lightset Ambient_Grid carries Level_Ambient_Color per slate (0.3-0.6 typical,
///   TSSP01-01 slate_prison_hospital 0.26 0.47 0.58) next to Char_Ambient_Color; time_of_day.xtbl Level_Ambient is
///   ~0.0-0.09 (Night 2/22/23). GUESSED use: Level_Ambient_Color replaces the TOD level ambient while the shot plays (as
///   Char_Ambient_Color already does for characters, sr2light60).
/// - interior = the Lightset has ONE LightSet covering 0..2359 ('ALL DAY' / 'Inside' / 'Interior' - 52 of 114 retail sets;
///   multi-set ones are lit per game time = outdoor/TOD scenes): the TOD sun + Tod_Back fill (blue at every hour, retail
///   time_of_day.xtbl) are off (x STILWATER_LIGHT86E_SUN, 0) and the SR2 grade/HDR uses STILWATER_LIGHT86E_HOUR (12 =
///   retail Noon tone map: warm tint 202/175/149, HDR amp 8.5) instead of the game clock (GUESSED from the user's retail
///   TSSP01-01 footage: warm golden cast + fluorescent bloom; our user path plays it at 20:00 = cool Dusk/Night grade).
fn frame86(renderer: &mut sr_render::Renderer, name: &str, lvl: Option<[f32; 3]>, interior: bool) {
    let mut g = SAVED86.lock().unwrap_or_else(|e| e.into_inner());
    // the game TOD changed under us (set_hour57) -> that is the new base
    let base = match *g { Some((b, w)) if renderer.lighting.tod == w => b, _ => renderer.lighting.tod };
    let mut t = base;
    if let Some(c) = lvl { t.ambient = Vec3::from_array(c).max(Vec3::ZERO) * if interior { env_f32("STILWATER_LIGHT86E_LVL", LVL86) } else { env_f32("STILWATER_LIGHT86E_LVLO", 1.0) }; } // outdoor sets keep the TOD sun -> 1.0
    if interior {
        let k = env_f32("STILWATER_LIGHT86E_SUN", 0.0);
        t.light *= k;
        t.fill *= k;
        let h = env_f32("STILWATER_LIGHT86E_HOUR", 12.0);
        GRADE86.store(if h >= 0.0 { (h.rem_euclid(24.0) * 100.0) as i32 } else { -1 }, std::sync::atomic::Ordering::Relaxed);
    } else {
        GRADE86.store(-1, std::sync::atomic::Ordering::Relaxed);
    }
    if g.is_none() { log::info!("light86e: {name}: level ambient {lvl:?} (TOD was {:?}), interior {interior}, grade hour {:.2} (clock {:.2})", base.ambient, grade_hour86(base.hour), base.hour); }
    renderer.lighting.tod = t;
    *g = Some((base, t));
    *SEEN86.lock().unwrap_or_else(|e| e.into_inner()) = Some(std::time::Instant::now());
}

/// light86e: cutscene ended (sr2_cutscene hook): give the game TOD back unless something else replaced it meanwhile.
pub(crate) fn end86(renderer: &mut sr_render::Renderer) {
    GRADE86.store(-1, std::sync::atomic::Ordering::Relaxed);
    if let Some((b, w)) = SAVED86.lock().unwrap_or_else(|e| e.into_inner()).take() {
        if renderer.lighting.tod == w { renderer.lighting.tod = b; }
        log::info!("light86e: cutscene end, TOD restored (hour {:.2})", renderer.lighting.tod.hour);
    }
}

/// Creator frame (after sr2creator58::lights): the first `n_char` slots are the Player-Creation-Lightset character
/// lights (retail LightCharacter=1 LightLevel=0) -> character-only with retail linear attenuation start..end and
/// multiplier x STILWATER_SR2LIGHT60_CLI (1.0); the rest (ward level lights) light the level only (GUESSED: the
/// retail creator lights the player only with its own set). Char ambient = retail 0.144.
pub(crate) fn creator_frame(renderer: &mut sr_render::Renderer) {
    let li = env_f32("STILWATER_SR2LIGHT60_CLI", 1.0);
    let lights = &mut renderer.lighting.local_lights;
    let mut tags = [sr_render::LightTag60::default(); sr_render::PointLight::MAX];
    for (i, (_, _, mult, att)) in crate::sr2fix57::SR2_CREATOR_LIGHTS.iter().enumerate() {
        let l = &mut lights[i];
        if l.intensity <= 0.0 { continue; }
        l.radius = att[1];
        l.intensity = mult * li;
        tags[i] = sr_render::LightTag60 { position: l.position, group: 2, excl: 0, start: att[0].min(att[1] - 0.01) };
    }
    for i in crate::sr2fix57::SR2_CREATOR_LIGHTS.len()..lights.len() {
        if lights[i].intensity > 0.0 { tags[i] = sr_render::LightTag60 { position: lights[i].position, group: 1, excl: 0, start: -1.0 }; }
    }
    renderer.lighting.light_tags60 = tags;
    let a = crate::sr2fix57::SR2_CREATOR_AMBIENT * env_f32("STILWATER_SR2LIGHT60_CAMB", 1.0);
    renderer.lighting.char_ambient60 = [a; 3];
}

#[cfg(test)]
mod tests {
    #[test]
    fn sr2light60_material() {
        let skin = [1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 20.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0];
        let (a, c) = super::material("sr2-skin1", &skin);
        assert_eq!(a, [20.0, 1.0, 1.0, 1.0]);
        assert_eq!(c, [1.0, 1.0, 1.0, 1.0]);
        let mut cloth = [1.0f32; 32];
        cloth[28] = 10.0; cloth[29] = 0.1; cloth[30] = 0.5;
        let (a, _) = super::material("bb-cloth2", &cloth);
        assert_eq!(a, [10.0, 0.1, 0.5, 2.0]);
    }

    /// TSSP01-01 masks from the install (skipped without one).
    #[test]
    #[ignore]
    fn sr2light60_masks() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { eprintln!("no install - SKIPPED"); return };
        let x = inst.read("TSSP01-01.xtbl").expect("xtbl");
        let l = inst.read("TSSP01-01-Lightset.xtbl");
        let m = super::parse_masks(&x, l.as_deref()).expect("masks");
        eprintln!("sr2light60 masks: {} lights {:?}\nexcl {:?}\nchars {:?} amb {:?}", m.names.len(), m.names, m.excl, m.chars, m.char_amb);
        for (i, (s, p)) in m.shots.iter().enumerate() {
            let on: Vec<&str> = s.as_ref().map(|s| m.names.iter().zip(s).filter(|x| *x.1).map(|x| x.0.as_str()).collect()).unwrap_or_default();
            eprintln!("shot {i}: {on:?} per-char {:?}", p.iter().map(|x| x.as_ref().map(|v| v.iter().filter(|b| !**b).count())).collect::<Vec<_>>());
        }
        assert_eq!(m.chars.len(), 7);
        assert!(m.names.len() >= 23 && m.shots.len() > 10);
    }

    /// light83: TSSP01-02 per-TOD masks + dump of every SR2 cutscene xtbl / Lightset to
    /// STILWATER_LIGHT83_DUMP (default ../../_engine_scratch/s83/light83/x) for offline analysis.
    #[test]
    #[ignore]
    fn light83_probe() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { eprintln!("no install - SKIPPED"); return };
        let x = inst.read("TSSP01-02.xtbl").expect("xtbl");
        let l = inst.read("TSSP01-02-Lightset.xtbl");
        let m = super::parse_masks(&x, l.as_deref()).expect("masks");
        for t in &m.tods83 { eprintln!("light83 TOD {} {}..{} {} lights, {} shots", t.name, t.start, t.end, t.names.len(), t.shots.len()); }
        for s in &m.sets83 { eprintln!("light83 SET {} {}..{} {} lights amb {:?}", s.name, s.start, s.end, s.lights.len(), s.char_amb); }
        eprintln!("light83 navs {:?}", m.navs83);
        assert_eq!(m.tods83.len(), 4);
        assert_eq!(m.sets83.len(), 4);
        assert_eq!(super::hhmm83(3.0), 300);
        assert_eq!(super::pick83(&[(0, 429), (430, 1736), (1737, 1959), (2000, 2359)], 1200), 1);
        let dir = std::path::PathBuf::from(std::env::var("STILWATER_LIGHT83_DUMP").unwrap_or_else(|_| "../../_engine_scratch/s83/light83/x".into()));
        let _ = std::fs::create_dir_all(&dir);
        let mut n = 0;
        for v in &inst.vpps {
            for e in &v.entries {
                let lo = e.name.to_ascii_lowercase();
                if !lo.ends_with(".xtbl") { continue; }
                let Ok(d) = v.read(e) else { continue };
                if lo.contains("-lightset") || String::from_utf8_lossy(&d).contains("<Cutscene>") {
                    if std::fs::write(dir.join(&e.name), &d).is_ok() { n += 1; }
                }
            }
        }
        eprintln!("light83 dumped {n} files to {}", dir.display());
    }
}
