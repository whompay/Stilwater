// SPDX-License-Identifier: Apache-2.0
#[test]
fn real_bank_decode_is_opt_in() {
    let Some(dir) = std::env::var_os("SR1_PACKFILES") else { return };
    let dir = std::path::PathBuf::from(dir);
    assert!(dir.exists(), "SR1_PACKFILES must name an existing directory");
    let packs = sr_formats::vpp::PackSet::open_dir(&dir).expect("open packfiles");
    let (_, xsb_entry) = packs.by_extension("xsb").find(|(_, e)| e.name.eq_ignore_ascii_case("Weapons.xsb")).expect("Weapons.xsb");
    let xsb = packs.read(&xsb_entry.name).expect("read Weapons.xsb");
    let parsed = sr_xact::SoundBank::parse(&xsb).expect("parse Weapons.xsb");
    let cue = parsed.cue("AK47_FIRE_PLAYER").expect("AK47_FIRE_PLAYER cue");
    let wave_name = format!("{}.xwb", parsed.wave_bank_names[0]); // verify9: single bank
    eprintln!("cue waves {:?} banks {:?}", cue.waves, parsed.wave_bank_names);
    let xwb = packs.read(&wave_name).expect("read weapon XWB");
    let mut store = stilwater_audio::SoundStore::new(vec![stilwater_audio::BankInput { bank_name: "Weapons", xsb: &xsb, wave_banks: vec![(&parsed.wave_bank_names[0], &xwb)] }]).expect("load weapon bank");
    let clip = store.load("Weapons", &cue.name).expect("decode first weapon cue");
    assert!(!clip.pcm.is_empty(), "decoded weapon cue is empty");
    let peak = clip.pcm.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
    eprintln!("AK47 clip {} frames peak {peak}", clip.pcm.len() / 2);
    let mut wav = Vec::new(); wav.extend(b"RIFF"); wav.extend(((36 + clip.pcm.len() * 2) as u32).to_le_bytes()); wav.extend(b"WAVEfmt "); wav.extend(16u32.to_le_bytes()); wav.extend(1u16.to_le_bytes()); wav.extend(2u16.to_le_bytes()); wav.extend(48000u32.to_le_bytes()); wav.extend((48000u32 * 4).to_le_bytes()); wav.extend(4u16.to_le_bytes()); wav.extend(16u16.to_le_bytes()); wav.extend(b"data"); wav.extend(((clip.pcm.len() * 2) as u32).to_le_bytes()); for s in &clip.pcm { wav.extend(s.to_le_bytes()); }
    let _ = std::fs::write(std::env::temp_dir().join("verify9_ak47.wav"), &wav);
    let _ = std::fs::write("../../out/verify9_ak47.wav", &wav);
}
