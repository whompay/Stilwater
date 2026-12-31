// SPDX-License-Identifier: Apache-2.0
//! door65: SR2 doors are USED, not pushed (USER s64: "Doors should be a PROMPT to open, not walk-into-to-open").
//! Retail evidence (static_US.le_strings, VERIFIED text): 0x81346ebd "Press %ls to open the door" (the exe's action-prompt
//! family: "Press %ls to enter vehicle driver seat", "Press %ls to grab the gurney", ...), shown in the HUD help region
//! (hud_msg.lua HUD_REGION_HELP); tss01.lua: "The initial doors the player(s) have to interact with" + door_message_override.
//! %ls = the bound key of the action control (ACTION_IMG -> [E], sr2_vint::key_imgs62, GUESSED PC bind).
//! STILWATER_DOOR65=0 = door63 behaviour (walk into a door -> it swings open).

use std::sync::atomic::{AtomicU32, Ordering};

pub(crate) fn on65() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::sr2_door61::on63() && std::env::var("STILWATER_DOOR65").map_or(true, |v| v.trim() != "0"))
}

/// door65: level-object record flags word (@64 of the 80-byte record, sr2_door61::door_records). VERIFIED pattern over the
/// 81 door-shaped leaves of sr2_intsrmisprison(02): 0x2000 set on every door the tss01 script drives (JailDoor08/28/32/47/53,
/// FDoor03/05/08/10, FDoor04 0x08822000) and the other FDoor/JailDoor leaves (0x08022000); clear on Prison_CellDoorNN
/// (0x08020000), FDoor11/12 (0x18000000), FDoor13/14/18 (0x08000000), FDoor19/30/31/32 (0x0880_0000 / 0x1880_0000).
/// Meaning 'usable door' = inference (no exe decode); records with 0x2000 also carry a 16-bit index @76 (0x24 hinged FDoors,
/// 0x01 JailDoors), records without it have 0xffff there.
pub(crate) const USABLE_FLAG: u32 = 0x2000;
pub(crate) fn usable(flags: u32) -> bool { flags & USABLE_FLAG != 0 }
/// door65: a leaf the player / npcs can never open (script door_open still can). STILWATER_DOOR65=0 = all leaves usable.
pub(crate) fn fixed(flags: u32) -> bool { on65() && !usable(flags) }

/// retail le_strings hash of "Press %ls to open the door" (VERIFIED in static_US.le_strings)
pub(crate) const OPEN_DOOR_PROMPT: u32 = 0x8134_6ebd;
/// prompt range (m, horizontal distance player -> leaf) = door63 INTERACT63 (GUESSED: retail action radius not found)
pub(crate) const PROMPT_REACH: f32 = 1.5;
/// player must face the leaf: cos of the max angle between facing and the direction to the leaf (GUESSED ~70 deg)
pub(crate) const FACE_COS: f32 = 0.34;

/// le_strings hash of the prompt to show this frame (0 = none). Written by Doors61::frame, read by the SR2 HUD.
static PROMPT: AtomicU32 = AtomicU32::new(0);
pub(crate) fn set_prompt(h: u32) { PROMPT.store(h, Ordering::Relaxed); }
/// door65: the open-door prompt is on screen (QA user reacts to it)
pub(crate) fn prompt_on() -> bool { on65() && PROMPT.load(Ordering::Relaxed) != 0 }

/// door65: prompt text for the HUD help region ('%ls' -> {ACTION_IMG}, which sr2_vint::key_imgs62 turns into the key).
pub(crate) fn prompt_text(strings: &std::collections::HashMap<u32, String>) -> Option<String> {
    if !on65() { return None; }
    let h = PROMPT.load(Ordering::Relaxed);
    if h == 0 { return None; }
    let s = strings.get(&h).cloned().unwrap_or_else(|| "Press %ls to open the door".into());
    Some(s.replacen("%ls", "{ACTION_IMG}", 1))
}

#[cfg(test)]
mod tests {
    /// door65: retail evidence dump: prompt strings + the exe's strings that name doors / action prompts / PC binds.
    #[test]
    #[ignore]
    fn door65_probe() {
        let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() else { println!("door65 probe: no install"); return };
        println!("door65 probe: install {}", dir.display());
        let mut out = String::new();
        let crc = sr_formats::sr2_charmesh::sr2_name_crc;
        let want: &[(u32, &str)] = &[(0x81346ebd, "open the door"), (0x6f39c3ad, "kick open the door"), (0x29eda9dc, "open door"), (0xf6dbbca5, "unlock door"), (0x63a39f91, "unlock door 2"), (0x3f7b1c7a, "Press %ls to %ls"), (0x70ee388a, "door is locked")];
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let p = e.path();
                let n = p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
                if !(n.ends_with(".exe") || n.ends_with(".dll") || n.ends_with(".ini") || n.ends_with(".cfg") || n.ends_with(".xtbl") || n.ends_with(".txt")) { continue; }
                out.push_str(&format!("FILE {n} {}\n", e.metadata().map(|m| m.len()).unwrap_or(0)));
                let Ok(d) = std::fs::read(&p) else { continue };
                if n.ends_with(".ini") || n.ends_with(".cfg") || n.ends_with(".txt") { out.push_str(&String::from_utf8_lossy(&d[..d.len().min(4000)])); out.push('\n'); continue; }
                let mut s = 0;
                let mut hits = 0;
                for i in 0..=d.len() {
                    let ok = i < d.len() && (d[i].is_ascii_graphic() || d[i] == b' ');
                    if ok { continue; }
                    if i - s >= 4 && i - s < 96 {
                        let t = String::from_utf8_lossy(&d[s..i]).to_string();
                        let l = t.to_ascii_lowercase();
                        let h = crc(&t);
                        if let Some((_, w)) = want.iter().find(|(x, _)| *x == h) { out.push_str(&format!("KEYMATCH {n} @{s} {t:?} -> {w}\n")); }
                        if hits < 3000 && (l.contains("door") || l.contains("action_prompt") || l.contains("prompt") || (l.contains("action") && l.len() < 40) || l.contains("key_e") || l.contains("bind")) {
                            out.push_str(&format!("S {n} @{s} {t:?}\n"));
                            hits += 1;
                        }
                    }
                    s = i + 1;
                }
            }
        }
        // vpp members about controls / binds / doors
        if let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() {
            for v in &inst.vpps {
                let vn = v.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                for e in &v.entries {
                    let n = e.name.to_ascii_lowercase();
                    if ["control", "bind", "input", "door", "keyboard", "action"].iter().any(|k| n.contains(k)) { out.push_str(&format!("VPP {vn} {} {}\n", e.name, e.size)); }
                }
            }
        }
        let _ = std::fs::create_dir_all("../../_engine_scratch/s65/door65");
        let _ = std::fs::write("../../_engine_scratch/s65/door65/probe.txt", &out);
        println!("door65 probe: {} lines", out.lines().count());
    }

    /// door65 follow-up: readme controls section, exe strings around door/flag/control anchors, uppercase ACTION ids.
    #[test]
    #[ignore]
    fn door65_probe2() {
        let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() else { println!("door65 probe2: no install"); return };
        let mut out = String::new();
        if let Ok(r) = std::fs::read(dir.join("readmeen.txt")) { let t = String::from_utf8_lossy(&r).to_string(); if let Some(i) = t.find("2.2.2 Controls") { out.push_str("README\n"); out.push_str(&t[i..(i + 6000).min(t.len())]); out.push('\n'); } }
        let Ok(d) = std::fs::read(dir.join("sr2_pc.exe")) else { return };
        let mut strs: Vec<(usize, String)> = Vec::new();
        let mut s = 0;
        for i in 0..=d.len() {
            let ok = i < d.len() && (d[i].is_ascii_graphic() || d[i] == b' ');
            if ok { continue; }
            if i - s >= 3 && i - s < 120 { strs.push((s, String::from_utf8_lossy(&d[s..i]).to_string())); }
            s = i + 1;
        }
        for (o, t) in &strs { if t.contains("ACTION") || t.starts_with("CBA_") || t.contains("Control_") { out.push_str(&format!("U @{o} {t:?}\n")); } }
        for anchor in ["+VerticalDoor", "door open push", "HUD_OPEN_DOOR_MESSAGE", "interacting with door %d", "@@icon_kickdoor", "DoorName", "Door_name", "door_event", "Open_Doors_Automatically", "Front_Door_Trigger"] {
            let Some(&(ao, _)) = strs.iter().find(|(_, t)| t == anchor) else { continue };
            out.push_str(&format!("ANCHOR {anchor} @{ao}\n"));
            for (o, t) in strs.iter().filter(|(o, _)| *o + 1500 > ao && *o < ao + 1500) { out.push_str(&format!("  @{o} {t:?}\n")); }
        }
        let _ = std::fs::create_dir_all("../../_engine_scratch/s65/door65");
        let _ = std::fs::write("../../_engine_scratch/s65/door65/probe2.txt", &out);
        println!("door65 probe2: {} lines", out.lines().count());
    }
}
