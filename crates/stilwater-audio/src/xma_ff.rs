// SPDX-License-Identifier: Apache-2.0
//! verify9: real XMA2 decoding through FFmpeg 4.4's `xma2` decoder (wmaprodec.c), from
//! stilwater-ffmpeg.dll, see `ffmpeg/` (feature `ffmpeg`, Windows). Struct offsets are FFmpeg 4.4 x64:
//! AVCodecContext.extradata @88, extradata_size @96; AVPacket.data @24, size @32;
//! AVFrame.extended_data @96, nb_samples @112, format @116.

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

/// Decodes a whole XMA2 wave (2048-byte packets) into interleaved i16 PCM with `channels` channels.
pub fn decode_xma2(data: &[u8], channels: u8, sample_rate: u32) -> Result<Vec<i16>, String> {
    if channels == 0 || channels > 8 || sample_rate == 0 {
        return Err(format!("bad format {channels} ch {sample_rate} Hz"));
    }
    let mut out = Vec::new();
    unsafe {
        av_log_set_level(16); // AV_LOG_ERROR
        let codec = avcodec_find_decoder_by_name(c"xma2".as_ptr());
        if codec.is_null() {
            return Err("stilwater-ffmpeg.dll has no xma2 decoder".into());
        }
        let mut ctx = avcodec_alloc_context3(codec);
        if ctx.is_null() {
            return Err("avcodec_alloc_context3".into());
        }
        av_opt_set_int(ctx.cast(), c"ar".as_ptr(), i64::from(sample_rate), 0);
        av_opt_set_int(ctx.cast(), c"ac".as_ptr(), i64::from(channels), 0);
        // 34-byte XMA2WAVEFORMATEX: the decoder only uses the size (num_streams = (channels+1)/2).
        let extra = av_mallocz(34 + 64);
        *(ctx.add(88) as *mut *mut u8) = extra;
        *(ctx.add(96) as *mut c_int) = 34;
        let r = avcodec_open2(ctx, codec, std::ptr::null_mut());
        if r < 0 {
            avcodec_free_context(&mut ctx);
            return Err(format!("avcodec_open2 {r}"));
        }
        let mut pkt = av_packet_alloc();
        let mut frame = av_frame_alloc();
        let mut buf = vec![0u8; 2048 + 64];
        let mut fail = None;
        for p in data.chunks(2048) {
            if p.len() < 2048 {
                break;
            }
            buf[..2048].copy_from_slice(p);
            *(pkt.add(24) as *mut *mut u8) = buf.as_mut_ptr();
            *(pkt.add(32) as *mut c_int) = 2048;
            let r = avcodec_send_packet(ctx, pkt);
            if r < 0 && fail.is_none() {
                fail = Some(r);
            }
            loop {
                if avcodec_receive_frame(ctx, frame) < 0 {
                    break;
                }
                let n = *(frame.add(112) as *const c_int) as usize;
                let fmt = *(frame.add(116) as *const c_int);
                let ext = *(frame.add(96) as *const *const *const f32);
                let ch = usize::from(channels);
                for i in 0..n {
                    for c in 0..ch {
                        let v = if fmt == AV_SAMPLE_FMT_FLTP {
                            *(*ext.add(c)).add(i)
                        } else if fmt == AV_SAMPLE_FMT_FLT {
                            *(*ext).add(i * ch + c)
                        } else {
                            0.0
                        };
                        out.push((v * 32767.0).clamp(-32768.0, 32767.0) as i16);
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
            return Err(format!("no samples decoded (send_packet {fail:?})"));
        }
    }
    Ok(out)
}
