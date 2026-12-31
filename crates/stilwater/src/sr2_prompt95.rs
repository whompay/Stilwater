// SPDX-License-Identifier: Apache-2.0
//! prompt95 (session 95): retail prompt look. Probe for the retail store/shop interaction string (static_US.le_strings
//! values + sr2_pc.exe HUD_* keys with their default English text). The prompt drawing itself lives in sr2_vint.rs
//! (key_imgs95: inline ui_ctrl_PC_key_* icons) and sr2_story64.rs (next95). New file, owner prompt95.

/// prompt95: retail store counter prompt. RETAIL (probe3, static_US.le_strings): use triggers are 'Press %ls to %ls'
/// (0x3f7b1c7a = exe HUD_PRESS_BLANK_TO_BLANK, like HUD_CRIB_CUSTOMIZE 'customize your crib' / TRIGGER_FOOD 'purchase food')
/// with a verb phrase; store phrases found: 'purchase clothing' 0x2b7a1da9, 'purchase jewelry' 0x53b52738, 'get a tattoo'
/// 0xdc0a0318, 'purchase weapons' 0x5f03c9fe, 'purchase food' 0x9e875ab5 (= Stores_text TRIGGER_FOOD), 'purchase music'
/// 0x9becbf82, 'purchase a new vehicle' 0x8837326e, 'purchase items' 0x797bac4a, 'talk to the clerk' 0x71d86b95.
/// GUESSED: which phrase goes with which store kind (by meaning; only TRIGGER_FOOD has a known key), liquor/club = 'purchase
/// items', plastic surgeon = 'talk to the clerk'. Same conditions as prompt94 (at a counter, no store screen open).
pub(crate) fn store95(strings: &std::collections::HashMap<u32, String>) -> Option<String> {
    if !crate::sr2_vint::prompt95_on() { return None; }
    crate::sr2_store67::prompt94()?;
    let kind = crate::sr2_store67::near_kind95().or_else(crate::sr2_shop87::near_action95)?;
    let verb: u32 = match kind.as_str() {
        "clothing store" => 0x2b7a1da9,
        "jewelry store" => 0x53b52738,
        "tattoo parlor" => 0xdc0a0318,
        "weapon store" | "melee weapon store" => 0x5f03c9fe,
        "freckle bitches" | "charred hard burgers" | "company of gyros" | "hot coffee" | "phuc mi phuc yue" => 0x9e875ab5,
        "liquor store" | "night club" => 0x797bac4a,
        "music store" => 0x9becbf82,
        "car dealership" => 0x8837326e,
        "plastic surgeon" => 0x71d86b95,
        _ => return None,
    };
    let verb = strings.get(&verb)?;
    let fmt = strings.get(&0x3f7b1c7a).cloned().unwrap_or_else(|| "Press %ls to %ls".into());
    Some(fmt.replacen("%ls", "{ACTION_IMG}", 1).replacen("%ls", verb, 1))
}

#[cfg(test)]
mod tests {
    /// prompt95: dump retail strings that look like interaction prompts -> _engine_scratch/s95/prompt95/probe.txt
    #[test]
    #[ignore]
    fn prompt95_probe() {
        let mut out = String::new();
        let words = ["%ls", "%s", "shop", "store", "browse", "purchase", "clothing", "buy ", "to buy", "to enter", "to talk", "to use", "to interact", "press"];
        if let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() {
            for f in ["static_US.le_strings", "platform_PC_US.le_strings"] {
                let mut m = std::collections::HashMap::new();
                if let Some(d) = inst.read(f) { crate::sr2_cutscene::load_le_strings(&d, &mut m); }
                out.push_str(&format!("LE {f} {} strings\n", m.len()));
                let mut v: Vec<(&u32, &String)> = m.iter().collect();
                v.sort_by_key(|x| x.1.clone());
                for (k, s) in v {
                    let l = s.to_ascii_lowercase();
                    if s.len() < 160 && words.iter().any(|w| l.contains(w)) { out.push_str(&format!("L {f} 0x{k:08x} {s:?}\n")); }
                }
            }
        }
        if let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() && let Ok(d) = std::fs::read(dir.join("sr2_pc.exe")) {
            let mut strs: Vec<(usize, String)> = Vec::new();
            let mut s = 0;
            for i in 0..=d.len() {
                let ok = i < d.len() && (d[i].is_ascii_graphic() || d[i] == b' ');
                if ok { continue; }
                if i - s >= 3 && i - s < 200 { strs.push((s, String::from_utf8_lossy(&d[s..i]).to_string())); }
                s = i + 1;
            }
            let crc = sr_formats::sr2_charmesh::sr2_name_crc;
            for (i, (o, t)) in strs.iter().enumerate() {
                let l = t.to_ascii_lowercase();
                let key = t.starts_with("HUD_") || t.starts_with("STORE_") || t.starts_with("SHOP_") || t.contains("_MESSAGE") || t.contains("PROMPT");
                if key {
                    let nb: Vec<&str> = strs[i + 1..(i + 3).min(strs.len())].iter().map(|x| x.1.as_str()).collect();
                    out.push_str(&format!("X @{o} {t:?} crc 0x{:08x} next {nb:?}\n", crc(t)));
                } else if t.len() < 120 && (l.contains("press %") || (l.contains("shop") && l.contains(' ')) || (l.contains("store") && l.contains(' ') && l.len() < 60)) {
                    out.push_str(&format!("T @{o} {t:?}\n"));
                }
            }
        }
        let _ = std::fs::create_dir_all("../../_engine_scratch/s95/prompt95");
        let _ = std::fs::write("../../_engine_scratch/s95/prompt95/probe.txt", &out);
        println!("prompt95 probe: {} lines", out.lines().count());
    }
    /// prompt95: exe UPPER_CASE keys whose crc is a static_US.le_strings id (key -> localized text), store/trigger related,
    /// + exe string windows around HUD_PRESS_BLANK_TO_BLANK / HUD_CRIB_CUSTOMIZE -> _engine_scratch/s95/prompt95/probe2.txt
    #[test]
    #[ignore]
    fn prompt95_probe2() {
        let mut out = String::new();
        let mut m = std::collections::HashMap::new();
        if let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() {
            for f in ["static_US.le_strings", "platform_PC_US.le_strings"] { if let Some(d) = inst.read(f) { crate::sr2_cutscene::load_le_strings(&d, &mut m); } }
        }
        let crc = sr_formats::sr2_charmesh::sr2_name_crc;
        if let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() && let Ok(d) = std::fs::read(dir.join("sr2_pc.exe")) {
            let mut strs: Vec<(usize, String)> = Vec::new();
            let mut s = 0;
            for i in 0..=d.len() {
                let ok = i < d.len() && (d[i].is_ascii_graphic() || d[i] == b' ');
                if ok { continue; }
                if i - s >= 3 && i - s < 200 { strs.push((s, String::from_utf8_lossy(&d[s..i]).to_string())); }
                s = i + 1;
            }
            for (o, t) in &strs {
                if t.len() >= 5 && t.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') && let Some(v) = m.get(&crc(t)) {
                    let k = ["TRIGGER", "STORE", "SHOP", "USE_", "HUD_", "PRESS", "CLOTH", "BUY", "BROWSE", "CUST", "MESSAGE"].iter().any(|w| t.contains(w));
                    if k { out.push_str(&format!("K @{o} {t} = {v:?}\n")); }
                }
            }
            for anchor in ["HUD_PRESS_BLANK_TO_BLANK", "HUD_CRIB_CUSTOMIZE", "USE_TRIGGER_GANG_CUSTOMIZE"] {
                let Some(ix) = strs.iter().position(|(_, t)| t == anchor) else { out.push_str(&format!("NOANCHOR {anchor}\n")); continue };
                out.push_str(&format!("ANCHOR {anchor}\n"));
                for (o, t) in &strs[ix.saturating_sub(40)..(ix + 60).min(strs.len())] { out.push_str(&format!("  @{o} {t:?}{}\n", m.get(&crc(t)).map(|v| format!(" = {v:?}")).unwrap_or_default())); }
            }
        }
        let _ = std::fs::create_dir_all("../../_engine_scratch/s95/prompt95");
        let _ = std::fs::write("../../_engine_scratch/s95/prompt95/probe2.txt", &out);
        println!("prompt95 probe2: {} lines", out.lines().count());
    }
    /// prompt95: every le_strings value that starts lowercase (use-trigger verb phrases for 'Press %ls to %ls') + every exe key -> lowercase value
    #[test]
    #[ignore]
    fn prompt95_probe3() {
        let mut out = String::new();
        let mut m = std::collections::HashMap::new();
        if let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() {
            for f in ["static_US.le_strings", "platform_PC_US.le_strings"] { if let Some(d) = inst.read(f) { crate::sr2_cutscene::load_le_strings(&d, &mut m); } }
        }
        let mut v: Vec<(&u32, &String)> = m.iter().filter(|(_, s)| s.chars().next().is_some_and(|c| c.is_ascii_lowercase()) && s.len() < 70).collect();
        v.sort_by_key(|x| x.1.clone());
        for (k, s) in v { out.push_str(&format!("V 0x{k:08x} {s:?}\n")); }
        let crc = sr_formats::sr2_charmesh::sr2_name_crc;
        if let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() && let Ok(d) = std::fs::read(dir.join("sr2_pc.exe")) {
            let mut s = 0;
            for i in 0..=d.len() {
                let ok = i < d.len() && (d[i].is_ascii_graphic() || d[i] == b' ');
                if ok { continue; }
                if i - s >= 5 && i - s < 80 {
                    let t = String::from_utf8_lossy(&d[s..i]).to_string();
                    if t.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') && let Some(v) = m.get(&crc(&t)) && v.chars().next().is_some_and(|c| c.is_ascii_lowercase()) { out.push_str(&format!("K @{s} {t} = {v:?}\n")); }
                }
                s = i + 1;
            }
        }
        let _ = std::fs::create_dir_all("../../_engine_scratch/s95/prompt95");
        let _ = std::fs::write("../../_engine_scratch/s95/prompt95/probe3.txt", &out);
        println!("prompt95 probe3: {} lines", out.lines().count());
    }
}
