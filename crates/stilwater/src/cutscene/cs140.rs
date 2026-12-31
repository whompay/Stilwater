// SPDX-License-Identifier: Apache-2.0
//! cs140: s140 cutscene fixes (SR1_ISSUES #198 #207 #197). Switches STILWATER_<TAG>140, default ON, =0 old.

use glam::{Mat4, Vec3};

fn sw(name: &str) -> bool { std::env::var(name).map_or(true, |v| v.trim() != "0") }

/// #198 LIE140: a cutscene actor lying on the ground (death / knocked-down clip) can float when the collision ground
/// under his body is lower than where the clip puts him. FEET120 only lifts actors whose soles sink; nothing lowered a
/// body lying above the ground. STILWATER_LIE140=0 = old.
pub fn lie_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| sw("STILWATER_LIE140"))
}

/// Max lowering (m). GUESSED.
pub const LIE_MAX_M: f32 = 0.30;
/// Rest clearance of the lowest body joint (hand / foot / pelvis joint centre) of a body lying ON the ground (m).
/// GUESSED from the tss_intro shot 47 bodies that touch the street (vka 0.004, wra 0.023, lcc 0.061 - job 14852).
pub const LIE_REST_M: f32 = 0.06;

/// LIE140: (lowering m, pelvis over root, lowest joint over the ground, pelvis over the ground) for a low body:
/// pelvis < 0.6 m over the root (standing ~1.0). Lowered only when the pelvis is < 0.45 m over the collision ground
/// (a passenger seated in a car is higher over the road) and the lowest of pelvis / spine / head / hands / feet is
/// more than LIE_REST_M + 3 cm over the ground under it; weighted in while the body goes down (pelvis 0.6 -> 0.35 m).
/// (v1 used authored floor - ground = 0.15 m in shot 47: wrong, those clips already lie on the lower street -> sank.)
pub fn lie_drop(rig: &sr_anim::Rig, global: &[Mat4], tr: &Mat4, ground: &impl Fn(Vec3) -> Option<f32>) -> Option<(f32, f32, f32, f32)> {
    let pi = rig.find("Pelvis")?;
    let gp = global.get(pi)?;
    let m = *tr * Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
    let pel = m.transform_point3(gp.w_axis.truncate());
    let h = pel.y - tr.w_axis.y;
    if h > 0.6 { return None; }
    let clear = pel.y - ground(pel)?;
    let minc = ["Pelvis", "Spine1", "Head", "L-Foot", "R-Foot", "L-Hand", "R-Hand", "L-Toe0", "R-Toe0"].iter().filter_map(|n| {
        let p = m.transform_point3(global.get(rig.find(n)?)?.w_axis.truncate());
        Some(p.y - ground(p)?)
    }).fold(f32::INFINITY, f32::min);
    if !minc.is_finite() { return None; }
    let gap = minc - LIE_REST_M;
    if clear > 0.45 || gap <= 0.03 || gap > LIE_MAX_M { return Some((0.0, h, minc, clear)); }
    let w = ((0.6 - h) / 0.25).clamp(0.0, 1.0);
    Some((gap * w, h, minc, clear))
}

/// LIE140 log: once per actor per 0.5 s of cutscene time for every low body (evidence for the LOOK).
pub fn lie_log(scene: &str, actor: &str, t: f32, drop: f32, h: f32, minc: f32, clear: f32) {
    static M: std::sync::Mutex<Vec<(String, i32)>> = std::sync::Mutex::new(Vec::new());
    let Ok(mut m) = M.lock() else { return };
    let slot = (t * 2.0) as i32;
    if let Some(e) = m.iter_mut().find(|e| e.0 == actor) { if e.1 == slot { return; } e.1 = slot; } else { m.push((actor.to_owned(), slot)); }
    log::info!("lie140: {scene} t {t:.2} {actor} pelvis over root {h:.3} over ground {clear:.3}, lowest joint over ground {minc:.3} -> lowered {drop:.3}{}", if lie_on() { "" } else { " (LIE140=0: not applied)" });
}

/// #197 FLASH140: tss_intro shot 36 (66.03-66.73 s) close-up of CS_wra (blue headband, AK47): his 3 retail flashes
/// (cs_tss_intro_02#66, matched to his muzzle 0.21 m) were all dropped because the muzzle is 0.46-0.49 m from the lens
/// (cut32 rule: a flash within 0.5 m fills the screen -> tracer only, and the tracer runs away from the camera).
/// VERIFIED jobs 14853/14854 log 'cam 0.46 m (no flash: at the lens)'; the barrel points sideways across the frame.
/// NOW: the at-the-lens limit is FLASH_LENS_M 0.3 m (GUESSED; 0.46 m is a normal close-up, the flash sprite does not
/// fill the screen there); closer than that a barrel pointing away from the lens still flashes a bit down the barrel
/// (>= 0.3 m from the lens, max 0.3 m down the barrel). STILWATER_FLASH140=0 = old (0.5 m, no flash).
pub fn flash_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| sw("STILWATER_FLASH140"))
}
pub const FLASH_LENS_M: f32 = 0.3;

pub fn flash_at(m: Vec3, d: Vec3, cam: Vec3) -> Option<Vec3> {
    if !flash_on() { return None; }
    if m.distance(cam) >= FLASH_LENS_M { return Some(m); }
    let away = (m - cam).normalize_or_zero().dot(d.normalize_or_zero());
    if away < 0.3 { return None; }
    let mut s = 0.0;
    while s <= 0.3 {
        let f = m + d.normalize_or_zero() * s;
        if f.distance(cam) >= FLASH_LENS_M { return Some(f); }
        s += 0.02;
    }
    None
}

/// #207 CSMIX140 (USER s139: tss_intro gunshots sound doubled / clipping). MEASURED (job 14850, out/s140/cs140/wav,
/// an207*.py): the 4 CUT_TSS_INTRO_V3 stems are parallel layers (0 stereo score, 1 stereo fx, 2 mono fx, 3 mono dialogue)
/// and each gunshot sits in stems 0, 2 AND 3 at once (stem 2 vs 3 zero lag, ncc 0.5-0.6). Played as 4 voices at volume
/// 1.0 their sum peaks at 2.49x full scale (81467; 55244 samples over full scale; stem 3 alone 2432 hard-clipped
/// samples) -> the output's block limiter (10 ms blocks, instant attack, 0.2 %/block release) slams the whole mix down at
/// every shot and the rest hard-clips (live pre-limiter peak 1.32 at 47-70 s). No other cue plays a gunshot in the
/// cutscene (cs140 sfx diag: 0 gameplay one-shots; flash118/intro113/csfx118 are visual only).
/// NOW: the stems are premixed once on the decode thread into ONE stereo voice through a look-ahead limiter
/// (ceiling -1 dBFS, 5 ms look-ahead ramp, 150 ms release; GUESSED values, standard mastering limiter), mono stems at
/// -3 dB per side (XACT mono pan law, GUESSED; VERIFIED job 14852: all 4 stems have the same XSB sound volume + category
/// 1 'Default', so retail applies no per-stem gain of its own): no hard clip,
/// no output-limiter pumping. Retail mixes the stems in XACT (not verified how). STILWATER_CSMIX140=0 = old (4 voices).
pub fn csmix_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| sw("STILWATER_CSMIX140"))
}

const MIX_CEIL: f32 = 0.891 * 32767.0; // -1 dBFS
const MIX_LOOKAHEAD_S: f32 = 0.005;
const MIX_RELEASE_S: f32 = 0.150;

/// CSMIX140: sum the stems (same rate; mono stems are already stereo, resample_stereo) and limit. None = nothing to mix.
pub fn premix(cue: &str, clips: &[(String, stilwater_audio::SoundClip)]) -> Option<stilwater_audio::SoundClip> {
    let sr = clips.first()?.1.sample_rate;
    if clips.iter().any(|(_, c)| c.sample_rate != sr || c.channels != 2) || sr == 0 { return None; }
    let frames = clips.iter().map(|(_, c)| c.pcm.len() / 2).max()?;
    let mut acc = vec![0f32; frames * 2];
    // mono stems (decoded as L == R) at -3 dB per side: XACT's default mono -> stereo / centre downmix (GUESSED pan law)
    let mut monos = 0;
    for (_, c) in clips {
        let mono = c.pcm.chunks_exact(2).all(|f| f[0] == f[1]);
        let k = if mono { monos += 1; std::f32::consts::FRAC_1_SQRT_2 } else { 1.0 };
        for (a, &v) in acc.iter_mut().zip(&c.pcm) { *a += v as f32 * k; }
    }
    // per-frame target gain, then a backward ramp (gain is already down when the peak arrives) and a forward release
    let mut g: Vec<f32> = acc.chunks_exact(2).map(|f| { let p = f[0].abs().max(f[1].abs()); if p > MIX_CEIL { MIX_CEIL / p } else { 1.0 } }).collect();
    let (over, raw_peak) = (g.iter().filter(|&&x| x < 1.0).count(), acc.iter().fold(0f32, |m, v| m.max(v.abs())));
    let att = 1.0 / (MIX_LOOKAHEAD_S * sr as f32);
    let rel = 1.0 / (MIX_RELEASE_S * sr as f32);
    for i in 1..g.len() { let lim = g[i - 1] + rel; if g[i] > lim { g[i] = lim; } }
    for i in (0..g.len().saturating_sub(1)).rev() { let lim = g[i + 1] + att; if g[i] > lim { g[i] = lim; } }
    let gmin = g.iter().fold(1f32, |m, &x| m.min(x));
    let reduced = g.iter().filter(|&&x| x < 0.99).count();
    let mut pcm = Vec::with_capacity(frames * 2);
    let mut peak = 0f32;
    for (f, gi) in acc.chunks_exact(2).zip(&g) {
        for v in f { let y = (v * gi).clamp(-32768.0, 32767.0); peak = peak.max(y.abs()); pcm.push(y as i16); }
    }
    log::info!("csmix140: {cue}: {} stems premixed ({monos} mono at -3 dB), {frames} frames: raw sum peak {:.2}x full scale ({over} frames over -1 dBFS) -> limited peak {:.2}x, min gain {:.2}, gain < 0.99 for {:.2} s of {:.1} s",
        clips.len(), raw_peak / 32767.0, peak / 32767.0, gmin, reduced as f32 / sr as f32, frames as f32 / sr as f32);
    Some(stilwater_audio::SoundClip { pcm, sample_rate: sr, channels: 2, loop_start: 0, loop_end: None })
}

/// #207 evidence: XACT sound properties of the TSS_INTRO soundtrack stems + the global categories.
/// `test --release -p stilwater --bin stilwater cs140_stems -- --nocapture`
#[cfg(test)]
mod tests {
    #[test]
    fn cs140_stems() {
        let Some(dir) = crate::find_packfiles(None) else { eprintln!("cs140: no packfiles"); return };
        let packs = sr_formats::vpp::PackSet::open_dir(&dir).expect("packs");
        let xsb = packs.read("CUTSCENES.xsb").expect("xsb");
        let bank = sr_xact::SoundBank::parse(&xsb).expect("parse");
        for c in bank.list_cues().filter(|c| c.name.to_ascii_uppercase().starts_with("CUT_TSS_INTRO") || c.name.to_ascii_uppercase().starts_with("CUT_TSS01_SCENE01")) {
            for &si in &c.sound_indices {
                let s = &bank.sounds[si];
                eprintln!("cs140 stem {} flags {:#x} sound {si} flags {:#x} cat {} u3 {} vol {} u6 {} len {} tracks {} raw {:02x?}", c.name, c.flags, s.flags, s.category, s.unknown_3, s.volume, s.unknown_6, s.entry_length, s.tracks.len(), &s.raw[..s.raw.len().min(24)]);
            }
        }
        if let Ok(b) = packs.read("saintsrow.xgs") && let Ok(g) = sr_xact::xgs::GlobalSettings::parse(&b) {
            for (i, c) in g.categories.iter().enumerate() { eprintln!("cs140 xgs category {i} {} raw {:02x?}", c.name, c.raw); }
        }
    }
}
