// SPDX-License-Identifier: Apache-2.0
//! voice167 #304 (STILWATER_VOICE167, default ON, =0 = c166_1: mvoice119 tries the script name and "VOC_"+name only).
//! USER s167: in vk01 the ho's line "The guy with the key went to Tee'N'Ay" was silent (log 'no retail cue for BFHO1_VK1_SPOT_1').
//! Retail cue resolution, VERIFIED s167 (recomp generated/saintsrow_recomp.*.cpp + misc.vpp_xbox2 data):
//!  - misc.vpp_xbox2 'voice_xbox2' (sub_82219D48 loads d:\voice_xbox2; same file in misc2) is the mission voice table.
//!    Section 1 = 1392 script lines, sorted by hash: u32 hash, bank code ("BF" -> sound bank "VOC_BF", sub_82219CB8 builds
//!    "VOC_"+code), subtitle text, u32 n, n x (cue, emotion). Section 2 = 308 personas: name ("BF_HO1"), bank code,
//!    u32 situations x (u32 situation hash, u32 m, m x (cue, emotion, mission tag, tag)). All strings 0-terminated, BE.
//!  - hash = sub_82637C18(name, 0): table CRC32 (reflected 0xEDB88320) over the lower-cased bytes (sub_82700308), init 0,
//!    no final xor. Checks: BFHO1_VK1_SPOT_1 -> 0xbd572dcb (record VOC_BF / VOC_BFHO_VK1SPOT_1 "The guy with the key went to
//!    Tienay..."), PRICE_WR9_DIE_1 -> 0x00826789, 'cower - danger' -> 0x723aaf53 (persona situation) - all in the file.
//!  - the subtitle of a line = US_Strings[<cue name>] (sub_8251EC20 on the cue name, kept at entry +12).
//! So a script name like BFHO1_VK1_SPOT_1 is never a bank cue name: it is a key into this table (that is why the old name
//! guessing missed 127 lines). GUESSED: which variant plays (random), subtitles shown for table lines while the Subtitles
//! option is on (bottom centre, phone114 style), shown for US_Strings ms else the clip length.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_VOICE167").map_or(true, |v| v.trim() != "0"))
}

/// Retail string hash sub_82637C18 (VERIFIED, see module doc).
pub(crate) fn hash(s: &str) -> u32 {
    static T: OnceLock<[u32; 256]> = OnceLock::new();
    let t = T.get_or_init(|| {
        let mut t = [0u32; 256];
        for (i, e) in t.iter_mut().enumerate() {
            let mut c = i as u32;
            for _ in 0..8 { c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 }; }
            *e = c;
        }
        t
    });
    let mut h = 0u32;
    for b in s.bytes() { h = t[((b.to_ascii_lowercase() as u32 ^ h) & 0xff) as usize] ^ (h >> 8); }
    h
}

/// One section-1 record: sound bank ("VOC_BF"), table subtitle text, cue variants.
#[derive(Clone, Debug, Default)]
pub(crate) struct Line { pub bank: String, pub text: String, pub cues: Vec<String> }

#[derive(Default)]
pub(crate) struct Table {
    pub lines: HashMap<u32, Line>,
    /// persona key ("BFHO1" = name without '_') -> (bank, situation hash -> cues)
    pub personas: HashMap<String, (String, HashMap<u32, Vec<String>>)>,
}

/// "BF_HO1" / "bf_ho1" -> "BFHO1" (ped_audio cue_prefix form).
pub(crate) fn key(persona: &str) -> String { persona.chars().filter(|c| *c != '_' && *c != ' ').collect::<String>().to_ascii_uppercase() }

pub(crate) fn parse(d: &[u8]) -> Option<Table> {
    let mut p = 0usize;
    let u32_ = |p: &mut usize| -> Option<u32> { let b = d.get(*p..*p + 4)?; *p += 4; Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]])) };
    let s = |p: &mut usize| -> Option<String> {
        let e = d.get(*p..)?.iter().position(|&b| b == 0)? + *p;
        let v: String = d[*p..e].iter().map(|&b| if b == 0x85 { "...".to_owned() } else { (b as char).to_string() }).collect();
        *p = e + 1;
        Some(v)
    };
    let mut t = Table::default();
    let n = u32_(&mut p)?;
    if n > 100_000 { return None; }
    for _ in 0..n {
        let h = u32_(&mut p)?;
        let bank = s(&mut p)?;
        let text = s(&mut p)?;
        let c = u32_(&mut p)?;
        if c > 1000 { return None; }
        let mut cues = Vec::new();
        for _ in 0..c { cues.push(s(&mut p)?); s(&mut p)?; }
        t.lines.insert(h, Line { bank: format!("VOC_{bank}"), text, cues });
    }
    let np = u32_(&mut p)?;
    if np > 10_000 { return None; }
    for _ in 0..np {
        let name = s(&mut p)?;
        let bank = s(&mut p)?;
        let ns = u32_(&mut p)?;
        if ns > 10_000 { return None; }
        let mut m = HashMap::new();
        for _ in 0..ns {
            let h = u32_(&mut p)?;
            let c = u32_(&mut p)?;
            if c > 1000 { return None; }
            let mut v = Vec::new();
            for _ in 0..c { v.push(s(&mut p)?); s(&mut p)?; s(&mut p)?; s(&mut p)?; }
            m.insert(h, v);
        }
        t.personas.insert(key(&name), (format!("VOC_{bank}"), m));
    }
    Some(t)
}

/// What a script cue name resolves to.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Res {
    /// voice line: (bank, real cue name) variants + table subtitle text (None = not a table line)
    Voice(Vec<(String, String)>, Option<String>),
    /// a foley cue (Other InMemory / Other Streaming / Ambients ...), played by sfx.rs
    Foley(String),
    None,
}

/// Resolution order (VOICE167): 1 retail table by hash (VERIFIED retail lookup); 2 the name as a voice bank cue (old:
/// name / VOC_+name, VERIFIED names like VOC_GAT_VK3APHONE1_1 are used directly); 3 table records <name>_1.._9 (override
/// bases like TROY_HITPEDTUTORIAL + a variant count, GUESSED); 4 a foley bank cue (sfx.rs index). `voc`: upper cue ->
/// (bank, real name) over the VOC banks.
pub(crate) fn resolve(t: Option<&Table>, voc: &HashMap<String, (String, String)>, foley: &dyn Fn(&str) -> bool, name: &str) -> Res {
    let name = name.trim();
    if name.is_empty() { return Res::None; }
    let in_bank = |c: &str| { let u = c.to_ascii_uppercase(); voc.get(&u).cloned() };
    // the record's own bank first (retail plays the cue from "VOC_"+code), any VOC bank as fallback
    let from_line = |l: &Line| -> Vec<(String, String)> {
        let v: Vec<(String, String)> = l.cues.iter().filter_map(|c| in_bank(c)).collect();
        let own: Vec<(String, String)> = v.iter().filter(|x| x.0.eq_ignore_ascii_case(&l.bank)).cloned().collect();
        if own.is_empty() { v } else { own }
    };
    if let Some(t) = t && let Some(l) = t.lines.get(&hash(name)) {
        let v = from_line(l);
        if !v.is_empty() { return Res::Voice(v, Some(l.text.clone())); }
    }
    let u = name.to_ascii_uppercase();
    if let Some(x) = voc.get(&u).or_else(|| voc.get(&format!("VOC_{u}"))) { return Res::Voice(vec![x.clone()], None); }
    if let Some(t) = t {
        let mut v = Vec::new();
        let base = name.trim_end_matches('_');
        for i in 1..=9 {
            if let Some(l) = t.lines.get(&hash(&format!("{base}_{i}"))) { v.extend(from_line(l)); }
        }
        if !v.is_empty() { return Res::Voice(v, None); } // no subtitle for a picked base (GUESSED)
    }
    if foley(&u) { return Res::Foley(u); }
    Res::None
}

/// Persona situation line (section 2): persona key ("BFHO1") + retail situation name -> (bank, real cue) variants.
pub(crate) fn persona_lines(t: &Table, voc: &HashMap<String, (String, String)>, persona: &str, situation: &str) -> Vec<(String, String)> {
    let Some((_, m)) = t.personas.get(&key(persona)) else { return Vec::new() };
    m.get(&hash(situation.trim())).map(|v| v.iter().filter_map(|c| voc.get(&c.to_ascii_uppercase()).cloned()).collect()).unwrap_or_default()
}

// ---- mission persona overrides (persona_override_persona_start / _human_start), every situation ----
/// (who key: persona key "BFVK1" or lower-case character name, is persona, situation hash, cue)
static OV: Mutex<Vec<(String, bool, u32, String)>> = Mutex::new(Vec::new());

fn who_key(who: &str, persona: bool) -> String { if persona { key(who) } else { who.trim().to_ascii_lowercase() } }

pub(crate) fn ov_start(who: &str, persona: bool, situation: &str, cue: &str) {
    if !on() { return; }
    let (w, h) = (who_key(who, persona), hash(situation.trim()));
    if let Ok(mut g) = OV.lock() { g.retain(|o| !(o.0 == w && o.1 == persona && o.2 == h)); g.push((w, persona, h, cue.trim().to_owned())); }
}
pub(crate) fn ov_stop(who: Option<&str>, persona: bool, situation: &str) {
    if !on() { return; }
    let h = (!situation.trim().is_empty()).then(|| hash(situation.trim()));
    if let Ok(mut g) = OV.lock() {
        match who { None => g.clear(), Some(w) => { let w = who_key(w, persona); g.retain(|o| !(o.0 == w && o.1 == persona && h.is_none_or(|h| o.2 == h))); } }
    }
}
/// fix168b COMP168: the mission's persona_override_human_start cue for one character (script name) in these situations.
pub(crate) fn override_for_human(name: &str, situations: &[&str]) -> Option<String> {
    if !on() { return None; }
    let k = name.trim().to_ascii_lowercase();
    let g = OV.lock().ok()?;
    situations.iter().find_map(|s| { let h = hash(s); g.iter().find(|o| !o.1 && o.0 == k && o.2 == h).map(|o| o.3.clone()) })
}
/// The mission's override cue for a persona (key form) in one of these retail situations.
pub(crate) fn override_for(persona: &str, situations: &[&str]) -> Option<String> {
    if !on() { return None; }
    let k = key(persona);
    let g = OV.lock().ok()?;
    situations.iter().find_map(|s| { let h = hash(s); g.iter().find(|o| o.1 && o.0 == k && o.2 == h).map(|o| o.3.clone()) })
}

// ---- mission subtitles ----
static SUB: Mutex<Option<(String, std::time::Instant)>> = Mutex::new(None);

/// QA only: STILWATER_VOICE167_SUBS=<min seconds> draws mission subtitles even when the Subtitles option is off and keeps
/// each at least that long (bot screenshots land late).
fn subs_qa() -> Option<f32> {
    static Q: OnceLock<Option<f32>> = OnceLock::new();
    *Q.get_or_init(|| std::env::var("STILWATER_VOICE167_SUBS").ok().and_then(|v| v.trim().parse::<f32>().ok()))
}

pub(crate) fn show_sub(text: &str, secs: f32) {
    let t = text.trim();
    if t.is_empty() { return; }
    let secs = secs.max(subs_qa().unwrap_or(0.0));
    if let Ok(mut g) = SUB.lock() { *g = Some((t.to_owned(), std::time::Instant::now() + std::time::Duration::from_secs_f32(secs.clamp(1.0, 30.0)))); }
}
pub(crate) fn clear_sub() { if let Ok(mut g) = SUB.lock() { *g = None; } }

/// hud.rs: the current mission line subtitle, bottom centre (style of phone114 / cutscene subtitles, GUESSED layout).
pub(crate) fn hud_quads(hud: &sr_ui::Hud, w: f32, h: f32, out: &mut Vec<sr_ui::UiQuad>) {
    if !on() || !(crate::tweak70::subtitles71() || subs_qa().is_some()) { return; }
    let Some(s) = SUB.lock().ok().and_then(|mut g| { if g.as_ref().is_some_and(|x| std::time::Instant::now() >= x.1) { *g = None; } g.as_ref().map(|x| x.0.clone()) }) else { return };
    let Some(f) = hud.font_subtitle.as_ref().or(hud.font_debug.as_ref()).or(hud.font_big.as_ref()) else { return };
    let px = 22.0 * (h / sr_ui::REFERENCE_HEIGHT).max(0.25);
    let mw = |t: &str| f.font.measure(t) * px / f.font.height().max(1) as f32;
    let mut lines: Vec<String> = Vec::new();
    for word in s.split_whitespace() {
        match lines.last_mut() {
            Some(l) if mw(&format!("{l} {word}")) <= w * 0.62 => { l.push(' '); l.push_str(word); }
            _ => lines.push(word.to_owned()),
        }
    }
    let n = lines.len() as f32;
    let base = h * 0.95;
    for (i, l) in lines.iter().enumerate() {
        let tw = mw(l);
        let y = base - px * 1.2 * (n - i as f32);
        sr_ui::text(out, f, l, (w - tw) * 0.5 + 1.5, y + 1.5, px, [0.0, 0.0, 0.0, 0.85], sr_ui::Align::Left);
        sr_ui::text(out, f, l, (w - tw) * 0.5, y, px, [1.0; 4], sr_ui::Align::Left);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice167_hash_matches_retail() {
        assert_eq!(hash("BFHO1_VK1_SPOT_1"), 0xbd57_2dcb);
        assert_eq!(hash("PRICE_WR9_DIE_1"), 0x0082_6789);
        assert_eq!(hash("cower - danger"), 0x723a_af53);
        assert_eq!(hash("cower - damage received (firearm)"), 0x01c9_8d1a);
    }

    /// Lua call sites: (kind, cue argument index) - the scanner takes the n-th string literal argument.
    const CALLS: &[(&str, &str, usize)] = &[
        ("audio_play_for_character(", "character", 0),
        ("audio_play_for_cellphone(", "cell ring", 0),
        ("audio_play_for_cellphone(", "cell conv", 4),
        ("audio_play_for_cellphone_force(", "cell ring", 0),
        ("audio_play_for_cellphone_force(", "cell conv", 1), // ug_lib: (ring, conv) -> audio_play + audio_play_for_character
        ("audio_play_persona_line(", "persona line", 1),
        ("persona_override_persona_start(", "override", 2),
        ("persona_override_human_start(", "override", 2),
        ("audio_play_for_navpoint(", "navpoint/mesh/mover", 0),
        ("audio_play_for_mesh(", "navpoint/mesh/mover", 0),
        ("audio_play_for_mover(", "navpoint/mesh/mover", 0),
        ("audio_play(", "plain", 0),
    ];

    fn strip_comments(t: &str) -> String {
        let (mut o, b) = (String::new(), t.as_bytes());
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'"' { let e = t[i + 1..].find('"').map_or(b.len(), |e| i + 2 + e); o.push_str(&t[i..e.min(t.len())]); i = e; continue; }
            if t[i..].starts_with("--[[") { i = t[i..].find("]]").map_or(b.len(), |e| i + e + 2); continue; }
            if t[i..].starts_with("--") { i = t[i..].find('\n').map_or(b.len(), |e| i + e); continue; }
            let c = t[i..].chars().next().unwrap_or(' ');
            o.push(c);
            i += c.len_utf8();
        }
        o
    }

    /// (n-th argument is a literal string) for each call of `f` in `t`.
    fn args(t: &str, f: &str, n: usize) -> Vec<String> {
        let mut v = Vec::new();
        let mut from = 0;
        while let Some(k) = t[from..].find(f) {
            let at = from + k;
            from = at + f.len();
            if at > 0 && (t.as_bytes()[at - 1].is_ascii_alphanumeric() || t.as_bytes()[at - 1] == b'_') { continue; }
            // split the argument list at depth-0 commas, strings kept whole ("threat - damage received (firearm)")
            let mut a: Vec<String> = vec![String::new()];
            let (mut depth, mut q) = (0i32, false);
            for c in t[from..].chars() {
                if q { a.last_mut().unwrap().push(c); if c == '"' { q = false; } continue; }
                match c {
                    '"' => { q = true; a.last_mut().unwrap().push(c); }
                    '(' => { depth += 1; a.last_mut().unwrap().push(c); }
                    ')' if depth == 0 => break,
                    ')' => { depth -= 1; a.last_mut().unwrap().push(c); }
                    ',' if depth == 0 => a.push(String::new()),
                    _ => a.last_mut().unwrap().push(c),
                }
            }
            if let Some(x) = a.get(n) { let x = x.trim(); if x.len() >= 2 && x.starts_with('"') && x.ends_with('"') && !x[1..x.len() - 1].contains('"') { v.push(x[1..x.len() - 1].to_owned()); } }
        }
        v
    }

    /// voice167 census (VERIFIED from the packfiles): every mission / free-roam lua's voice + sound cue, resolved the old way
    /// (c166_1 mvoice119: name or VOC_+name in the VOC banks) and the new way (retail table + banks + foley).
    #[test]
    #[ignore]
    fn voice167_census() {
        let packs = sr_formats::vpp::PackSet::open_dir(std::env::var("SR1_PACKFILES").unwrap()).unwrap();
        let t = parse(&packs.read("voice_xbox2").unwrap()).unwrap();
        println!("V167 table: {} lines, {} personas", t.lines.len(), t.personas.len());
        let mut voc: HashMap<String, (String, String)> = HashMap::new();
        let mut foley: std::collections::HashSet<String> = std::collections::HashSet::new();
        let xsbs: Vec<String> = packs.by_extension("xsb").map(|(_, e)| e.name.clone()).collect();
        for n in &xsbs {
            let bank = n.trim_end_matches(".xsb").to_owned();
            let Ok(bytes) = packs.read(n) else { continue };
            let Ok(x) = sr_xact::SoundBank::parse(&bytes) else { continue };
            for c in x.list_cues() {
                if bank.to_ascii_uppercase().starts_with("VOC_") { voc.entry(c.name.to_ascii_uppercase()).or_insert_with(|| (bank.clone(), c.name.clone())); }
                else if !bank.starts_with("Music ") || bank == "Music Other" { foley.insert(c.name.to_ascii_uppercase()); }
            }
        }
        let cs = |b: &str| b.contains("_auto.lua") || b.contains("_scene0") || b.contains("_scene1") || b.starts_with("e3_") || b.starts_with("phasefive") || b.starts_with("pd01") || b.starts_with("test_") || b.contains("_tunload") || b.contains("_stakeout");
        let mut luas: Vec<String> = packs.by_extension("lua").map(|(_, e)| e.name.clone()).collect();
        luas.sort();
        luas.dedup();
        let fl = |c: &str| foley.contains(c);
        let mut cnt: std::collections::BTreeMap<(String, &str), [usize; 2]> = std::collections::BTreeMap::new();
        let mut miss = Vec::new();
        for l in &luas {
            let Ok(b) = packs.read(l) else { continue };
            let text = strip_comments(&String::from_utf8_lossy(&b));
            let class = if cs(&l.to_ascii_lowercase()) { "cutscene/demo scripts" } else { "mission/world scripts" };
            for (f, kind, n) in CALLS {
                for cue in args(&text, f, *n) {
                    let old = voc.contains_key(&cue.to_ascii_uppercase()) || voc.contains_key(&format!("VOC_{}", cue.to_ascii_uppercase()));
                    let new = if *kind == "persona line" {
                        t.personas.values().any(|(_, m)| m.contains_key(&hash(&cue)))
                    } else { resolve(Some(&t), &voc, &fl, &cue) != Res::None };
                    let e = cnt.entry((format!("{class} {kind}"), "")).or_insert([0; 2]);
                    e[0] += usize::from(old);
                    e[1] += usize::from(new);
                    let e = cnt.entry((format!("{class} {kind}"), "total")).or_insert([0; 2]);
                    e[0] += 1;
                    if !new { miss.push(format!("{class} {kind} {l}: {cue}")); }
                }
            }
        }
        for ((k, tot), v) in &cnt { if tot.is_empty() { let all = cnt.get(&(k.clone(), "total")).map_or(0, |x| x[0]); println!("V167 CENSUS {k}: calls {all} resolved old {} new {}", v[0], v[1]); } }
        miss.sort();
        miss.dedup();
        for m in &miss { println!("V167 MISSING {m}"); }
        let vk = resolve(Some(&t), &voc, &fl, "BFHO1_VK1_SPOT_1");
        println!("V167 vk01 BFHO1_VK1_SPOT_1 -> {vk:?}");
        assert!(matches!(vk, Res::Voice(ref v, Some(_)) if v.iter().any(|x| x.1.eq_ignore_ascii_case("VOC_BFHO_VK1SPOT_1"))));
    }
}
