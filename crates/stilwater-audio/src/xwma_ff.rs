// SPDX-License-Identifier: Apache-2.0
//! sr2audio57: xWMA (Saints Row 2 PC voice / cutscene audio) through FFmpeg 4.4's `wmav2` decoder, from the
//! same stilwater-ffmpeg.dll as xma_ff.rs. xWMA = WMAv2
//! packets of `block_align` bytes; the decoder needs extradata with flags2 = 31 at byte 4 (FFmpeg xwma.c
//! "experimentally obtained value") and the normalised bit rate (xwma.c table). AVCodecContext.block_align
//! has no AVOption: its offset is sample_rate + 20 (avcodec.h 4.4: sample_rate, channels, sample_fmt,
//! frame_size, frame_number, block_align), sample_rate found by scanning for the "ar"/"ac" values we set.

use std::ffi::{c_char, c_int, c_void};

unsafe extern "C" {
    fn avcodec_find_decoder_by_name(name: *const c_char) -> *const c_void;
    fn avcodec_alloc_context3(codec: *const c_void) -> *mut u8;
    fn avcodec_open2(ctx: *mut u8, codec: *const c_void, options: *mut c_void) -> c_int;
    fn avcodec_free_context(ctx: *mut *mut u8);
    fn avcodec_send_packet(ctx: *mut u8, pkt: *const u8) -> c_int;
    fn avcodec_receive_frame(ctx: *mut u8, frame: *mut u8) -> c_int;
    fn av_packet_alloc() -> *mut u8;
    fn av_packet_free(pkt: *mut *mut u8);
    fn av_frame_alloc() -> *mut u8;
    fn av_frame_free(frame: *mut *mut u8);
    fn av_mallocz(size: usize) -> *mut u8;
    fn av_opt_set_int(obj: *mut c_void, name: *const c_char, val: i64, flags: c_int) -> c_int;
    fn av_log_set_level(level: c_int);
}

const AV_SAMPLE_FMT_FLTP: c_int = 8;
const AV_SAMPLE_FMT_FLT: c_int = 3;
const AV_SAMPLE_FMT_S16P: c_int = 6;
const AV_SAMPLE_FMT_S16: c_int = 1;

/// FFmpeg xwma.c bit-rate normalisation (the WMAv2 decoder needs the real codec rate).
pub fn xwma_bit_rate(channels: u8, sample_rate: u32, avg_bytes: u32) -> u32 {
    let br = avg_bytes * 8;
    match (channels, sample_rate, br) {
        (1, 22050, 48000 | 192000) | (1, 32000, 48000 | 192000) => 20000,
        (1, 44100, 96000 | 192000) => 48000,
        (2, 22050, 48000 | 192000) => 32000,
        (2, 32000, 192000) => 48000,
        _ => br,
    }
}

/// Decodes a whole xWMA wave into interleaved i16 PCM (`channels` channels), trimmed to `max_frames`
/// sample frames when given (the XWB duration).
pub fn decode_xwma(data: &[u8], channels: u8, sample_rate: u32, block_align: u32, avg_bytes: u32, max_frames: Option<usize>) -> Result<Vec<i16>, String> {
    if !snd89_on() {
        return decode_xwma_flags(data, channels, sample_rate, block_align, avg_bytes, max_frames, 31, None);
    }
    // snd89: flags2 per format; if the pick fails, try the other known-good value once
    let f = xwma_flags2(channels, sample_rate, avg_bytes);
    match decode_xwma_flags(data, channels, sample_rate, block_align, avg_bytes, max_frames, f, None) {
        Ok(p) => Ok(p),
        Err(e) => {
            let alt = if f == 31 { 23 } else { 31 };
            decode_xwma_flags(data, channels, sample_rate, block_align, avg_bytes, max_frames, alt, None).map_err(|e2| format!("{e} / flags2 {alt}: {e2}"))
        }
    }
}

/// snd89: STILWATER_SND89 (default ON, =0 old: always flags2 31).
pub fn snd89_on() -> bool {
    !std::env::var("STILWATER_SND89").is_ok_and(|v| v.trim() == "0")
}

/// snd89: WMAv2 extradata flags2 for an xWMA format. FFmpeg xwma.c always uses 31 (= exp VLC, bit reservoir, variable
/// block length, block-size field 3 -> 5 block sizes, 3-bit block-length codes). SR2 PC's mono 32 kHz 20 kbps Ambients
/// waves (XACT align field 34, 1280 B packets) were encoded with 4 block sizes (2-bit codes) = flags2 23 (0x17): VERIFIED
/// offline (snd89, FFmpeg 4.4 wmav2 on the raw packets of 4 such waves: 0 errors, full XACT sample count, natural spectra;
/// with 31 every packet fails 'next_block_len_bits out of range', with 3 ~65% of samples are zeros).
pub fn xwma_flags2(channels: u8, sample_rate: u32, avg_bytes: u32) -> u8 {
    if channels == 1 && sample_rate == 32000 && xwma_bit_rate(channels, sample_rate, avg_bytes) == 20000 { 23 } else { 31 }
}

/// sound62: same with the WMA v2 extradata flags2 byte and an optional raw bit rate (probe for the SR2 mono xWMA ambients).
#[allow(clippy::too_many_arguments)]
pub fn decode_xwma_flags(data: &[u8], channels: u8, sample_rate: u32, block_align: u32, avg_bytes: u32, max_frames: Option<usize>, flags2: u8, raw_bit_rate: Option<u32>) -> Result<Vec<i16>, String> {
    if channels == 0 || channels > 2 || sample_rate == 0 || block_align == 0 {
        return Err(format!("bad xWMA format {channels} ch {sample_rate} Hz align {block_align}"));
    }
    let ch = usize::from(channels);
    let mut out: Vec<i16> = Vec::with_capacity(max_frames.unwrap_or(0) * ch);
    unsafe {
        av_log_set_level(16); // AV_LOG_ERROR
        let codec = avcodec_find_decoder_by_name(c"wmav2".as_ptr());
        if codec.is_null() {
            return Err("stilwater-ffmpeg.dll has no wmav2 decoder".into());
        }
        let mut ctx = avcodec_alloc_context3(codec);
        if ctx.is_null() {
            return Err("avcodec_alloc_context3".into());
        }
        av_opt_set_int(ctx.cast(), c"ar".as_ptr(), i64::from(sample_rate), 0);
        av_opt_set_int(ctx.cast(), c"ac".as_ptr(), i64::from(channels), 0);
        av_opt_set_int(ctx.cast(), c"b".as_ptr(), i64::from(raw_bit_rate.unwrap_or_else(|| xwma_bit_rate(channels, sample_rate, avg_bytes))), 0);
        // block_align = sample_rate field + 20
        let mut sr_off = None;
        for off in (0..1024usize).step_by(4) {
            if *(ctx.add(off) as *const c_int) == sample_rate as c_int && *(ctx.add(off + 4) as *const c_int) == c_int::from(channels) {
                sr_off = Some(off);
                break;
            }
        }
        let Some(sr_off) = sr_off else {
            avcodec_free_context(&mut ctx);
            return Err("AVCodecContext.sample_rate not found".into());
        };
        *(ctx.add(sr_off + 20) as *mut c_int) = block_align as c_int;
        let extra = av_mallocz(6 + 64);
        *extra.add(4) = flags2;
        *(ctx.add(88) as *mut *mut u8) = extra;
        *(ctx.add(96) as *mut c_int) = 6;
        let r = avcodec_open2(ctx, codec, std::ptr::null_mut());
        if r < 0 {
            avcodec_free_context(&mut ctx);
            return Err(format!("avcodec_open2 {r} (sample_rate @{sr_off})"));
        }
        let mut pkt = av_packet_alloc();
        let mut frame = av_frame_alloc();
        let ba = block_align as usize;
        let mut buf = vec![0u8; ba + 64];
        let mut fail = None;
        let mut fails = 0usize;
        for p in data.chunks(ba) {
            if p.len() < ba {
                break;
            }
            buf[..ba].copy_from_slice(p);
            *(pkt.add(24) as *mut *mut u8) = buf.as_mut_ptr();
            *(pkt.add(32) as *mut c_int) = ba as c_int;
            let r = avcodec_send_packet(ctx, pkt);
            if r < 0 {
                fails += 1;
                if fail.is_none() {
                    fail = Some(r);
                }
            }
            loop {
                if avcodec_receive_frame(ctx, frame) < 0 {
                    break;
                }
                let n = *(frame.add(112) as *const c_int) as usize;
                let fmt = *(frame.add(116) as *const c_int);
                let ext = *(frame.add(96) as *const *const u8);
                for i in 0..n {
                    for c in 0..ch {
                        let v: i16 = match fmt {
                            AV_SAMPLE_FMT_FLTP => ((*(*(ext as *const *const f32).add(c)).add(i)) * 32767.0).clamp(-32768.0, 32767.0) as i16,
                            AV_SAMPLE_FMT_FLT => ((*(*(ext as *const *const f32)).add(i * ch + c)) * 32767.0).clamp(-32768.0, 32767.0) as i16,
                            AV_SAMPLE_FMT_S16P => *(*(ext as *const *const i16).add(c)).add(i),
                            AV_SAMPLE_FMT_S16 => *(*(ext as *const *const i16)).add(i * ch + c),
                            _ => 0,
                        };
                        out.push(v);
                    }
                }
            }
        }
        *(pkt.add(24) as *mut *mut u8) = std::ptr::null_mut();
        *(pkt.add(32) as *mut c_int) = 0;
        av_packet_free(&mut pkt);
        av_frame_free(&mut frame);
        avcodec_free_context(&mut ctx);
        if out.is_empty() {
            return Err(format!("no samples decoded (send_packet {fail:?}, {fails} failed packets)"));
        }
        if fails > 0 {
            eprintln!("sr2audio57 xwma: {fails} packets failed (first {fail:?})");
        }
    }
    if let Some(m) = max_frames {
        out.truncate(m * ch);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    /// sr2audio57: decode the TSSP01_SCENE01 stems from the retail SR2 install, print stats, write wavs.
    #[test]
    fn sr2audio57_xwma_tssp01() {
        use sr_formats::sr2_vpp::{find_sr2_install, Sr2Vpp};
        use std::io::{Read, Seek, SeekFrom};
        let Some(dir) = find_sr2_install() else { eprintln!("sr2audio57: no SR2 install - SKIPPED"); return };
        let out = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../_engine_scratch/s57/sr2audio57/wav");
        let _ = std::fs::create_dir_all(&out);
        let v = Sr2Vpp::open(dir.join("music4.vpp_pc")).unwrap();
        let e = v.find("SR2_CUTSCENES.xwb").unwrap();
        let mut f = std::fs::File::open(dir.join("music4.vpp_pc")).unwrap();
        let mut first = vec![0u8; 0x34];
        f.seek(SeekFrom::Start(e.offset)).unwrap();
        f.read_exact(&mut first).unwrap();
        let hl = sr_xact::sr2pc::PcWaveBank::header_len(&first).unwrap();
        let mut head = vec![0u8; hl];
        f.seek(SeekFrom::Start(e.offset)).unwrap();
        f.read_exact(&mut head).unwrap();
        let bank = sr_xact::sr2pc::PcWaveBank::parse(&head).unwrap();
        for (k, wi) in [140usize, 141, 142, 143, 236, 372, 224, 470, 454].into_iter().enumerate() {
            let w = &bank.waves[wi];
            let mut data = vec![0u8; w.play_length as usize];
            f.seek(SeekFrom::Start(e.offset + bank.data_offset + w.play_offset as u64)).unwrap();
            f.read_exact(&mut data).unwrap();
            let t = std::time::Instant::now();
            let pcm = super::decode_xwma(&data, w.channels, w.sample_rate, w.block_align(), w.avg_bytes(), Some(w.duration_samples as usize)).unwrap();
            let ch = w.channels as usize;
            let frames = pcm.len() / ch;
            let peak = pcm.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
            let rms = (pcm.iter().map(|&s| (s as f64).powi(2)).sum::<f64>() / pcm.len().max(1) as f64).sqrt();
            // per-second RMS envelope (mono mix) for subtitle comparison
            let sr = w.sample_rate as usize;
            let env: Vec<u32> = (0..frames / sr).map(|s| { let a = &pcm[s * sr * ch..(s + 1) * sr * ch]; (a.iter().map(|&x| (x as f64).powi(2)).sum::<f64>() / a.len() as f64).sqrt() as u32 }).collect();
            eprintln!("sr2audio57 xwma: stem {k} wave {wi} {} ch {} Hz align {} avg {} dur {} -> {frames} frames ({:.2} s) peak {peak} rms {rms:.0} in {:.2} s; env/s {:?}", w.channels, w.sample_rate, w.block_align(), w.avg_bytes(), w.duration_samples, frames as f32 / sr as f32, t.elapsed().as_secs_f32(), env);
            let mut b: Vec<u8> = Vec::with_capacity(44 + pcm.len() * 2);
            let data_len = (pcm.len() * 2) as u32;
            b.extend_from_slice(b"RIFF"); b.extend_from_slice(&(36 + data_len).to_le_bytes()); b.extend_from_slice(b"WAVEfmt ");
            b.extend_from_slice(&16u32.to_le_bytes()); b.extend_from_slice(&1u16.to_le_bytes()); b.extend_from_slice(&(ch as u16).to_le_bytes());
            b.extend_from_slice(&w.sample_rate.to_le_bytes()); b.extend_from_slice(&(w.sample_rate * ch as u32 * 2).to_le_bytes());
            b.extend_from_slice(&((ch * 2) as u16).to_le_bytes()); b.extend_from_slice(&16u16.to_le_bytes());
            b.extend_from_slice(b"data"); b.extend_from_slice(&data_len.to_le_bytes());
            for s in &pcm { b.extend_from_slice(&s.to_le_bytes()); }
            std::fs::write(out.join(format!("tssp01_{k}.wav")), &b).unwrap();
        }
    }
}
