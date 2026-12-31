// SPDX-License-Identifier: Apache-2.0
//! head158: the SR1 creator HEAD / EYES / HAIR / SKIN pages (new game + plastic surgeon) drive the SR2 FEMALE
//! player of fem157 (USER s158: "The SR1 HEAD, EYES, HAIR and SKIN pages don't change her ... The settings has to
//! change her model as well so the player can customize her").
//!
//! Nothing new is saved: the female head is DERIVED from the SR1 look fields that the pages already edit and that
//! every save already holds (face sliders, eye_colour, hair, hair_colour, eyebrows, saturation / luminosity). Old saves
//! and male looks load exactly as before; the male SR1 body never reads anything here.
//!
//! Mapping (SR1 -> retail SR2 data):
//! * HEAD + EYES sliders (SR1 player_creation Morph_Info, 0..1, .5 = neutral, two-sided keys) -> retail SR2
//!   player_creation Morph_Info '+-' face sliders (also .5 neutral, VERIFIED s41 dump). Same-name rows (brow depth,
//!   bridge width, nose depth, mouth depth, mouth bite, chin width, chin height) = VERIFIED by name; every other row
//!   is a GUESSED blend of the SR2 sliders that move the same part (table FACE below; sign GUESSED from the names).
//!   SR1 nose yaw / nose roll / mouth angle are asymmetric: SR2 has only symmetric face targets (VERIFIED: no
//!   left/right/yaw/roll face morph in the 145 Morph_Info rows) -> no effect on her.
//! * EYES colour: SR1 pc_eyeballs variant eyes_<c> -> retail SR2 'human eyes' variant of the same colour (VERIFIED
//!   names blue / brown / green / gray / hazel / dark brown); eyes_darkblue -> blue (GUESSED, SR2 has no dark blue).
//! * HAIR style: SR1 customization_items hair -> a retail SR2 FEMALE 'head hair' item (VERIFIED item names; the pairing
//!   by look is GUESSED, table HAIR). corn rows / pony tail = same name. None = bald. A barber 'sr2:<item>' look = that
//!   retail item as is. Hair colour: SR1 player_creation_hair_color name -> SR2 row of the same name (VERIFIED: 10 of
//!   16 identical, Bleached -> Bleached Blonde, Red/Orange/Green/Blue/Purple/Pink -> Bright *). Eyebrows 1..6 -> retail
//!   female eyebrows items (GUESSED order); retail 'female eyelashes' always (every SR2 female preset wears it).
//!   Sideburns / mustache / beard: retail SR2 has no female facial hair (VERIFIED 0 items, sr2play55) -> no effect.
//!   SR1 hair length: SR2 hair items have no length slider in the creator (retail Hair_Length is fixed) -> no effect.
//! * SKIN Saturation / Luminosity -> one of the 18 retail SR2 skins skin_A1..C6 (skin_color_pool: A = reddish,
//!   B = neutral, C = olive; 1 light .. 6 dark, VERIFIED colours). The race's SR1 default skin gives the retail SR2
//!   preset skin of that race (female_white B1, black B5, hispanic B3, asian C1, VERIFIED player_presets); darker /
//!   lighter and more / less saturated step from there (steps GUESSED: 1/12 luminosity per shade, .15 per family).
//!
//! Switch: STILWATER_HEAD158=0 = fem157 behaviour (SR2 preset face / hair / skin / eyes).

use crate::creator::{PlayerLook, Race};
use crate::sr2_player::Sr2Look;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_HEAD158").map_or(true, |v| v.trim() != "0"))
}

/// SR1 face slider -> (SR2 face slider, gain); SR2 value = .5 + sum(gain * (sr1 - .5)). GUESSED except same names.
const FACE: &[(&str, &[(&str, f32)])] = &[
    // Face_Scale
    ("face width", &[("cheekbones spacing", 0.6), ("cheeks spacing", 0.6), ("jaw spacing", 0.6), ("temples spacing", 0.4)]),
    ("face depth", &[("nose depth", 0.5), ("mouth depth", 0.5), ("chin depth", 0.5), ("brow depth", 0.4)]),
    ("face height", &[("forehead elevation", 0.6), ("chin height", 0.6)]),
    // Brow
    ("brow angle", &[("inner brow elevation", -0.8), ("outer brow elevation", 0.5)]),
    ("brow depth", &[("brow depth", 1.0)]),
    ("brow height", &[("inner brow elevation", 0.7), ("middle brow elevation", 0.7), ("outer brow elevation", 0.7)]),
    ("forehead shape", &[("forehead depth", 1.0)]),
    ("skull size", &[("skull top width", 0.7), ("skull back width", 0.7), ("skull back depth", 0.7), ("skull top elevation", 0.5)]),
    // Eyes
    ("eye height", &[("eyeballs elevation", 0.8), ("eye folds elevation", 0.5)]),
    ("eyelid look", &[("upper eyelids pitch", -0.8), ("lower eyelids pitch", 0.5)]), // 15712 LOOKED: upper pitch + closes the lid
    ("eye separation", &[("eyeballs spacing", 1.0)]),
    ("eye depth", &[("eyeballs depth", 1.0)]),
    ("eye size", &[("eyeballs size", 0.8), ("iris size", 0.4)]),
    ("eyelid shape", &[("eye folds elevation", -0.8)]),
    ("eyelid slant", &[("upper eyelids roll", -0.8), ("lower eyelids roll", -0.8)]),
    // Nose
    ("nose height", &[("nose elevation", 1.0)]),
    ("nose width", &[("slope width", 0.7), ("nostrils width", 0.7)]),
    ("nose length", &[("ball elevation", -0.6), ("septum elevation", -0.5)]),
    ("nose size", &[("ball width", 0.5), ("ball height", 0.5), ("ball depth", 0.4), ("slope width", 0.4), ("nostrils width", 0.3)]),
    ("bridge curve", &[("bridge depth", 1.0)]),
    ("nose depth", &[("nose depth", 1.0)]),
    ("nose tip", &[("ball height", 0.6), ("ball width", 0.6)]),
    ("nose pitch", &[("ball elevation", 0.6), ("nostrils elevation", 0.4)]),
    ("nostril size", &[("nostrils width", 0.6), ("nostrils height", 0.6)]),
    ("nostril height", &[("nostrils elevation", 1.0)]),
    ("bridge width", &[("bridge width", 1.0)]),
    // Mouth
    ("mouth height", &[("mouth elevation", -1.0)]), // 15714 LOOKED: mouth elevation + = mouth down (nose height + = up, kept)
    ("mouth depth", &[("mouth depth", 1.0)]),
    ("mouth size", &[("mouth width", 1.0)]),
    ("mouth sides", &[("mouth sides depth", 0.8)]),
    ("mouth bite", &[("mouth bite", 1.0)]),
    ("upper lip size", &[("upper lip middle size", 0.8), ("upper lip sides size", 0.8)]),
    ("lower lip size", &[("lower lip middle size", 0.8), ("lower lip sides size", 0.8)]),
    ("upper lip shape", &[("upper lip middle elevation", 0.8)]),
    ("lower lip shape", &[("lower lip middle elevation", 0.8)]),
    ("upper lip length", &[("upper lip sides elevation", 0.8)]),
    ("lower lip length", &[("lower lip sides elevation", 0.8)]),
    ("upper lip notch", &[("upper lip middle size", 0.5)]),
    ("lower lip notch", &[("lower lip middle size", 0.5)]),
    ("mouth pitch", &[("mouth sides elevation", -1.0)]), // 15712 LOOKED: mouth sides elevation + = corners down
    // Jaws
    ("chin width", &[("chin width", 1.0)]),
    ("chin height", &[("chin height", 1.0)]),
    ("chin length", &[("chin elevation", -0.8), ("chin depth", 0.3)]),
    ("chin shape", &[("chin dimple", -2.0), ("chin width", -0.4)]),
    ("doublechin", &[("double chin depth", 0.8), ("double chin width", 0.5)]),
    ("jaw width", &[("jaw spacing", 1.0)]),
    // Cheeks
    ("cheekbone size", &[("cheekbones size", 1.0)]),
    ("cheekbone height", &[("cheekbones elevation", 1.0)]),
    ("cheek fatness", &[("cheeks depth", 0.6), ("cheeks spacing", 0.6), ("jowls spacing", 0.4)]),
    ("jowls", &[("jowls depth", 0.6), ("jowls elevation", -0.6)]),
    // Ears
    ("ear height", &[("ears height", 1.0)]),
    ("ear tip", &[("tips size", 0.8), ("tips elevation", 0.4)]),
    ("ear width", &[("ears width", 1.0)]),
    ("ear yaw", &[("ears yaw", 1.0)]),
    ("ear depth", &[("ears spacing", 0.8)]),
    ("ear elevation", &[("ears elevation", 1.0)]),
    ("ear longitude", &[("ears depth", -1.0)]),
    ("ear pitch", &[("ears pitch", 1.0)]),
    ("ear roll", &[("ears roll", 1.0)]),
    ("ear lobe", &[("lobes size", 0.7), ("lobes elevation", -0.5)]),
    ("ear inside", &[("ears length", 0.6)]),
    ("ear curve", &[("tips spacing", 0.8)]),
];

/// SR2 sliders whose neutral value is 0 (one-sided, Initial 0); every other face slider is .5 (VERIFIED dump).
const ZERO_BASED: [&str; 1] = ["chin dimple"];

/// Gain on every face delta (STILWATER_HEAD158_GAIN, default 1 = SR1 slider end -> SR2 slider end).
fn gain() -> f32 {
    static G: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *G.get_or_init(|| std::env::var("STILWATER_HEAD158_GAIN").ok().and_then(|s| s.trim().parse().ok()).unwrap_or(1.0))
}

/// SR2 face sliders of an SR1 look (only those away from neutral).
pub(crate) fn face_sliders(look: &PlayerLook) -> Vec<(String, f32)> {
    let mut acc: Vec<(&str, f32)> = Vec::new();
    let g = gain();
    for (sr1, outs) in FACE {
        let v = look.get(sr1).unwrap_or(0.5).clamp(0.0, 1.0);
        let d = v - 0.5;
        if d.abs() < 1e-4 { continue; }
        for (sr2, k) in outs.iter() {
            match acc.iter_mut().find(|a| a.0 == *sr2) {
                Some(a) => a.1 += g * k * d,
                None => acc.push((sr2, g * k * d)),
            }
        }
    }
    acc.into_iter()
        .filter(|a| a.1.abs() > 1e-3)
        .map(|(n, d)| {
            let base = if ZERO_BASED.contains(&n) { 0.0 } else { 0.5 };
            (n.to_string(), (base + d).clamp(0.0, 1.0))
        })
        .filter(|(n, v)| !(ZERO_BASED.contains(&n.as_str()) && *v < 1e-3))
        .collect()
}

/// SR1 head hair -> retail SR2 female 'head hair' item ("-" = bald). GUESSED pairing by look; VERIFIED item names.
const HAIR: [(&str, &str); 21] = [
    ("afro", "female curly 4"),
    ("combed back and long", "female long straight 2"),
    ("combed forward", "female short parted middle 2"),
    ("spiked up in middle", "spiky punk 2"),
    ("liberty spikes", "spiky punk 3"),
    ("mullet", "female messy hair 1"),
    ("shaggy", "female long wavy 2"),
    ("short clippered", "female short 2"),
    ("slicked back, clipped sides", "female bun 1"),
    ("slicked back, shaved sides", "female bun 2"),
    ("slicked back, stubble sides", "female updo 1"),
    ("spiked", "female short parted left 6"),
    ("stubble", "female short parted left 1"),
    ("fuzz", "female shorts dreads"),
    ("corn rows", "female corn rows"),
    ("curley mohawk, fuzz sides", "female tribal hair 2"),
    ("curley mohawk, shaved sides", "female tribal hair 3"),
    ("curley mohawk, striped sides", "female tribal hair 4"),
    ("pony tail", "female ponytail 1"),
    ("bowl cut", "female short parted middle 1"),
    ("widows peak", "female done up 1"),
];

fn norm(s: &str) -> String {
    s.chars().filter(|c| *c != '\'').collect::<String>().trim().to_ascii_lowercase()
}

pub(crate) fn hair_of(sr1: &str) -> String {
    if let Some(i) = sr1.trim().strip_prefix("sr2:") { return i.trim().to_string(); } // barber: retail SR2 item as is
    let n = norm(sr1);
    if n.is_empty() || n == "none" { return "-".into(); }
    HAIR.iter().find(|h| h.0 == n).map(|h| h.1.to_string()).unwrap_or_default() // unknown = the preset's hair
}

/// SR1 hair colour name -> SR2 player_creation_hair_color row (VERIFIED names).
pub(crate) fn hair_colour_of(sr1: &str) -> String {
    let n = norm(sr1);
    let m = match n.as_str() {
        "" => "",
        "black" => "Black",
        "brunette" => "Brunette",
        "auburn" => "Auburn",
        "light brown" => "Light Brown",
        "redhead" => "Redhead",
        "strawberry blonde" => "Strawberry Blonde",
        "blonde" => "Blonde",
        "bleached" | "bleached blonde" => "Bleached Blonde",
        "white" => "White",
        "gray" | "grey" => "Gray",
        "red" => "Bright Red",
        "orange" => "Bright Orange",
        "green" => "Bright Green",
        "blue" => "Bright Blue",
        "purple" => "Bright Purple",
        "pink" => "Bright Pink",
        "yellow" => "Bright Yellow",
        _ => "",
    };
    m.to_string()
}

/// SR1 eyebrows N -> retail SR2 female eyebrows item (GUESSED order), "" = none.
pub(crate) fn eyebrows_of(sr1: &str) -> Option<&'static str> {
    let n = norm(sr1);
    if n.is_empty() { return None; }
    let num: u32 = n.rsplit(' ').next().and_then(|x| x.parse().ok()).unwrap_or(1);
    Some(match num {
        2 => "female eyebrows 2",
        3 => "female eyebrows 3",
        4 => "female thin eyebrows 1",
        5 => "female thin eyebrows 2",
        6 => "female tribal eyebrows 1",
        _ => "female eyebrows 1",
    })
}

/// SR1 eye colour (pc_eyeballs variant) -> SR2 'human eyes' variant.
pub(crate) fn eye_of(sr1: &str) -> String {
    let n = norm(sr1);
    let c = n.strip_prefix("eyes_").unwrap_or(&n);
    match c {
        "blue" | "darkblue" => "blue",
        "brown" => "brown",
        "darkbrown" | "dark brown" => "dark brown",
        "gray" | "grey" => "gray",
        "green" => "green",
        "hazel" => "hazel",
        "amber" => "amber",
        _ => "",
    }
    .to_string()
}

/// SR1 SKIN (saturation, luminosity) -> retail SR2 skin row of the race.
pub(crate) fn skin_of(race: Race, sat: f32, lum: f32) -> String {
    // (family 0=A 1=B 2=C, shade 1..6, SR1 default saturation, luminosity) per race; families/shades VERIFIED retail
    // female presets, SR1 defaults = creator RACE_SKIN (GUESSED there).
    let (f0, s0, sat0, lum0) = match race {
        Race::White => (1i32, 1i32, 0.5f32, 0.5f32),
        Race::Black => (1, 5, 0.62, 0.17),
        Race::Hispanic => (1, 3, 0.55, 0.38),
        Race::Asian => (2, 1, 0.47, 0.45),
    };
    let shade = (s0 + ((lum0 - lum) * 12.0).round() as i32).clamp(1, 6);
    let fam = (f0 - ((sat - sat0) / 0.15).round() as i32).clamp(0, 2);
    format!("skin_{}{}", ["A", "B", "C"][fam as usize], shade)
}

/// fem157 hook: put the SR1 head of `look` on the female SR2 look `l` (preset stays female_<race>).
pub(crate) fn apply(look: &PlayerLook, l: &mut Sr2Look) {
    if !on() { return; }
    l.sliders.extend(face_sliders(look));
    let sat = look.get("saturation").unwrap_or(0.5);
    let lum = look.get("luminosity").unwrap_or(0.5);
    l.skin = skin_of(look.race(), sat, lum);
    l.hair = hair_of(&look.hair);
    l.hair_color = hair_colour_of(&look.hair_colour);
    let mut facial: Vec<String> = Vec::new();
    if let Some(b) = eyebrows_of(&look.eyebrows) { facial.push(b.into()); }
    facial.push("female eyelashes".into());
    l.facial = Some(facial);
    l.eye = eye_of(&look.eye_colour);
    log::info!("head158: female head from SR1 look: skin {} hair '{}' ({}) eyes '{}' facial {:?}, {} face sliders", l.skin, l.hair, l.hair_color, l.eye, l.facial, l.sliders.len());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn head158_race_default_skin_is_retail_preset() {
        assert_eq!(skin_of(Race::White, 0.5, 0.5), "skin_B1");
        assert_eq!(skin_of(Race::Black, 0.62, 0.17), "skin_B5");
        assert_eq!(skin_of(Race::Hispanic, 0.55, 0.38), "skin_B3");
        assert_eq!(skin_of(Race::Asian, 0.47, 0.45), "skin_C1");
        assert_eq!(skin_of(Race::White, 0.5, 0.0), "skin_B6");
        assert_eq!(skin_of(Race::White, 1.0, 0.5), "skin_A1");
    }

    #[test]
    fn head158_face_neutral_and_mapped() {
        let mut l = PlayerLook::default();
        assert!(face_sliders(&l).is_empty());
        l.set("chin width", 1.0);
        l.set("chin shape", 0.0);
        let f = face_sliders(&l);
        let get = |n: &str| f.iter().find(|x| x.0 == n).map(|x| x.1);
        assert_eq!(get("chin dimple"), Some(1.0));
        assert!((get("chin width").unwrap() - 1.0).abs() < 1e-5); // .5 + .5 + .2 clamped
    }

    #[test]
    fn head158_hair_colour_eyes() {
        assert_eq!(hair_of(""), "-");
        assert_eq!(hair_of("pony tail"), "female ponytail 1");
        assert_eq!(hair_of("sr2:female braids 1"), "female braids 1");
        assert_eq!(hair_colour_of("Bleached"), "Bleached Blonde");
        assert_eq!(hair_colour_of("Light Brown"), "Light Brown");
        assert_eq!(eye_of("eyes_darkbrown"), "dark brown");
        assert_eq!(eyebrows_of("eyebrows 4"), Some("female thin eyebrows 1"));
    }
}
