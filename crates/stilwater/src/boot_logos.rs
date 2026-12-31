// SPDX-License-Identifier: Apache-2.0
//! front14: retail boot logo movies before the legal screen (s11-boot_logos research):
//! logo_thq_hd.bik (151 frames, 29.97 fps, 5.04 s) then logo_volition_hd.bik (227 frames, 30 fps, 7.57 s),
//! each with its Bink audio track. Baked once (`_agents/front12/bake_swv.py`) into
//! extracted/videos_baked/<name>.swv (video, menu_movie SWV1) + <name>.pcm (s16le mono 44.1 kHz).
//! Enter / Esc / pad A / Start skip the current logo (GUESSED skip policy). STILWATER_BOOT_LOGOS=0 disables.

use crate::menu_movie::{find_baked, MenuMovie};
use sr_render::Renderer;

const LOGOS: [(&str, &str); 2] = [("logo_thq_hd", "front14_logo_thq"), ("logo_volition_hd", "front14_logo_volition")];
/// Max seconds per logo (guards a stuck decoder; retail lengths are 5.0 / 7.6 s).
const LOGO_TIMEOUT: f32 = 10.0;

pub struct BootLogos {
    next: usize,
    cur: Option<MenuMovie>,
    cur_started: std::time::Instant,
    audio: Option<stilwater_audio::AudioOutput>,
}

impl BootLogos {
    /// None when disabled or no baked logo exists (the legal screen then shows at once).
    pub fn start() -> Option<Self> {
        if std::env::var("STILWATER_BOOT_LOGOS").as_deref() == Ok("0") {
            return None;
        }
        if !LOGOS.iter().any(|(n, _)| find_baked(&format!("{n}.swv")).is_some()) {
            log::info!("boot logos: no baked logo movies (extracted/videos_baked) - skipped");
            return None;
        }
        let mut b = Self { next: 0, cur: None, cur_started: std::time::Instant::now(), audio: None };
        if !b.advance() {
            return None;
        }
        Some(b)
    }

    /// Opens the next logo; false when none is left.
    fn advance(&mut self) -> bool {
        self.cur = None;
        self.audio = None; // dropping the handle stops its voice
        while self.next < LOGOS.len() {
            let (name, tex) = LOGOS[self.next];
            self.next += 1;
            let Some(path) = find_baked(&format!("{name}.swv")) else { continue };
            match MenuMovie::open_with(&path, tex, false) {
                Ok(m) => {
                    self.cur = Some(m);
                    // s15-bink_bg: sequence timing is wall-clock based, so a
                    // streaming hitch cannot make the logo movie run late.
                    self.cur_started = std::time::Instant::now();
                    self.audio = play_pcm(name);
                    log::info!("boot logos: playing {name}");
                    return true;
                }
                Err(e) => log::warn!("boot logos: {e}"),
            }
        }
        false
    }

    /// Advances real time; true when the whole sequence is done.
    pub fn tick(&mut self, _dt: f32) -> bool {
        let over = self.cur.as_ref().map_or(true, |m| m.ended())
            || self.cur_started.elapsed().as_secs_f32() > LOGO_TIMEOUT;
        if over && !self.advance() {
            return true;
        }
        false
    }

    /// Skip the current logo; true when the sequence is done.
    pub fn skip(&mut self) -> bool {
        !self.advance()
    }

    /// Full-screen black + the current logo frame (replaces the menu quads while logos play).
    pub fn draw(&mut self, renderer: &mut Renderer, quads: &mut Vec<sr_render::sr_ui::UiQuad>) {
        let (w, h) = renderer.size();
        quads.clear();
        quads.push(sr_render::sr_ui::UiQuad::solid(0.0, 0.0, w as f32, h as f32, [0.0, 0.0, 0.0, 1.0]));
        if let Some(m) = self.cur.as_mut() {
            if m.upload_latest(renderer) {
                quads.push(crate::menu_movie::backdrop_quad(m, w, h));
            }
        }
    }

    /// Screenshots: wait for the first decoded frame of the current logo.
    pub fn wait_first(&mut self, renderer: &mut Renderer) {
        if let Some(m) = self.cur.as_mut() {
            m.wait_first(renderer, std::time::Duration::from_secs(3));
        }
    }
}

/// The logo's own Bink audio (pre-decoded PCM) on the Music bus; None when audio is off.
fn play_pcm(name: &str) -> Option<stilwater_audio::AudioOutput> {
    if !crate::sfx::enabled() {
        return None;
    }
    let bytes = std::fs::read(find_baked(&format!("{name}.pcm"))?).ok()?;
    let pcm: Vec<i16> = bytes.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
    let mut out = stilwater_audio::AudioOutput::start(stilwater_audio::AudioOutputConfig { voices: 2, master_volume: 1.0 });
    let spec = stilwater_audio::VoiceSpec { pcm, sample_rate: 44_100, volume: 1.0, pan: 0.0, position: None, loop_start: 0, loop_end: None, pitch: 1.0 };
    match out.play_ex(spec, stilwater_audio::VoiceOpts { bus: stilwater_audio::Bus::Music, ..Default::default() }) {
        Ok(_) => Some(out),
        Err(e) => {
            log::warn!("boot logos: audio {e}");
            None
        }
    }
}
