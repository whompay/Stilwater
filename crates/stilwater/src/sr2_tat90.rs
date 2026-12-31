//! tat90: SR2 tattoos on the player body (STILWATER_TAT90, default ON, =0 old).
//! Retail: tattoos are customization_items.xtbl items in body-region slots (left upper arm .. entire body), each a
//! cmDec<region>_<name>.cmesh_pc decal mesh with a BBTattoo1 variant material (ink mask Decal_Map_1, ink colour c24,
//! opacity c25.x). They live in Sr2Look.clothes (saved per save by save89 as 'wear=<item>@<variant>' lines) and are
//! built by sr2_player::build_body like clothes, skinned to the body, drawn by sr2_assets 'bb-tattoo1' (render55/look71
//! multiply decal).
//! tat90 adds: (1) a tattoo is only replaced by one of the SAME slot (retail one tattoo per region; clothing items never
//! remove a tattoo, a tattoo never removes clothing); (2) strip90: try-on / QA option that hides the clothes covering the
//! tattoo regions (store90 tattoo store: crate::sr2_tat90::set_strip90(1) while the store is open, 0 on exit, then
//! re-set the look so the body rebuilds); (3) QA verbs; (4) a build log of the tattoo meshes.
use std::sync::atomic::{AtomicU8, Ordering};

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_TAT90").map_or(true, |v| v.trim() != "0"))
}

/// customization_items Slot values of the tattoo decals (same list as sr2_wear TATTOO_SLOTS).
pub(crate) const SLOTS90: [&str; 21] = ["left upper arm", "right upper arm", "left forearm", "right forearm", "entire left arm", "entire right arm", "left hand", "right hand", "chest", "stomach", "entire front", "upper back", "lower back", "entire back", "back of neck", "front of neck", "left shin", "right shin", "entire face", "forehead", "entire body"];
pub(crate) fn is_tattoo_slot(slot: &str) -> bool { SLOTS90.iter().any(|s| s.eq_ignore_ascii_case(slot.trim())) }

static STRIP: AtomicU8 = AtomicU8::new(0);
/// tat90: 0 = normal, 1 = hide torso clothes (suit/coat/overshirt/undershirt + gloves), 2 = also bottoms/socks/shoes
/// (shins). Takes effect at the next body build (call player.set_look again / any look change).
pub(crate) fn set_strip90(level: u8) { STRIP.store(level, Ordering::Relaxed); }
pub(crate) fn strip90() -> u8 { if on() { STRIP.load(Ordering::Relaxed) } else { 0 } }

/// tat90: slots hidden by strip level `lv`.
pub(crate) fn stripped(slot: &str, lv: u8) -> bool {
    let s = slot.to_ascii_lowercase();
    (lv >= 1 && matches!(s.as_str(), "suit" | "coat" | "overshirt" | "undershirt" | "gloves"))
        || (lv >= 2 && matches!(s.as_str(), "bottoms" | "socks" | "shoes" | "belt"))
}

/// tat90: apply the strip level to a built outfit. Female: a retail 'bra' slot item is added when none is worn ("women's bra 1";
/// GUESSED: retail try-on look for women not checked). Returns a log string.
pub(crate) fn strip_outfit(outfit: &mut Vec<crate::sr2_wear::Worn>, items: &[crate::sr2_wear::CustItem], female: bool, lv: u8) -> String {
    if lv == 0 { return String::new(); }
    let before: Vec<String> = outfit.iter().map(|w| w.item.clone()).collect();
    let mut top: Option<crate::sr2_wear::Worn> = None;
    if female && !outfit.iter().any(|w| w.slot == "bra") {
        // retail slot 'bra' (customization_items: "women's bra 1", "women's designer bra", ...)
        let b = items.iter().find(|i| i.slot.eq_ignore_ascii_case("bra") && i.name.eq_ignore_ascii_case("women's bra 1")).or_else(|| items.iter().find(|i| i.slot.eq_ignore_ascii_case("bra")));
        top = b.map(|it| crate::sr2_wear::Worn { item: it.name.clone(), mesh: String::new(), variant: String::new(), colors: it.default_colors.clone(), slot: "bra".into() });
    }
    outfit.retain(|w| !stripped(&w.slot, lv));
    if let Some(t) = top { outfit.push(t); }
    format!("strip {lv} female {female}: {before:?} -> {:?}", outfit.iter().map(|w| w.item.as_str()).collect::<Vec<_>>())
}

/// tat90: strip a look's text form is unchanged - strip only affects the build (never saved).
/// QA verbs (STILWATER_GAMESEL56_QA tokens; spaces in item names as '_', items separated by ';'):
///  tat90=<item>;<item>  add these tattoos to the running look (replacing the same slot)
///  tat90clear           remove every tattoo from the look
///  tat90strip=N         strip level (see set_strip90), rebuilds the body
///  tat90face=DEG        turn the player DEG degrees (camera snaps behind -> back / front views)
pub(crate) fn qa90(k: &str, map: Option<&mut crate::sr2_map::WalkMap>) -> bool {
    if !k.starts_with("tat90") { return false; }
    let Some(m) = map else { log::info!("tat90 QA {k}: no SR2 map"); return true };
    let cur = m.player.look().cloned().unwrap_or_else(crate::sr2_player::load_look);
    let items = sr_formats::sr2_tables::Sr2Install::find_default().map(|i| crate::sr2_wear::load_items(&i)).unwrap_or_default();
    let norm = |s: &str| s.replace('_', " ").to_ascii_lowercase();
    let mut look = cur.clone();
    if let Some(list) = k.strip_prefix("tat90=") {
        for want in list.split(';').filter(|s| !s.is_empty()) {
            let Some(it) = items.iter().find(|i| norm(&i.name) == norm(want)) else { log::warn!("tat90 QA: no item '{want}'"); continue };
            look.clothes.retain(|(n, _)| !items.iter().any(|j| j.name.eq_ignore_ascii_case(n) && j.slot.eq_ignore_ascii_case(&it.slot)));
            look.clothes.push((it.name.clone(), String::new()));
        }
    } else if k == "tat90clear" {
        look.clothes.retain(|(n, _)| !items.iter().any(|j| j.name.eq_ignore_ascii_case(n) && is_tattoo_slot(&j.slot)));
    } else if let Some(v) = k.strip_prefix("tat90strip=") {
        set_strip90(v.trim().parse().unwrap_or(0));
        // force a rebuild: send a different look, then the real one (newest wins in the loader)
        let mut tmp = look.clone();
        tmp.clothes.push(("tat90 rebuild".into(), String::new()));
        m.player.set_look(tmp);
    } else if let Some(v) = k.strip_prefix("tat90face=") {
        let d: f32 = v.trim().parse().unwrap_or(180.0);
        let f = m.player.facing + d.to_radians();
        m.player.facing = f; // camera stays where it is (front view after 180)
        log::info!("tat90 QA face {d}: facing {:.1} deg", f.to_degrees());
        return true;
    }
    log::info!("tat90 QA {k}: look clothes {:?} strip {}", look.clothes, strip90());
    m.player.set_look(look);
    true
}

#[cfg(test)]
mod tests {
    /// tat90: retail tattoo items (wear meshes, VID / obscured lists, variant materials) + ink mask texel range.
    #[test]
    fn tat90_dump() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { eprintln!("tat90: no install - SKIPPED"); return; };
        let items = crate::sr2_wear::load_items(&inst);
        let mut per: std::collections::BTreeMap<String, usize> = Default::default();
        for it in items.iter().filter(|i| super::is_tattoo_slot(&i.slot)) { *per.entry(it.slot.to_ascii_lowercase()).or_default() += 1; }
        eprintln!("tat90 DUMP slots {per:?}");
        let tops: Vec<(String, String)> = items.iter().filter(|i| { let n = i.name.to_ascii_lowercase(); n.contains("bra") || n.contains("bikini") || i.slot.to_ascii_lowercase().contains("under") }).map(|i| (i.name.clone(), i.slot.clone())).collect();
        eprintln!("tat90 DUMP underwear/bra items {tops:?}");
        let want = ["broken chain tattoo left arm", "Chest Dragon 02", "Left Upper Arm Tiger 01", "Right Forearm Snake 01", "Upper Back Wings 02", "Lower Back Wing 01", "Left Shin Dragon 03", "Stomach Wolf 01", "Entire Left Arm Tribal Tattoo 2", "entire back Dragon 06"];
        for w in want {
            let Some(it) = items.iter().find(|i| i.name.eq_ignore_ascii_case(w)) else { eprintln!("tat90 DUMP '{w}' MISSING"); continue };
            for m in &it.wears { eprintln!("tat90 DUMP '{}' slot '{}' wear '{}' mesh {} vids {:?} obscured {:?} obsc_slots {:?}", it.name, it.slot, m.wear, m.mesh, m.vid_list, m.obscured, m.obscured_slots); }
            for v in &it.variants { eprintln!("tat90 DUMP '{}'   variant '{}' ${} materials {:?}", it.name, v.name, v.price, v.materials); }
        }
        for t in ["cmdecxaf_pierce.tga", "cmdecfrc_cards01.tga"] {
            let Some(tx) = crate::sr2_assets::texture(t, &[]) else { eprintln!("tat90 DUMP tex {t} NOT FOUND"); continue };
            let l0 = &tx.levels[0];
            // BC endpoint luminance histogram (RGB565 c0/c1) = coarse texel range
            let mut hist = [0usize; 8];
            let (step, off) = match tx.format { sr_render::TexFormat::Bc1 => (8, 0), sr_render::TexFormat::Bc2 | sr_render::TexFormat::Bc3 => (16, 8), _ => (0, 0) };
            if step > 0 {
                for b in l0.chunks(step) {
                    for e in 0..2 { let c = u16::from_le_bytes([b[off + 2 * e], b[off + 2 * e + 1]]); let r = ((c >> 11) & 31) as f32 / 31.0; let g = ((c >> 5) & 63) as f32 / 63.0; let bb = (c & 31) as f32 / 31.0; let y = 0.3 * r + 0.59 * g + 0.11 * bb; hist[((y * 7.999) as usize).min(7)] += 1; }
                }
            } else {
                for p in l0.chunks(4) { let y = (0.3 * p[0] as f32 + 0.59 * p[1] as f32 + 0.11 * p[2] as f32) / 255.0; hist[((y * 7.999) as usize).min(7)] += 1; }
            }
            eprintln!("tat90 DUMP tex {t} {}x{} {:?} mips {} lum hist (0=black..7=white) {hist:?}", tx.width, tx.height, tx.format, tx.levels.len());
        }
    }
}
