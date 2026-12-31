// SPDX-License-Identifier: Apache-2.0
use sr_formats::vpp::Archive;
use sr_xma2::XmaDecoder;
use std::io::Write;
use std::path::PathBuf;

fn be(data: &[u8], at: usize) -> usize {
    u32::from_be_bytes(data[at..at + 4].try_into().unwrap()) as usize
}

#[test]
fn decode_one_real_foley_wave_to_wav() {
    let Ok(root) = std::env::var("SR1_PACKFILES") else {
        eprintln!("SR1_PACKFILES not set; skipping real XMA test");
        return;
    };
    let mut path = PathBuf::from(root);
    path.push("real_foley_memory.vpp_xbox2");
    if !path.exists() {
        eprintln!("{} not found; skipping real XMA test", path.display());
        return;
    }
    let archive = Archive::open(&path).expect("open real foley archive");
    let entry = archive
        .entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case("Animation.xwb"))
        .or_else(|| {
            archive
                .entries
                .iter()
                .find(|e| e.name.to_ascii_lowercase().ends_with(".xwb"))
        })
        .expect("XWB in real foley archive");
    let xwb = archive.read(entry).expect("read XWB");
    assert_eq!(&xwb[0..4], b"DNBW");
    let bank = be(&xwb, 0x08);
    let count = be(&xwb, bank + 4);
    let meta = be(&xwb, 0x10);
    let wave_data = be(&xwb, 0x28);
    assert!(count != 0 && meta < xwb.len() && wave_data < xwb.len());
    let format = be(&xwb, meta + 4);
    let channels = (((format >> 2) & 7) + 1) as u8;
    let rate = ((format >> 5) & 0x3ffff).max(8_000) as u32;
    let length = be(&xwb, meta + 12);
    let offset = wave_data + be(&xwb, meta + 8);
    let encoded = &xwb[offset..offset + length.min(xwb.len() - offset)];
    let mut decoder = XmaDecoder::new(channels, rate).expect("decoder");
    let pcm = decoder.decode_stream(encoded).expect("decode real XMA");
    assert!(!pcm.is_empty(), "real wave produced no PCM");
    std::fs::create_dir_all("out").expect("create out");
    let mut wav = std::fs::File::create("out/sr-xma2-real-foley.wav").expect("create wav");
    let bytes = pcm.len() * 2;
    wav.write_all(b"RIFF").unwrap();
    wav.write_all(&(36 + bytes as u32).to_le_bytes()).unwrap();
    wav.write_all(b"WAVEfmt ").unwrap();
    wav.write_all(&16u32.to_le_bytes()).unwrap();
    wav.write_all(&1u16.to_le_bytes()).unwrap();
    wav.write_all(&(channels as u16).to_le_bytes()).unwrap();
    wav.write_all(&(rate as u32).to_le_bytes()).unwrap();
    wav.write_all(&((rate * channels as u32 * 2) as u32).to_le_bytes())
        .unwrap();
    wav.write_all(&((channels as u16) * 2).to_le_bytes())
        .unwrap();
    wav.write_all(&16u16.to_le_bytes()).unwrap();
    wav.write_all(b"data").unwrap();
    wav.write_all(&(bytes as u32).to_le_bytes()).unwrap();
    for sample in pcm {
        wav.write_all(&sample.to_le_bytes()).unwrap();
    }
}
