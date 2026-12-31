// SPDX-License-Identifier: Apache-2.0
//! sr2audio57: Saints Row 2 PC audio (little-endian XACT `WBND` wave banks, xWMA voice).
//!
//! VERIFIED on retail SR2 PC (SR2_CUTSCENES / SR2_VOC_*): magic `WBND`, tool version 44, header version 42,
//! five (offset, length) segments at 0x0c: bank data (0x34: flags, count, name[64], entry size 24,
//! name size 64, alignment 0x800, compact format, build time), entry metadata (24 bytes: flags_duration,
//! packed format, play offset, play length, loop start, loop length), seek tables, entry names (absent in
//! SR2), wave data. Packed format (XACT ADPCMWAVEFORMAT mini format): tag bits 0..1 (3 = xWMA), channels
//! 2..4, rate 5..22, block-align index 23..30, bit 31. xWMA block align / bytes-per-second come from the
//! XACT tables below (index = low 5 bits / high 3 bits of the block-align field).
//!
//! SR2 banks carry no cue or wave names: the name -> wave index map is the text file
//! `audio_boot.idx_map` in meshes.vpp_pc (`"Bank"\t\tcount` then `\tindex\t\t"NAME"` lines).

use std::collections::HashMap;

/// XACT aWMABlockAlign (index = block-align field & 0x1F).
pub const WMA_BLOCK_ALIGN: [u32; 17] = [929, 1487, 1280, 2230, 8917, 8192, 4459, 5945, 2304, 1536, 1485, 1008, 2731, 4096, 6827, 5462, 1280];
/// XACT aWMAAvgBytesPerSec (index = block-align field >> 5).
pub const WMA_AVG_BYTES: [u32; 7] = [12000, 24000, 4000, 6000, 8000, 20000, 2500];

fn le32(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]))
}

#[derive(Clone, Debug, PartialEq)]
pub struct PcWave {
    pub index: usize,
    pub duration_samples: u32,
    pub tag: u8,
    pub channels: u8,
    pub sample_rate: u32,
    pub align_field: u8,
    pub play_offset: u32,
    pub play_length: u32,
}

impl PcWave {
    pub fn is_xwma(&self) -> bool { self.tag == 3 }
    /// xWMA packet size in bytes.
    pub fn block_align(&self) -> u32 {
        if self.is_xwma() { WMA_BLOCK_ALIGN.get((self.align_field & 0x1f) as usize).copied().unwrap_or(2230) } else { self.align_field as u32 }
    }
    /// xWMA average bytes per second (bit rate / 8).
    pub fn avg_bytes(&self) -> u32 {
        if self.is_xwma() { WMA_AVG_BYTES.get((self.align_field >> 5) as usize).copied().unwrap_or(12000) } else { self.sample_rate * self.channels as u32 * 2 }
    }
    pub fn seconds(&self) -> f32 { self.duration_samples as f32 / self.sample_rate.max(1) as f32 }
}

#[derive(Clone, Debug)]
pub struct PcWaveBank {
    pub name: String,
    pub flags: u32,
    /// Offset of the wave data segment from the start of the .xwb.
    pub data_offset: u64,
    pub waves: Vec<PcWave>,
}

impl PcWaveBank {
    /// Bytes of the .xwb needed by [`PcWaveBank::parse`] (everything before the wave data), from the first
    /// 0x34 bytes. None if not a WBND bank.
    pub fn header_len(first: &[u8]) -> Option<usize> {
        if first.get(..4) != Some(b"WBND".as_slice()) { return None; }
        let data_off = le32(first, 0x0c + 4 * 8)? as usize;
        (data_off > 0x34 && data_off < 64 << 20).then_some(data_off)
    }

    /// Parse the bank header (the whole file or at least [`PcWaveBank::header_len`] bytes).
    pub fn parse(b: &[u8]) -> Result<Self, String> {
        if b.get(..4) != Some(b"WBND".as_slice()) { return Err("not a WBND (SR2 PC) wave bank".into()); }
        let seg = |i: usize| -> Option<(u32, u32)> { Some((le32(b, 0x0c + i * 8)?, le32(b, 0x10 + i * 8)?)) };
        let (bank_off, _) = seg(0).ok_or("short header")?;
        let (meta_off, meta_len) = seg(1).ok_or("short header")?;
        let (data_off, _) = seg(4).ok_or("short header")?;
        let bo = bank_off as usize;
        let flags = le32(b, bo).ok_or("bank data")?;
        let count = le32(b, bo + 4).ok_or("bank data")? as usize;
        let name_raw = b.get(bo + 8..bo + 72).ok_or("bank name")?;
        let name = String::from_utf8_lossy(&name_raw[..name_raw.iter().position(|&c| c == 0).unwrap_or(64)]).into_owned();
        let esize = le32(b, bo + 72).ok_or("entry size")? as usize;
        if esize < 24 || count.checked_mul(esize).is_none_or(|n| n > meta_len as usize) { return Err(format!("bad entry table ({count} x {esize}, {meta_len} bytes)")); }
        let mut waves = Vec::with_capacity(count);
        for i in 0..count {
            let at = meta_off as usize + i * esize;
            let fd = le32(b, at).ok_or("entry past header")?;
            let fmt = le32(b, at + 4).ok_or("entry past header")?;
            waves.push(PcWave {
                index: i,
                duration_samples: fd >> 4,
                tag: (fmt & 3) as u8,
                channels: ((fmt >> 2) & 7) as u8,
                sample_rate: (fmt >> 5) & 0x3ffff,
                align_field: ((fmt >> 23) & 0xff) as u8,
                play_offset: le32(b, at + 8).ok_or("entry")?,
                play_length: le32(b, at + 12).ok_or("entry")?,
            });
        }
        Ok(Self { name, flags, data_offset: data_off as u64, waves })
    }
}

/// `audio_boot.idx_map`: bank name (lower case) -> (wave name upper case -> index).
#[derive(Clone, Debug, Default)]
pub struct IdxMap {
    pub banks: HashMap<String, HashMap<String, usize>>,
}

impl IdxMap {
    pub fn parse(text: &str) -> Self {
        let mut banks: HashMap<String, HashMap<String, usize>> = HashMap::new();
        let mut cur: Option<String> = None;
        for line in text.lines() {
            if line.trim().is_empty() { continue; }
            if !line.starts_with('\t') {
                // "Bank"\t\tcount
                let name = line.split('"').nth(1).map(|s| s.to_ascii_lowercase());
                if let Some(n) = &name { banks.entry(n.clone()).or_default(); }
                cur = name;
                continue;
            }
            let Some(bank) = &cur else { continue };
            let mut it = line.trim().splitn(2, '\t');
            let Some(idx) = it.next().and_then(|v| v.trim().parse::<usize>().ok()) else { continue };
            let Some(nm) = it.next().and_then(|r| r.split('"').nth(1)) else { continue };
            banks.get_mut(bank).map(|m| m.insert(nm.to_ascii_uppercase(), idx));
        }
        Self { banks }
    }
    /// Wave index of `name` (".wav" suffix and case ignored) in `bank`.
    pub fn index(&self, bank: &str, name: &str) -> Option<usize> {
        let n = name.trim();
        let n = n.strip_suffix(".wav").or_else(|| n.strip_suffix(".WAV")).unwrap_or(n);
        self.banks.get(&bank.to_ascii_lowercase())?.get(&n.to_ascii_uppercase()).copied()
    }
}

#[cfg(test)]
mod probe {
    use sr_formats::sr2_vpp::{find_sr2_install, Sr2Vpp};
    use std::io::Write;

    fn out_dir() -> std::path::PathBuf {
        let p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../_engine_scratch/s57/sr2audio57");
        let _ = std::fs::create_dir_all(&p);
        p
    }

    /// sr2audio57: list SR2 install + audio.vpp_pc members, dump small members and xwb heads.
    #[test]
    fn sr2audio57_probe() {
        let Some(dir) = find_sr2_install() else { eprintln!("sr2audio57: no SR2 install - SKIPPED"); return };
        let out = out_dir();
        let mut log = std::fs::File::create(out.join("probe.txt")).unwrap();
        writeln!(log, "install {}", dir.display()).unwrap();
        fn walk(d: &std::path::Path, log: &mut std::fs::File, depth: usize) {
            let Ok(rd) = std::fs::read_dir(d) else { return };
            for e in rd.flatten() {
                let p = e.path();
                let len = e.metadata().map(|m| m.len()).unwrap_or(0);
                writeln!(log, "F {} {}", len, p.display()).unwrap();
                if p.is_dir() && depth < 2 { walk(&p, log, depth + 1); }
            }
        }
        walk(&dir, &mut log, 0);
        for vpp in std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "vpp_pc")) {
            let Ok(v) = Sr2Vpp::open(&vpp) else { writeln!(log, "VPP FAIL {}", vpp.display()).unwrap(); continue };
            let stem = vpp.file_stem().unwrap().to_string_lossy().to_string();
            for e in &v.entries {
                let ext = e.extension().to_ascii_lowercase();
                writeln!(log, "M {} {} {} {} {}", stem, e.name, e.size, e.stored_size, e.offset).unwrap();
                let audioish = matches!(ext.as_str(), "xwb" | "xsb" | "xgs" | "xwb_pc" | "xsb_pc");
                let voiceish = e.name.to_ascii_lowercase().contains("voice") || e.name.to_ascii_lowercase().contains("persona") || e.name.to_ascii_lowercase().contains("cutscene") || e.name.to_ascii_lowercase().contains("audio") || e.name.to_ascii_lowercase().contains("sound");
                let sub = out.join("m").join(&stem);
                if audioish && e.size > 4 << 20 && !e.is_compressed() {
                    // head only (raw read of the first 2 MB)
                    use std::io::{Read, Seek, SeekFrom};
                    let mut f = std::fs::File::open(&vpp).unwrap();
                    f.seek(SeekFrom::Start(e.offset)).unwrap();
                    let mut b = vec![0u8; 2 << 20];
                    f.read_exact(&mut b).unwrap();
                    let _ = std::fs::create_dir_all(&sub);
                    std::fs::write(sub.join(format!("{}.head", e.name)), &b).unwrap();
                } else if (audioish || (voiceish && ext.contains("xtbl")) || ext == "le_strings" && e.name.to_ascii_lowercase().contains("voice")) && e.size <= 8 << 20 {
                    if let Ok(b) = v.read(e) {
                        let _ = std::fs::create_dir_all(&sub);
                        std::fs::write(sub.join(&e.name), &b).unwrap();
                    }
                }
            }
        }
        writeln!(log, "DONE").unwrap();
    }

    /// sr2audio57: copy loose install files (voice_pc index) + the tssp01-01 cutscene xtbl.
    #[test]
    fn sr2audio57_probe2() {
        let Some(dir) = find_sr2_install() else { eprintln!("sr2audio57: no SR2 install - SKIPPED"); return };
        let out = out_dir();
        for f in ["voice_pc", "preload.tbl", "bitmaps_pc", "shaders_pc"] {
            if let Ok(b) = std::fs::read(dir.join(f)) { std::fs::write(out.join(f), &b).unwrap(); }
        }
        if let Ok(v) = Sr2Vpp::open(dir.join("cutscenes.vpp_pc")) {
            for e in &v.entries {
                if e.name.to_ascii_lowercase().starts_with("tssp01") { if let Ok(b) = v.read(e) { std::fs::write(out.join(&e.name), &b).unwrap(); } }
            }
        }
    }

    /// sr2audio57: WBND + idx_map parse check on the dumped retail files.
    #[test]
    fn sr2audio57_parse() {
        let out = out_dir();
        let Ok(head) = std::fs::read(out.join("m/music4/SR2_CUTSCENES.xwb.head")) else { eprintln!("no dump - SKIPPED"); return };
        let b = super::PcWaveBank::parse(&head).unwrap();
        assert_eq!(b.waves.len(), 681);
        let Ok(t) = std::fs::read(out.join("audio_boot.idx_map")) else { return };
        let m = super::IdxMap::parse(&String::from_utf8_lossy(&t));
        let ix: Vec<usize> = (0..9).map(|k| m.index("SR2_CUTSCENES", &format!("CUT_TSSP01_SCENE01_{k}.wav")).unwrap()).collect();
        eprintln!("sr2audio57 parse: {} banks, TSSP01_SCENE01 {:?} secs {:?}", m.banks.len(), ix, ix.iter().map(|&i| b.waves[i].seconds()).collect::<Vec<_>>());
        assert_eq!(ix, vec![140, 141, 142, 143, 236, 372, 224, 470, 454]);
    }

    /// sr2audio57: copy the audio index maps (meshes.vpp_pc *.idx_map).
    #[test]
    fn sr2audio57_probe3() {
        let Some(dir) = find_sr2_install() else { eprintln!("sr2audio57: no SR2 install - SKIPPED"); return };
        let out = out_dir();
        if let Ok(v) = Sr2Vpp::open(dir.join("meshes.vpp_pc")) {
            for e in &v.entries {
                if e.name.ends_with(".idx_map") { if let Ok(b) = v.read(e) { std::fs::write(out.join(&e.name), &b).unwrap(); } }
            }
        }
    }
}
