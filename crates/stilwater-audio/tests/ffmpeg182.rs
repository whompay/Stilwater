// SPDX-License-Identifier: Apache-2.0
//! ffmpeg182: real SR1 (XMA2) and SR2 (xWMA) waves decode. FF182_OUT=<file> also writes the raw samples, to compare two FFmpeg builds.
#![cfg(all(windows, feature = "ffmpeg"))]
use std::io::{Read, Seek, SeekFrom, Write};

#[test]
fn ffmpeg182_real_waves() {
    let mut raw = std::env::var_os("FF182_OUT").map(|p| std::io::BufWriter::new(std::fs::File::create(p).unwrap()));
    let mut keep = |pcm: &[i16]| {
        if let Some(f) = raw.as_mut() {
            for s in pcm { f.write_all(&s.to_le_bytes()).unwrap(); }
        }
    };
    if let Some(dir) = std::env::var_os("SR1_PACKFILES") {
        let packs = sr_formats::vpp::PackSet::open_dir(std::path::Path::new(&dir)).unwrap();
        let xwb = packs.read("Weapons.xwb").unwrap();
        let bank = sr_xact::WaveBank::parse(&xwb).unwrap();
        let (mut ok, mut bad) = (0, 0);
        for e in bank.entries.iter().filter(|e| e.format.block_align > 0 && e.play_length >= 2048 && e.play_length % 2048 == 0) {
            let d = &xwb[e.data_offset..e.data_offset + e.play_length as usize];
            match stilwater_audio::xma_ff::decode_xma2(d, e.format.channels, e.format.sample_rate) { Ok(p) => { ok += 1; keep(&p) } Err(_) => bad += 1 }
        }
        eprintln!("ffmpeg182: XMA2 {ok} ok, {bad} failed");
        assert!(ok > 20 && bad == 0, "{ok} {bad}");
    }
    if let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() {
        let v = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("music4.vpp_pc")).unwrap();
        let e = v.find("SR2_CUTSCENES.xwb").unwrap();
        let mut f = std::fs::File::open(dir.join("music4.vpp_pc")).unwrap();
        let mut read = |at: u64, n: usize| { let mut b = vec![0u8; n]; f.seek(SeekFrom::Start(at)).unwrap(); f.read_exact(&mut b).unwrap(); b };
        let hl = sr_xact::sr2pc::PcWaveBank::header_len(&read(e.offset, 0x34)).unwrap();
        let bank = sr_xact::sr2pc::PcWaveBank::parse(&read(e.offset, hl)).unwrap();
        let mut ok = 0;
        for w in bank.waves.iter().filter(|w| w.is_xwma()).step_by(25) {
            let d = read(e.offset + bank.data_offset + w.play_offset as u64, w.play_length as usize);
            keep(&stilwater_audio::xwma_ff::decode_xwma(&d, w.channels, w.sample_rate, w.block_align(), w.avg_bytes(), Some(w.duration_samples as usize)).unwrap());
            ok += 1;
        }
        eprintln!("ffmpeg182: xWMA {ok} ok");
        assert!(ok > 10);
    }
}
