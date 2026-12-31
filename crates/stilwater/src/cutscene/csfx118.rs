// SPDX-License-Identifier: Apache-2.0
//! csfx118 (SR1_ISSUES #36 follow-up): the retail cutscene effects (blood hits, muzzle flashes, glass, debris,
//! explosions, fire = rate-keyed emitter groups in .effect_xbox2 files, decoded by fx118 / flash118) for EVERY
//! cutscene, not only tss_intro.
//!
//! RETAIL DATA (VERIFIED, _work/xtbl_all/cutscene.xtbl, docs/agent_notes/csfx118.md): each cutscene names its scene
//! effects in `<vfx><custom_vfx><vfx_name>..</vfx_name><shot_number>N</shot_number><start>hhmm</start><end>hhmm</end>`
//! (start/end = time-of-day window, e.g. _lights 2000-700, not scene time). 102 cutscenes have a list.
//! The effect's key times are relative to the start of its camera shot N (1-based): lc08_scene02 cs_lc08_scene02_shot2
//! (shot 10) holds the same effects as cs_lc08_scene02 (shot 1) keyed 20.27 s earlier, some keys negative.
//! Positions are slate-local; the slate is the one selected at that shot (tss_intro: shot 1 = the old mapping).
//! Six xtbl names have no file; four differ only by '_' / leading zeros (cs_wr03_scene2 -> cs_wr03_scene02,
//! cs_vk07_scene01 -> cs_vk_07_scene01, cs_vk06b_scene03 -> cs_vk06b_scene3, cs_tss_final_part2_exp2 ->
//! cs_tss_final_part02_exp02) -> matched that way (GUESSED: retail might not find them at all).
//! STILWATER_CSFX118=0 = old (only tss_intro's cs_tss_intro_0N, shot 1).

use sr_character::Assets;

/// csfx118: default ON, STILWATER_CSFX118=0 = old (tss_intro only).
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CSFX118").map_or(true, |v| v.trim() != "0"))
}

/// One scene effect to play.
#[derive(Clone, Debug)]
pub struct Vfx {
    /// effect file (`cs_lc08_scene02_shot2.effect_xbox2`)
    pub file: String,
    /// camera shot index (0-based) the keys are relative to
    pub shot: usize,
    /// cutscene time of that shot's start (added to every key)
    pub t0: f32,
}

fn tag<'a>(s: &'a str, t: &str) -> Option<&'a str> {
    let a = s.find(&format!("<{t}>"))? + t.len() + 2;
    let b = a + s[a..].find(&format!("</{t}>"))?;
    Some(s[a..b].trim())
}

/// cutscene.xtbl custom_vfx of cutscene `stem`: (vfx_name, shot_number 1-based).
pub fn parse(xtbl: &str, stem: &str) -> Vec<(String, usize)> {
    let lower = xtbl.to_ascii_lowercase();
    let needle = format!("<name>{}</name>", stem.to_ascii_lowercase());
    let Some(p) = lower.find(&needle) else { return Vec::new() };
    let rl = &lower[p..];
    let end = rl.find("</cutscene>").unwrap_or(rl.len());
    let body = &rl[..end];
    let Some(v) = body.find("<vfx>") else { return Vec::new() };
    let v = &body[v..body[v..].find("</vfx>").map_or(body.len(), |e| v + e)];
    v.split("<custom_vfx>").skip(1).filter_map(|b| {
        let n = tag(b, "vfx_name")?;
        let s = tag(b, "shot_number").and_then(|s| s.parse::<usize>().ok()).unwrap_or(1).max(1);
        (!n.is_empty()).then(|| (n.to_owned(), s))
    }).collect()
}

/// Name key ignoring '_' and leading zeros of digit runs (`cs_wr03_scene2` == `cs_wr03_scene02`).
fn norm(s: &str) -> String {
    let s = s.to_ascii_lowercase();
    let s = s.trim_end_matches(".effect_xbox2");
    let mut out = String::new();
    let mut prev_digit = false;
    for c in s.chars().filter(|&c| c != '_') {
        if c == '0' && !prev_digit { continue; }
        prev_digit = c.is_ascii_digit();
        out.push(c);
    }
    out
}

/// The scene effects of cutscene `scene`. `shot_start(i)` = start time of camera shot i (0-based).
pub fn list(assets: &Assets, scene: &str, shot_start: &dyn Fn(usize) -> Option<f32>) -> Vec<Vfx> {
    let lower = scene.to_ascii_lowercase();
    // old (STILWATER_CSFX118=0, or no xtbl list): tss_intro cs_tss_intro_0N at shot 1 (fx118 / flash118 loaders)
    let old = || -> Vec<Vfx> {
        if !lower.eq_ignore_ascii_case("tss_intro") { return Vec::new(); }
        (1..=9).map(|k| format!("cs_{lower}_{k:02}.effect_xbox2")).filter(|f| assets.exists(f)).map(|file| Vfx { file, shot: 0, t0: 0.0 }).collect()
    };
    if !on() { return old(); }
    let Ok(x) = assets.read("cutscene.xtbl") else { return old() };
    let names = parse(&String::from_utf8_lossy(&x), &lower);
    if names.is_empty() { return old(); }
    let mut out = Vec::new();
    for (n, shot) in names {
        let want = format!("{}.effect_xbox2", n.to_ascii_lowercase());
        let file = if assets.exists(&want) { Some(want.clone()) } else {
            let k = norm(&want);
            let f = assets.packs.by_extension("effect_xbox2").map(|(_, e)| e.name.to_ascii_lowercase()).find(|e| norm(e) == k);
            log::info!("csfx118: {scene}: custom_vfx {n} has no file -> {f:?} (name match ignoring '_' / leading zeros, GUESSED)");
            f
        };
        let Some(file) = file else { continue };
        let Some(t0) = shot_start(shot - 1) else {
            log::warn!("csfx118: {scene}: {file} shot {shot} beyond the camera shots, skipped");
            continue;
        };
        if out.iter().any(|v: &Vfx| v.file == file && v.shot == shot - 1) { continue; }
        out.push(Vfx { file, shot: shot - 1, t0 });
    }
    log::info!("csfx118: {scene}: scene effects {:?}", out.iter().map(|v| format!("{} shot {} t0 {:.3}", v.file, v.shot + 1, v.t0)).collect::<Vec<_>>());
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn csfx118_parse_and_norm() {
        let x = "<Cutscene><Name>lc08_scene02</Name><vfx><custom_vfx><vfx_name>cs_lc08_scene02</vfx_name><shot_number>1</shot_number><start>0</start><end>2359</end></custom_vfx>\
                 <custom_vfx><vfx_name>cs_lc08_scene02_shot2</vfx_name><shot_number>10</shot_number></custom_vfx></vfx></Cutscene><Cutscene><Name>x</Name></Cutscene>";
        assert_eq!(super::parse(x, "LC08_scene02"), vec![("cs_lc08_scene02".to_owned(), 1), ("cs_lc08_scene02_shot2".to_owned(), 10)]);
        assert!(super::parse(x, "x").is_empty());
        assert_eq!(super::norm("cs_wr03_scene2"), super::norm("cs_wr03_scene02.effect_xbox2"));
        assert_eq!(super::norm("cs_vk07_scene01"), super::norm("cs_vk_07_scene01"));
        assert_eq!(super::norm("cs_tss_final_part2_exp2"), super::norm("cs_tss_final_part02_exp02"));
        assert_ne!(super::norm("cs_lc03_scene01"), super::norm("cs_lc03_scene03"));
        assert_ne!(super::norm("cs_vk_10"), super::norm("cs_vk_1"));
    }
}
