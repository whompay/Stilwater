// SPDX-License-Identifier: Apache-2.0
//! sound61: SR2 PC XACT sound banks (`SDBK`, little-endian, tool v44 / header v43): cue index -> wave indices.
//!
//! VERIFIED on the retail .xsb files (s61 python resolver, every cue of Movement/Animation/Other InMemory/
//! Other Streaming/Weapons/Ambients/SR2_VOC_SP/WM resolves, max wave < bank wave count):
//! header 0x13 simple cue count u16, 0x15 complex count u16, 0x22 simple cue table (5 B: flags, sound
//! offset u32), 0x26 complex table (15 B), 0x4a bank name. audio_boot.idx_map numbers = CUE indices (e.g.
//! SR2_VOC_SP cue 201 CARLOS_TSSP1_TUTORIAL_1 -> wave 200; Movement 94 cues over 285 waves).
//! Sound: flags u8 (bit0 complex), category u16, volume u8 (0xB4 = 0 dB), pitch i16, priority u8, entry
//! length u16 @7; simple: wave u16 @9, bank u8 @11; complex: clip count u8 @9, (+u16 blob if flags & 0x0E),
//! 9-byte clip entries (volume u8, clip offset u32, filter 4 B). Clip: event count u8, events: header u32
//! (id = bits 0..4); id 1/4 PlayWave: wave u16 @8, bank u8 @10, loop count u8 @11 (0xFF on every alarm /
//! prisoner / door loop cue = infinite); id 4 is 19 B, id 1 12 B; other ids (3, 6 = PlayWave variations):
//! table `count u16, flags u16, 0xFFFFFFFF, count x (wave u16, bank u8, weight min u8, weight max u8)`.

#[derive(Clone, Debug, Default)]
pub struct PcCue {
    /// wave indices (variations: pick one)
    pub waves: Vec<u16>,
    /// PlayWave loop count 0xFF (infinite) / > 0
    pub looped: bool,
    /// sound volume byte (0xB4 = 0 dB)
    pub volume: u8,
    /// sound category
    pub category: u16,
    /// audio69: complex cue table entry (15 B: flags u8, offset u32, transition u32, instance limit u8 @9, fade in u16,
    /// fade out u16, instance flags u8 @14 = XACT max-instance behaviour); 0 = none / simple cue (no limit).
    pub instance_limit: u8,
    pub instance_flags: u8,
}

#[derive(Clone, Debug, Default)]
pub struct PcSoundBank {
    pub name: String,
    pub cues: Vec<PcCue>,
}

fn u16_at(d: &[u8], o: usize) -> Option<u16> { d.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]])) }
fn u32_at(d: &[u8], o: usize) -> Option<u32> { d.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])) }

impl PcSoundBank {
    pub fn parse(d: &[u8]) -> Result<Self, String> {
        if d.get(..4) != Some(b"SDBK".as_slice()) { return Err("not an SDBK (LE) sound bank".into()); }
        let ns = u16_at(d, 0x13).ok_or("short")? as usize;
        let nc = u16_at(d, 0x15).ok_or("short")? as usize;
        let simple = u32_at(d, 0x22).ok_or("short")? as usize;
        let cplx = u32_at(d, 0x26).ok_or("short")?;
        let name = d.get(0x4a..0x4a + 64).map(|b| String::from_utf8_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(64)]).to_string()).unwrap_or_default();
        let mut cues = Vec::with_capacity(ns + nc);
        for i in 0..ns {
            let so = u32_at(d, simple + i * 5 + 1).ok_or("simple cue table")? as usize;
            cues.push(sound(d, so).unwrap_or_default());
        }
        if nc > 0 && cplx != u32::MAX {
            for i in 0..nc {
                let at = cplx as usize + i * 15;
                let Some(fl) = d.get(at).copied() else { break };
                let off = u32_at(d, at + 1).unwrap_or(u32::MAX);
                let mut cue = if off == u32::MAX { PcCue::default() } else if fl & 4 != 0 { sound(d, off as usize).unwrap_or_default() } else { variations(d, off as usize).unwrap_or_default() };
                cue.instance_limit = d.get(at + 9).copied().unwrap_or(0); // audio69
                cue.instance_flags = d.get(at + 14).copied().unwrap_or(0); // audio69
                cues.push(cue);
            }
        }
        Ok(Self { name, cues })
    }
}

fn sound(d: &[u8], o: usize) -> Option<PcCue> {
    let fl = *d.get(o)?;
    let mut cue = PcCue { volume: *d.get(o + 3)?, category: u16_at(d, o + 1)?, ..Default::default() };
    if fl & 1 == 0 {
        cue.waves.push(u16_at(d, o + 9)?);
        return Some(cue);
    }
    let nclip = *d.get(o + 9)? as usize;
    let mut at = o + 10;
    if fl & 0x0e != 0 { at += u16_at(d, at)? as usize; }
    for _ in 0..nclip {
        let co = u32_at(d, at + 1)? as usize;
        at += 9;
        let ne = *d.get(co)? as usize;
        let mut cur = co + 1;
        for _ in 0..ne {
            let eid = (u32_at(d, cur)? & 0x1f) as u8;
            if eid == 1 || eid == 4 {
                cue.waves.push(u16_at(d, cur + 8)?);
                if d.get(cur + 11).is_some_and(|&l| l != 0) { cue.looped = true; }
                cur += if eid == 1 { 12 } else { 19 };
                continue;
            }
            let mut found = None;
            let end = (cur + 80).min(d.len().saturating_sub(4));
            let mut a = cur + 8;
            while a < end {
                if d[a..a + 4] == [0xff; 4] && let Some(n) = u16_at(d, a - 4) && (1..=64).contains(&(n as usize)) { found = Some((a + 4, n as usize)); break; }
                a += 1;
            }
            let (t, n) = found?;
            for k in 0..n { cue.waves.push(u16_at(d, t + k * 5)?); }
            cur = t + n * 5;
        }
    }
    Some(cue)
}

fn variations(d: &[u8], o: usize) -> Option<PcCue> {
    let n = u16_at(d, o)? as usize;
    let ty = (u16_at(d, o + 2)? >> 3) & 7;
    let mut cue = PcCue { volume: 0xb4, ..Default::default() };
    let mut cur = o + 8;
    for _ in 0..n.min(64) {
        match ty {
            0 => { cue.waves.push(u16_at(d, cur)?); cur += 5; }
            4 => { cue.waves.push(u16_at(d, cur)?); cur += 3; }
            1 | 3 => {
                let so = u32_at(d, cur)? as usize;
                if let Some(s) = sound(d, so) { cue.looped |= s.looped; cue.waves.extend(s.waves); }
                cur += if ty == 1 { 6 } else { 12 };
            }
            _ => break,
        }
    }
    Some(cue)
}
