// SPDX-License-Identifier: Apache-2.0
//! theme189: Bink movies without sound (Saints Row 2's menu backdrops) through FFmpeg 4.4's `binkvideo` decoder in
//! stilwater-ffmpeg.dll. The container is read here. Struct offsets are FFmpeg 4.4 x64: AVCodecContext.codec_tag @28,
//! extradata @88, extradata_size @96, width @116, height @120; AVPacket.data @24, size @32; AVFrame.data @0, linesize @64,
//! width @104, height @108.

use std::ffi::{c_char, c_int, c_void};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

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
    fn av_log_set_level(level: c_int);
}

const PAD: usize = 64;

/// The header of a Bink 1 file.
#[derive(Clone, Debug, PartialEq)]
pub struct BinkInfo {
    pub width: u32,
    pub height: u32,
    /// Frames per second, rounded.
    pub fps: u32,
    tag: [u8; 4],
    flags: [u8; 4],
    tracks: usize,
    /// Start of every frame, then the end of the last one.
    index: Vec<u64>,
}

fn header(f: &mut (impl Read + Seek), file_len: u64) -> Result<BinkInfo, String> {
    let e = |e: std::io::Error| e.to_string();
    let mut h = [0u8; 44];
    f.read_exact(&mut h).map_err(e)?;
    let u = |o: usize| u32::from_le_bytes([h[o], h[o + 1], h[o + 2], h[o + 3]]);
    if &h[..3] != b"BIK" || !(b'f'..=b'i').contains(&h[3]) { return Err("not a Bink 1 movie".into()); }
    let (frames, width, height, num, den, tracks) = (u(8), u(20), u(24), u(28), u(32), u(40) as usize);
    if frames == 0 || frames > 100_000 || width == 0 || height == 0 || width > 4096 || height > 4096 || width % 2 != 0 || height % 2 != 0 || num == 0 || den == 0 || tracks > 16 {
        return Err("bad Bink header".into());
    }
    f.seek(SeekFrom::Current(tracks as i64 * 12)).map_err(e)?;
    let mut t = vec![0u8; frames as usize * 4];
    f.read_exact(&mut t).map_err(e)?;
    // bit 0 of an index entry = key frame
    let mut index: Vec<u64> = t.chunks_exact(4).map(|b| u64::from(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) & !1)).collect();
    index.push(file_len);
    if index.windows(2).any(|w| w[0] >= w[1]) { return Err("bad Bink frame index".into()); }
    let fps = ((f64::from(num) / f64::from(den)).round() as u32).clamp(1, 120);
    Ok(BinkInfo { width, height, fps, tag: [h[0], h[1], h[2], h[3]], flags: [h[36], h[37], h[38], h[39]], tracks, index })
}

/// One opened movie; frames come out in order as tightly packed yuv420p.
pub struct BinkVideo {
    pub info: BinkInfo,
    file: File,
    next: usize,
    buf: Vec<u8>,
    ctx: *mut u8,
    pkt: *mut u8,
    frame: *mut u8,
}

// SAFETY: the FFmpeg objects belong to this value alone and are only used through `&mut self`; FFmpeg contexts are not tied to a thread.
unsafe impl Send for BinkVideo {}

impl BinkVideo {
    pub fn open(path: &Path) -> Result<Self, String> {
        let mut file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let len = file.metadata().map_err(|e| e.to_string())?.len();
        let info = header(&mut file, len).map_err(|e| format!("{}: {e}", path.display()))?;
        // SAFETY: the offsets are those of the DLL's FFmpeg version; extradata is freed with the context.
        unsafe {
            av_log_set_level(16); // AV_LOG_ERROR
            let codec = avcodec_find_decoder_by_name(c"binkvideo".as_ptr());
            if codec.is_null() { return Err("stilwater-ffmpeg.dll has no Bink decoder".into()); }
            let ctx = avcodec_alloc_context3(codec);
            if ctx.is_null() { return Err("avcodec_alloc_context3".into()); }
            // From here on Drop frees everything.
            let v = Self { info, file, next: 0, buf: Vec::new(), ctx, pkt: av_packet_alloc(), frame: av_frame_alloc() };
            let extra = av_mallocz(4 + PAD);
            if extra.is_null() || v.pkt.is_null() || v.frame.is_null() { return Err("out of memory".into()); }
            std::ptr::copy_nonoverlapping(v.info.flags.as_ptr(), extra, 4);
            *(ctx.add(28) as *mut u32) = u32::from_le_bytes(v.info.tag);
            *(ctx.add(88) as *mut *mut u8) = extra;
            *(ctx.add(96) as *mut c_int) = 4;
            *(ctx.add(116) as *mut c_int) = v.info.width as c_int;
            *(ctx.add(120) as *mut c_int) = v.info.height as c_int;
            let r = avcodec_open2(ctx, codec, std::ptr::null_mut());
            if r < 0 { return Err(format!("avcodec_open2 {r}")); }
            Ok(v)
        }
    }

    /// The next picture into `yuv`; false = the movie is over.
    pub fn next_frame(&mut self, yuv: &mut Vec<u8>) -> Result<bool, String> {
        let (Some(&a), Some(&b)) = (self.info.index.get(self.next), self.info.index.get(self.next + 1)) else { return Ok(false) };
        self.next += 1;
        let len = (b - a) as usize;
        if len > 1 << 26 { return Err("bad frame size".into()); }
        self.buf.clear();
        self.buf.resize(len + PAD, 0);
        self.file.seek(SeekFrom::Start(a)).map_err(|e| e.to_string())?;
        self.file.read_exact(&mut self.buf[..len]).map_err(|e| e.to_string())?;
        // the sound packets come first, each with its length
        let mut at = 0usize;
        for _ in 0..self.info.tracks {
            let n = self.buf.get(at..at + 4).filter(|_| at + 4 <= len).ok_or("bad sound packet")?;
            at += 4 + u32::from_le_bytes([n[0], n[1], n[2], n[3]]) as usize;
        }
        if at >= len { return Err("empty frame".into()); }
        let (w, h) = (self.info.width as usize, self.info.height as usize);
        // SAFETY: the packet points into `buf`, which has the padding FFmpeg asks for and outlives the call (not reference counted,
        // so FFmpeg copies it); plane sizes are checked against the frame's own size.
        unsafe {
            *(self.pkt.add(24) as *mut *mut u8) = self.buf.as_mut_ptr().add(at);
            *(self.pkt.add(32) as *mut c_int) = (len - at) as c_int;
            let r = avcodec_send_packet(self.ctx, self.pkt);
            if r < 0 { return Err(format!("avcodec_send_packet {r}")); }
            let r = avcodec_receive_frame(self.ctx, self.frame);
            if r < 0 { return Err(format!("avcodec_receive_frame {r}")); }
            let int = |o: usize| *(self.frame.add(o) as *const c_int);
            if int(104) != w as c_int || int(108) != h as c_int { return Err("the picture size changed".into()); }
            yuv.clear();
            for (p, pw, ph) in [(0usize, w, h), (1, w / 2, h / 2), (2, w / 2, h / 2)] {
                let data = *(self.frame.add(p * 8) as *const *const u8);
                let stride = int(64 + p * 4) as isize;
                if data.is_null() || stride.unsigned_abs() < pw { return Err("no picture".into()); }
                for y in 0..ph { yuv.extend_from_slice(std::slice::from_raw_parts(data.offset(y as isize * stride), pw)); }
            }
        }
        Ok(true)
    }
}

impl Drop for BinkVideo {
    fn drop(&mut self) {
        // SAFETY: made by the matching alloc calls; the free calls accept null.
        unsafe {
            if !self.pkt.is_null() {
                *(self.pkt.add(24) as *mut *mut u8) = std::ptr::null_mut();
                *(self.pkt.add(32) as *mut c_int) = 0;
            }
            av_packet_free(&mut self.pkt);
            av_frame_free(&mut self.frame);
            avcodec_free_context(&mut self.ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(frames: &[u32], end: u32) -> Vec<u8> {
        let mut d = b"BIKi".to_vec();
        for v in [end - 8, frames.len() as u32, 100, frames.len() as u32, 1280, 720, 10_000_000, 333_333, 0, 0] { d.extend(v.to_le_bytes()); }
        for f in frames { d.extend(f.to_le_bytes()); }
        d
    }

    #[test]
    fn header_and_index() {
        let d = file(&[57, 80], 120);
        let i = header(&mut std::io::Cursor::new(&d), 120).unwrap();
        assert_eq!((i.width, i.height, i.fps), (1280, 720, 30));
        assert_eq!(i.index, [56, 80, 120]);
    }

    #[test]
    fn bad_files_are_errors() {
        assert!(header(&mut std::io::Cursor::new(b"nope"), 4).is_err());
        let d = file(&[80, 56], 120);
        assert!(header(&mut std::io::Cursor::new(&d), 120).is_err());
        let mut d = file(&[56], 120);
        d[3] = b'k';
        assert!(header(&mut std::io::Cursor::new(&d), 120).is_err());
    }
}
