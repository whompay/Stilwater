// SPDX-License-Identifier: Apache-2.0
//! menu11: retail main-menu backdrop movie (SR_nite_01.bik) player.
//!
//! The Bink file is baked once from the user's extracted game data into an SWV1 cache
//! (`_engine_scratch/menu11/bake_swv.py`): magic `SWV1`, u32 LE width, height, fps, frames,
//! then per frame `u8 kind` (0 = key: raw yuv420p, 1 = delta: bytewise cur - prev mod 256),
//! `u32 LE len`, zlib payload. A worker thread inflates + converts to RGBA at the movie rate;
//! the render thread uploads the newest frame as an overlay texture.

use sr_render::{Renderer, TextureData};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError, TrySendError};
use std::time::{Duration, Instant};

pub const MOVIE_TEXTURE: &str = "menu11_movie";

struct Frame {
    kind: u8,
    data: Vec<u8>,
}

struct DecodedFrame {
    // s15-bink_bg: monotonic number makes presentation independent of main-loop dt.
    number: u64,
    rgba: Vec<u8>,
}

pub struct MenuMovie {
    width: u32,
    height: u32,
    fps: u32,
    rx: Receiver<DecodedFrame>,
    started: Instant,
    last: Option<Vec<u8>>,
    have_frame: bool,
    texture: &'static str, // front14: per-movie overlay texture (boot logos)
    ended: bool,           // front14: one-shot movie decoded its last frame
    pending: Option<DecodedFrame>, // coord62b MOVIE62: decoded but not yet due (kept, not dropped)
    uploaded: bool,        // coord62b MOVIE62: `last` is already on the GPU
    up_at: Instant,        // coord62b MOVIE62: last upload (unchanged frames re-upload every 0.5 s, safety)
    shown: u64,            // menu88: number of the frame on screen (stats log)
}

/// menu88: STILWATER_MENU88 (default ON, =0 old). Return to the main menu from a game must look like the first boot:
/// the backdrop movie restarts from frame 0 on its own clock (old: the clock kept running from the first boot while the
/// decoder was parked, so on return every frame was 'due' and the movie fast-forwarded), and a backdrop that was not
/// drawn for a while pauses its clock instead of catching up.
pub fn menu88_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MENU88").map_or(true, |v| v.trim() != "0"))
}

/// coord62b MOVIE62 (default ON, =0 old): decode ahead (channel buffer) + upload only new frames, so a CPU-starved
/// decode thread during boot loading no longer plays the logo in slow motion.
fn movie62_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(movie62_on_raw146); } movie62_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn movie62_on_raw146() -> bool { std::env::var("STILWATER_MOVIE62").map_or(true, |v| v.trim() != "0") }

/// Where the baked cache can live (first hit wins).
pub fn find_cache() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("STILWATER_MENU_MOVIE") {
        if p == "0" {
            return None;
        }
        return Some(PathBuf::from(p));
    }
    find_baked("sr_nite_01.swv")
}

/// front14: a file in extracted/videos_baked (boot logo movies + their PCM audio).
pub fn find_baked(name: &str) -> Option<PathBuf> {
    let rel = Path::new("extracted").join("videos_baked").join(name);
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(p) = std::env::var("SR1_PACKFILES") {
        if let Some(parent) = Path::new(&p).parent() {
            roots.push(parent.join("videos_baked").join(name));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for a in cwd.ancestors().take(5) {
            roots.push(a.join(&rel));
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for a in exe.ancestors().take(6) {
            roots.push(a.join(&rel));
        }
    }
    roots.into_iter().find(|p| p.is_file())
}

fn parse(bytes: &[u8]) -> Result<(u32, u32, u32, Vec<Frame>), String> {
    if bytes.len() < 20 || &bytes[0..4] != b"SWV1" {
        return Err("not an SWV1 file".into());
    }
    let u = |o: usize| u32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]]);
    let (w, h, fps, n) = (u(4), u(8), u(12), u(16));
    if w == 0 || h == 0 || w % 2 != 0 || h % 2 != 0 || w > 4096 || h > 4096 || fps == 0 || n == 0 {
        return Err("bad header".into());
    }
    let mut frames = Vec::with_capacity(n as usize);
    let mut o = 20usize;
    for _ in 0..n {
        if o + 5 > bytes.len() {
            return Err("truncated frame header".into());
        }
        let kind = bytes[o];
        let len = u(o + 1) as usize;
        o += 5;
        let end = o.checked_add(len).filter(|&e| e <= bytes.len()).ok_or("truncated frame")?;
        frames.push(Frame { kind, data: bytes[o..end].to_vec() });
        o = end;
    }
    if frames.first().map(|f| f.kind) != Some(0) {
        return Err("first frame is not a key frame".into());
    }
    Ok((w, h, fps, frames))
}

/// BT.601 limited-range yuv420p -> RGBA8.
fn yuv_to_rgba(yuv: &[u8], w: usize, h: usize, out: &mut [u8]) {
    let (ys, cs) = (w * h, (w / 2) * (h / 2));
    let (y, rest) = yuv.split_at(ys);
    let (u, v) = rest.split_at(cs);
    for j in 0..h {
        for i in 0..w {
            let c = (y[j * w + i] as i32 - 16) * 298;
            let k = (j / 2) * (w / 2) + i / 2;
            let d = u[k] as i32 - 128;
            let e = v[k] as i32 - 128;
            let o = (j * w + i) * 4;
            out[o] = ((c + 409 * e + 128) >> 8).clamp(0, 255) as u8;
            out[o + 1] = ((c - 100 * d - 208 * e + 128) >> 8).clamp(0, 255) as u8;
            out[o + 2] = ((c + 516 * d + 128) >> 8).clamp(0, 255) as u8;
            out[o + 3] = 255;
        }
    }
}

impl MenuMovie {
    /// Loads the cache and starts the decode thread (loops forever until dropped).
    pub fn open(path: &Path) -> Result<Self, String> {
        Self::open_with(path, MOVIE_TEXTURE, true)
    }

    /// front14: `looping` false = play once (boot logos); `ended()` turns true after the last frame.
    pub fn open_with(path: &Path, texture: &'static str, looping: bool) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let (w, h, fps, frames) = parse(&bytes)?;
        drop(bytes);
        // s15-bink_bg: never let a stalled render thread stop decode. Dropping a
        // decoded RGBA packet is safe because the worker retains delta YUV state.
        let (tx, rx) = mpsc::sync_channel::<DecodedFrame>(8);
        let (wu, hu) = (w as usize, h as usize);
        let started = Instant::now();
        let worker_started = started;
        let ahead = movie62_on();
        std::thread::Builder::new()
            .name("menu-movie".into())
            .spawn(move || {
                let n = wu * hu * 3 / 2;
                let mut yuv = vec![0u8; n];
                let mut buf = Vec::with_capacity(n);
                let period = Duration::from_secs_f64(1.0 / fps as f64);
                let mut next = worker_started;
                let mut number = 0u64;
                loop {
                    for f in &frames {
                        buf.clear();
                        if flate2::read::ZlibDecoder::new(&f.data[..]).read_to_end(&mut buf).is_err() || buf.len() != n {
                            log::warn!("menu_movie: bad frame, stopping");
                            return;
                        }
                        if f.kind == 0 {
                            yuv.copy_from_slice(&buf);
                        } else {
                            for (a, b) in yuv.iter_mut().zip(&buf) {
                                *a = a.wrapping_add(*b);
                            }
                        }
                        let mut rgba = vec![0u8; wu * hu * 4];
                        yuv_to_rgba(&yuv, wu, hu, &mut rgba);
                        let packet = DecodedFrame { number, rgba };
                        number = number.wrapping_add(1);
                        let is_last = !looping && number == frames.len() as u64;
                        if is_last {
                            // s15-bink_bg: retain the final one-shot frame.
                            if tx.send(packet).is_err() { return; }
                        } else if ahead {
                            if tx.send(packet).is_err() { return; } // coord62b MOVIE62: decode ahead, bounded by the channel
                        } else if let Err(TrySendError::Disconnected(_)) = tx.try_send(packet) {
                            return;
                        }
                        if ahead { continue; } // coord62b MOVIE62: send() above blocks when 8 frames are buffered
                        next += period;
                        match next.checked_duration_since(Instant::now()) {
                            Some(wait) => std::thread::sleep(wait),
                            None => next = Instant::now(),
                        }
                    }
                    if !looping {
                        return; // front14: dropping tx marks the end
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        log::info!("menu_movie: {} {}x{} @{} fps", path.display(), w, h, fps);
        Ok(Self { width: w, height: h, fps, rx, started, last: None, have_frame: false, texture, ended: false, pending: None, uploaded: false, up_at: started, shown: 0 })
    }

    /// theme189: Bink movies one after the other, forever (Saints Row 2's menu backdrops), decoded while they play.
    pub fn open_bink(paths: Vec<PathBuf>, texture: &'static str) -> Result<Self, String> {
        use stilwater_audio::bink_ff::BinkVideo;
        let mut first = Some(BinkVideo::open(paths.first().ok_or("no movies")?)?);
        let (w, h, fps) = first.as_ref().map(|b| (b.info.width, b.info.height, b.info.fps)).ok_or("no movie")?;
        let (tx, rx) = mpsc::sync_channel::<DecodedFrame>(8);
        let started = Instant::now();
        let mut movie = first.take().ok_or("no movie")?;
        std::thread::Builder::new().name("menu-movie".into()).spawn(move || {
            let (mut yuv, mut number, mut at, mut bad) = (Vec::new(), 0u64, 0usize, 0usize);
            loop {
                match movie.next_frame(&mut yuv) {
                    Ok(true) => {
                        bad = 0;
                        let mut rgba = vec![0u8; w as usize * h as usize * 4];
                        yuv_to_rgba(&yuv, w as usize, h as usize, &mut rgba);
                        if tx.send(DecodedFrame { number, rgba }).is_err() { return; } // blocks while 8 frames wait
                        number += 1;
                        continue;
                    }
                    Ok(false) => {}
                    Err(e) => { bad += 1; log::warn!("menu_movie: {e}"); }
                }
                // the next movie of the same size
                loop {
                    if bad > paths.len() { return; }
                    at = (at + 1) % paths.len();
                    match BinkVideo::open(&paths[at]) {
                        Ok(m) if (m.info.width, m.info.height) == (w, h) => { movie = m; break; }
                        Ok(_) => bad += 1,
                        Err(e) => { bad += 1; log::warn!("menu_movie: {e}"); }
                    }
                }
            }
        }).map_err(|e| e.to_string())?;
        log::info!("theme189: menu movies {w}x{h} @{fps} fps");
        Ok(Self { width: w, height: h, fps, rx, started, last: None, have_frame: false, texture, ended: false, pending: None, uploaded: false, up_at: started, shown: 0 })
    }

    /// Uploads the newest decoded frame; true once a frame is on the GPU.
    pub fn upload_latest(&mut self, renderer: &mut Renderer) -> bool {
        // s15-bink_bg: present the newest frame whose timestamp has arrived;
        // otherwise hold the prior image. This drops backlog after a hitch.
        let elapsed = self.started.elapsed().as_secs_f64();
        let mut newest: Option<DecodedFrame> = None;
        let m62 = movie62_on();
        loop {
            let got = if m62 { match self.pending.take() { Some(f) => Ok(f), None => self.rx.try_recv() } } else { self.rx.try_recv() };
            match got {
                Ok(f) => {
                    if frame_is_due(f.number, self.fps, elapsed) {
                        newest = Some(f);
                    } else if m62 {
                        self.pending = Some(f); // coord62b MOVIE62: keep it for when it is due
                        break;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.ended = true;
                    break;
                }
            }
        }
        let advanced = newest.is_some();
        if let Some(frame) = newest {
            self.shown = frame.number; // menu88
            self.last = Some(frame.rgba);
            self.uploaded = false;
        }
        if m62 && self.uploaded && self.last.is_some() && self.up_at.elapsed().as_secs_f32() < 0.5 { return true; } // coord62b MOVIE62: same frame already on the GPU
        if let Some(rgba) = self.last.as_ref() {
            self.uploaded = true;
            self.up_at = Instant::now();
            renderer.upload_overlay_texture(&TextureData::from_rgba(self.texture, self.width, self.height, rgba.clone()));
            self.have_frame = true;
            if advanced {
                self.ended = false; // show a just-arrived frame before reporting the end
            }
        }
        self.have_frame
    }

    /// menu88: the movie was not presented for `gap` (menu not on screen): pause its clock instead of catching up.
    pub fn rebase(&mut self, gap: Duration) {
        self.started += gap;
    }

    /// front14: a one-shot movie has shown its last frame.
    pub fn ended(&self) -> bool {
        self.ended
    }

    pub fn texture(&self) -> &'static str {
        self.texture
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Blocks (up to `max`) until the first frame is uploaded (screenshots).
    pub fn wait_first(&mut self, renderer: &mut Renderer, max: Duration) -> bool {
        let t = Instant::now();
        while !self.upload_latest(renderer) && t.elapsed() < max {
            std::thread::sleep(Duration::from_millis(5));
        }
        self.have_frame
    }
}

fn frame_is_due(number: u64, fps: u32, elapsed: f64) -> bool {
    fps != 0 && (number as f64) / (fps as f64) <= elapsed
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_garbage() {
        assert!(parse(b"nope").is_err());
        assert!(parse(b"SWV1\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0").is_err());
    }
    #[test]
    fn grey_converts() {
        let (w, h) = (2usize, 2usize);
        let mut yuv = vec![126u8; w * h];
        yuv.extend([128u8, 128u8]);
        let mut out = vec![0u8; w * h * 4];
        yuv_to_rgba(&yuv, w, h, &mut out);
        assert!(out[0].abs_diff(128) <= 1 && out[1].abs_diff(128) <= 1 && out[3] == 255);
    }
    #[test]
    fn presentation_uses_wall_clock() {
        assert!(frame_is_due(15, 30, 0.5));
        assert!(!frame_is_due(16, 30, 0.5));
        assert!(!frame_is_due(0, 0, 1.0));
    }
}

/// Full-screen (aspect-filling, centre-cropped) quad showing the movie; prepend to the menu quads.
pub fn backdrop_quad(movie: &MenuMovie, width: u32, height: u32) -> sr_render::sr_ui::UiQuad {
    let (sw, sh) = (width.max(1) as f32, height.max(1) as f32);
    let (mw, mh) = (movie.width as f32, movie.height as f32);
    // UV crop so the movie covers the screen without stretching.
    let (mut u0, mut v0, mut u1, mut v1) = (0.0f32, 0.0f32, 1.0f32, 1.0f32);
    let (sa, ma) = (sw / sh, mw / mh);
    if sa > ma {
        let k = ma / sa;
        v0 = (1.0 - k) * 0.5;
        v1 = 1.0 - v0;
    } else {
        let k = sa / ma;
        u0 = (1.0 - k) * 0.5;
        u1 = 1.0 - u0;
    }
    let mut q = sr_render::sr_ui::UiQuad::solid(0.0, 0.0, sw, sh, [1.0; 4]);
    q.texture = Some(movie.texture.to_owned());
    q.uv = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
    q
}

/// Lazily opened backdrop shared by the window loop and the screenshot path.
#[derive(Default)]
pub struct Backdrop {
    movie: Option<MenuMovie>,
    tried: bool,
    last_draw: Option<Instant>, // menu88: previous draw (gap -> clock pause)
    sr2: bool, // theme189: the open movie belongs to the SR2 theme
    stat: Option<(Instant, u64, u32)>, // menu88: stats window (start, first shown frame, draws)
}

impl Backdrop {
    /// Uploads the newest frame and prepends the movie quad to `quads`. Returns false (and leaves
    /// `quads` alone) when no cache exists, so the 3D church backdrop stays the fallback.
    pub fn draw(&mut self, renderer: &mut Renderer, quads: &mut Vec<sr_render::sr_ui::UiQuad>, wait: bool) -> bool {
        let sr2 = crate::menu_theme189::on(); // theme189
        if sr2 != self.sr2 { self.reset("menu theme"); self.sr2 = sr2; }
        if !self.tried && sr2 {
            match MenuMovie::open_bink(crate::menu_theme189::movies(), "theme189_movie") {
                Ok(m) => { self.movie = Some(m); self.tried = true; }
                Err(e) => log::warn!("menu_movie: SR2 backdrop: {e}"),
            }
        }
        if !self.tried {
            self.tried = true;
            match find_cache() {
                Some(p) => match MenuMovie::open(&p) {
                    Ok(m) => self.movie = Some(m),
                    Err(e) => log::warn!("menu_movie: {e} (3D backdrop fallback)"),
                },
                None => log::info!("menu_movie: no baked SR_nite_01 cache (3D backdrop fallback)"),
            }
        }
        let Some(m) = self.movie.as_mut() else { return false };
        let now = Instant::now();
        if let Some(l) = self.last_draw && menu88_on() {
            let gap = now - l;
            if gap > Duration::from_millis(500) {
                m.rebase(gap); // menu88: the menu was off screen - hold the movie where it was
                log::info!("menu88: menu backdrop not drawn for {:.2} s -> movie clock held", gap.as_secs_f32());
            }
        }
        self.last_draw = Some(now);
        let ok = if wait { m.wait_first(renderer, Duration::from_secs(5)) } else { m.upload_latest(renderer) };
        { // menu88: once a second: movie frame vs its clock, frames advanced, draw rate
            let st = self.stat.get_or_insert((now, m.shown, 0));
            st.2 += 1;
            let win = (now - st.0).as_secs_f32();
            if win >= 1.0 {
                let clock = m.started.elapsed().as_secs_f64();
                let adv = m.shown.wrapping_sub(st.1);
                log::info!("menu88 movie: frame {} clock {:.2} s (due frame {:.0}) advanced {} frames in {:.2} s = {:.1} movie fps (file {} fps), {} draws = {:.0}/s",
                    m.shown, clock, clock * m.fps as f64, adv, win, adv as f32 / win, m.fps, st.2, st.2 as f32 / win);
                *st = (now, m.shown, 0);
            }
        }
        if ok {
            let (w, h) = renderer.size();
            quads.insert(0, backdrop_quad(m, w, h));
        }
        ok
    }

    /// menu88: back to the main menu from a game: close the movie (decode thread exits) so the next draw reopens it
    /// from frame 0 with a fresh clock, exactly like the first boot.
    pub fn reset(&mut self, why: &str) {
        if self.movie.take().is_some() {
            log::info!("menu88: menu backdrop movie closed ({why}) - reopens from frame 0 like the first boot");
        }
        self.tried = false;
        self.last_draw = None;
        self.stat = None;
    }
}
