// SPDX-License-Identifier: Apache-2.0
//! amb19: retail world ambience = the positioned ambient emitters of
//! `amb_<district>.cts` (#Ambients / #Negative Regions), loaded from the
//! packfiles by the sfx loader thread and run on the main thread inside
//! [`super::Sfx`].
//!
//! Data (VERIFIED from the files): each `$Ambient` names a navpoint (game-space
//! `$Pos`, `$Orient` yaw), a `$Shape` (Sphere inner/outer radius, Box inner/outer
//! dimensions, Cylinder radius + height), an `$Inner Offset`, and one or more
//! `$Emitter`s (volume, min/max delay ms, ToD window hhmm with fade ms, play type
//! In Order / Random, `+File` list of `amb_*.wav` = Ambients XACT cue names).
//! `$Negative` regions carry a `$Min Volume` for everything outside them (store
//! and church interiors).
//! GUESSED until the recomp is read (s19-amb_emitters): linear gain from the
//! outer to the inner shape, dimensions are full sizes, delay 0/0 = continuous,
//! one-shot gap = rand(min,max) after the sound ends, ToD 0/0 = always and
//! windows wrap past midnight, box yaw sign.

use glam::Vec3;
use stilwater_audio::{Bus, VoiceId, VoiceOpts, VoiceUpdate};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Sphere { inner: f32, outer: f32 },
    /// Full dimensions (x, y, z) in the navpoint frame.
    Box { inner: Vec3, outer: Vec3 },
    Cylinder { inner_r: f32, outer_r: f32, inner_h: f32, outer_h: f32 },
}

#[derive(Clone, Debug, Default)]
pub struct EmitDef {
    pub name: String,
    pub volume: f32,
    pub min_delay: f32,
    pub max_delay: f32,
    pub min_tod: u32,
    pub max_tod: u32,
    pub fade_in: f32,
    pub fade_out: f32,
    pub random: bool,
    /// XACT cue names (upper-case file stems).
    pub files: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct AmbDef {
    pub name: String,
    pub file: String,
    /// Game-space navpoint position.
    pub pos: Vec3,
    pub yaw: f32,
    pub shape: Shape,
    pub offset: Vec3,
    pub emitters: Vec<EmitDef>,
}

#[derive(Clone, Debug)]
pub struct NegDef { pub name: String, pub pos: Vec3, pub yaw: f32, pub shape: Shape, pub offset: Vec3, pub min_volume: f32 }

#[derive(Clone, Debug, Default)]
pub struct AmbWorld { pub ambients: Vec<AmbDef>, pub negatives: Vec<NegDef> }

fn num(s: &str) -> f32 { s.trim().trim_matches(|c| c == '[' || c == ']').trim().parse().unwrap_or(0.0) }
fn vec3(s: &str) -> Option<Vec3> {
    let s = s.trim().strip_prefix('<')?.strip_suffix('>')?;
    let v: Vec<f32> = s.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    (v.len() == 3).then(|| Vec3::new(v[0], v[1], v[2]))
}
fn quoted(s: &str) -> String { s.trim().trim_matches('"').to_owned() }

/// Parse one `.cts` (its #Navpoints, #Ambients and #Negative Regions) into `w`.
pub fn parse_into(w: &mut AmbWorld, file: &str, text: &str) {
    let mut navs: std::collections::HashMap<String, (Vec3, f32)> = std::collections::HashMap::new();
    // pass 1: navpoints
    let mut cur: Option<String> = None;
    let mut sect = "";
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('#') { sect = if l.starts_with("#Navpoints") { "nav" } else { "" }; continue; }
        if sect != "nav" { continue; }
        let Some((k, v)) = l.split_once(':') else { continue };
        match k.trim() {
            "$Navpoint" => { let n = quoted(v).to_ascii_lowercase(); navs.insert(n.clone(), (Vec3::ZERO, 0.0)); cur = Some(n); }
            "$Pos" => if let (Some(n), Some(p)) = (&cur, vec3(v)) { if let Some(e) = navs.get_mut(n) { e.0 = p; } },
            "$Orient" => if let Some(n) = &cur { if let Some(e) = navs.get_mut(n) { e.1 = num(v); } }, // [I] = identity -> 0
            _ => {}
        }
    }
    // pass 2: ambients + negatives
    #[derive(Default)]
    struct B { kind: u8, name: String, nav: String, shape: String, ri: f32, ro: f32, hi: f32, ho: f32, di: Vec3, dout: Vec3, off: Vec3, minv: f32, ems: Vec<EmitDef> }
    let mut blocks: Vec<B> = Vec::new();
    let mut b: Option<B> = None;
    sect = "";
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('#') {
            if let Some(x) = b.take() { blocks.push(x); }
            sect = if l.starts_with("#Ambients") { "amb" } else if l.starts_with("#Negative") { "neg" } else { "" };
            continue;
        }
        if sect.is_empty() { continue; }
        if l.starts_with("+File") {
            if let Some(e) = b.as_mut().and_then(|b| b.ems.last_mut()) {
                if let Some((_, v)) = l.split_once(':') {
                    let f = quoted(v);
                    let stem = f.strip_suffix(".wav").or_else(|| f.strip_suffix(".WAV")).unwrap_or(&f).to_ascii_uppercase();
                    if !stem.is_empty() { e.files.push(stem); }
                }
            }
            continue;
        }
        let Some((k, v)) = l.split_once(':') else { continue };
        let k = k.trim();
        if k == "$Ambient" || k == "$Negative" {
            if let Some(x) = b.take() { blocks.push(x); }
            b = Some(B { kind: if k == "$Ambient" { 0 } else { 1 }, name: quoted(v), ..Default::default() });
            continue;
        }
        let Some(x) = b.as_mut() else { continue };
        match k {
            "$Navpoint" => x.nav = quoted(v).to_ascii_lowercase(),
            "$Shape" => x.shape = quoted(v),
            "$Inner Radius" => x.ri = num(v),
            "$Outer Radius" => x.ro = num(v),
            "$Inner Height" => x.hi = num(v),
            "$Outer Height" => x.ho = num(v),
            "$Inner Dimensions" => x.di = vec3(v).unwrap_or(Vec3::ZERO),
            "$Outer Dimensions" => x.dout = vec3(v).unwrap_or(Vec3::ZERO),
            "$Inner Offset" => x.off = vec3(v).unwrap_or(Vec3::ZERO),
            "$Min Volume" => x.minv = num(v),
            "$Emitter" => x.ems.push(EmitDef { name: quoted(v), volume: 1.0, ..Default::default() }),
            _ => if let Some(e) = x.ems.last_mut() {
                match k {
                    "$Volume" => e.volume = num(v),
                    "$Min Delay" => e.min_delay = num(v) / 1000.0,
                    "$Max Delay" => e.max_delay = num(v) / 1000.0,
                    "$Min ToD" => e.min_tod = num(v).max(0.0) as u32,
                    "$Max ToD" => e.max_tod = num(v).max(0.0) as u32,
                    "$ToD Fade In" => e.fade_in = num(v) / 1000.0,
                    "$ToD Fade Out" => e.fade_out = num(v) / 1000.0,
                    "$Play Type" => e.random = quoted(v).eq_ignore_ascii_case("random"),
                    _ => {}
                }
            },
        }
    }
    if let Some(x) = b.take() { blocks.push(x); }
    for x in blocks {
        let Some(&(pos, yaw)) = navs.get(&x.nav) else { continue };
        let shape = match x.shape.as_str() {
            "Box" => Shape::Box { inner: x.di, outer: x.dout.max(x.di) },
            "Cylinder" => Shape::Cylinder { inner_r: x.ri, outer_r: x.ro.max(x.ri), inner_h: x.hi, outer_h: x.ho.max(x.hi) },
            _ => Shape::Sphere { inner: x.ri, outer: x.ro.max(x.ri) },
        };
        if x.kind == 0 {
            let ems: Vec<EmitDef> = x.ems.into_iter().filter(|e| !e.files.is_empty() && e.volume > 0.0).collect();
            if !ems.is_empty() { w.ambients.push(AmbDef { name: x.name, file: file.to_owned(), pos, yaw, shape, offset: x.off, emitters: ems }); }
        } else {
            w.negatives.push(NegDef { name: x.name, pos, yaw, shape, offset: x.off, min_volume: x.minv.clamp(0.0, 1.0) });
        }
    }
}

/// Listener point (game space) in the shape's local frame (GUESSED yaw sign).
fn local(p: Vec3, pos: Vec3, yaw: f32) -> Vec3 {
    let d = p - pos;
    let (s, c) = yaw.sin_cos();
    Vec3::new(d.x * c - d.z * s, d.y, d.x * s + d.z * c)
}

/// Signed distance to a centred box with full size `dim` (negative inside).
fn sd_box(q: Vec3, dim: Vec3) -> f32 {
    let d = q.abs() - dim * 0.5;
    d.max(Vec3::ZERO).length() + d.max_element().min(0.0)
}
fn sd_cyl(q: Vec3, r: f32, h: f32) -> f32 {
    let dr = Vec3::new(q.x, 0.0, q.z).length() - r;
    let dh = q.y.abs() - h * 0.5;
    let o = glam::Vec2::new(dr.max(0.0), dh.max(0.0)).length();
    o + dr.max(dh).min(0.0)
}

/// 0 outside the outer shape, 1 inside the inner shape, linear between (GUESSED curve).
pub fn weight(shape: &Shape, pos: Vec3, yaw: f32, offset: Vec3, p_game: Vec3) -> f32 {
    let q = local(p_game, pos, yaw);
    let qi = q - offset;
    let (si, so) = match *shape {
        Shape::Sphere { inner, outer } => (qi.length() - inner, q.length() - outer),
        Shape::Box { inner, outer } => (sd_box(qi, inner), sd_box(q, outer)),
        Shape::Cylinder { inner_r, outer_r, inner_h, outer_h } => (sd_cyl(qi, inner_r, inner_h), sd_cyl(q, outer_r, outer_h.max(1.0))),
    };
    if so >= 0.0 { return 0.0; }
    if si <= 0.0 { return 1.0; }
    (-so / (si - so)).clamp(0.0, 1.0)
}

/// Rough outer extent (for the cheap pre-cull).
pub fn reach(shape: &Shape, offset: Vec3) -> f32 {
    offset.length() + match *shape {
        Shape::Sphere { outer, .. } => outer,
        Shape::Box { outer, .. } => outer.length() * 0.5,
        Shape::Cylinder { outer_r, outer_h, .. } => outer_r + outer_h * 0.5,
    }
}

/// ToD window in hhmm; 0/0 = always; wraps past midnight.
pub fn tod_active(min: u32, max: u32, hour: f32) -> bool {
    if min == 0 && max == 0 { return true; }
    let h = hour.rem_euclid(24.0);
    let t = h.floor() as u32 * 100 + ((h.fract() * 60.0) as u32).min(59);
    if min <= max { (min..max).contains(&t) } else { t >= min || t < max }
}

/// Per-emitter runtime state.
#[derive(Default)]
pub struct EmRt { pub voice: Option<VoiceId>, pub looping: bool, pub until: f64, pub next_at: f64, pub idx: usize, pub tod_gain: f32, pub base: f32, pub last_vol: f32, pub cue: String, pub armed: bool }

/// amb19: the world ambience runtime (owned by Sfx).
#[derive(Default)]
pub struct AmbRt {
    pub world: AmbWorld,
    /// [ambient][emitter]
    pub rt: Vec<Vec<EmRt>>,
    /// precomputed (game-space centre, reach)
    pub cull: Vec<(Vec3, f32)>,
    pub t: f64,
    pub loaded: bool,
    /// listener scale from negative regions (also used for the 2D city bed)
    pub neg_scale: f32,
    pub status: String,
    pub plays: u64,
    /// neg_scale last applied to the 2D city bed
    pub bed_sent: f32,
}

/// Max simultaneous ambient emitter voices (GUESSED; retail limit unknown).
const MAX_VOICES: usize = 20;
/// Ambient emitter level over the retail `$Volume` (GUESSED: the 2D walla bed was 0.45).
pub const AMB_GAIN: f32 = 2.2; // audio20: was 1.6 (Ambient bus peaked only 0.06-0.14 in the normal game, under traffic 0.3-0.46; GUESSED +3 dB)

impl AmbRt {
    pub fn set_world(&mut self, w: AmbWorld) {
        self.rt = w.ambients.iter().map(|a| a.emitters.iter().map(|_| EmRt::default()).collect()).collect();
        self.cull = w.ambients.iter().map(|a| (a.pos, reach(&a.shape, a.offset))).collect();
        self.world = w;
        self.loaded = true;
        self.neg_scale = 1.0;
    }
}

impl super::Sfx {
    /// amb19: start one ambient cue; returns (voice, seconds, cue gain).
    fn amb_start(&mut self, cue: &str, pos: Option<Vec3>, vol: f32, looping: bool) -> Option<(VoiceId, f32, f32)> {
        self.request(cue);
        let k = cue.to_ascii_uppercase();
        let n = self.cache.get(&k)?.clips.len();
        if n == 0 { return None; }
        let i = (self.rand() % n as u64) as usize;
        let l = self.cache.get(&k)?;
        let c = &l.clips[i];
        let base = l.gain * l.params.vol;
        let secs = c.pcm.len() as f32 / 2.0 / c.sample_rate.max(1) as f32;
        let loop_end = if looping { Some(c.loop_end.unwrap_or(c.pcm.len() / 2)) } else { None };
        let loop_start = if looping { c.loop_start.min(loop_end.unwrap_or(0).saturating_sub(1)) } else { 0 };
        let spec = stilwater_audio::VoiceSpec { pcm: c.pcm.clone(), sample_rate: c.sample_rate, volume: vol * base, pan: 0.0, position: pos, loop_start, loop_end, pitch: 1.0 };
        // gain is ours (shape weight); the mixer only pans: huge min/max distance.
        let opts = VoiceOpts { bus: Bus::Ambient, min_dist: if pos.is_some() { 1.0e6 } else { 0.0 }, max_dist: if pos.is_some() { 2.0e6 } else { 0.0 } };
        let id = self.out.play_ex(spec, opts).ok()?;
        self.triggered += 1;
        self.amb_rt.plays += 1;
        log::debug!("amb19: play {cue} {pos:?} vol {vol:.2} {secs:.1}s loop {looping}");
        Some((id, secs, base))
    }

    /// amb19: run the retail emitters for listener `ear` (engine space). `live` = gameplay audible.
    pub(super) fn amb_frame(&mut self, ear: Vec3, hour: f32, dt: f32, live: bool) {
        if !self.amb_rt.loaded { return; }
        let dt = dt.clamp(0.0, 0.25);
        self.amb_rt.t += dt as f64;
        let now = self.amb_rt.t;
        let pg = Vec3::new(-ear.x, ear.y, ear.z); // engine -> game space (mission::defs::engine_to_game)
        // negative regions: outside sounds duck to Min Volume while the listener is inside
        let mut neg_in: Vec<(usize, f32)> = Vec::new();
        let mut neg_scale = 1.0f32;
        for (i, n) in self.amb_rt.world.negatives.iter().enumerate() {
            if (n.pos - pg).length() > reach(&n.shape, n.offset) + 1.0 { continue; }
            let w = weight(&n.shape, n.pos, n.yaw, n.offset, pg);
            if w > 0.0 { neg_in.push((i, w)); neg_scale = neg_scale.min(1.0 + (n.min_volume - 1.0) * w); }
        }
        self.amb_rt.neg_scale = neg_scale;
        let mut active_voices = 0usize;
        for a in &self.amb_rt.rt { for e in a { if e.voice.is_some() { active_voices += 1; } } }
        let mut live_names: Vec<String> = Vec::new();
        let na = self.amb_rt.world.ambients.len();
        for ai in 0..na {
            let (c, r) = self.amb_rt.cull[ai];
            let near = live && (c - pg).length() <= r + 2.0;
            let w = if near { let a = &self.amb_rt.world.ambients[ai]; weight(&a.shape, a.pos, a.yaw, a.offset, pg) } else { 0.0 };
            let any_voice = self.amb_rt.rt[ai].iter().any(|e| e.voice.is_some() || e.armed);
            if w <= 0.0 && !any_voice { continue; }
            // is the emitter inside a negative region the listener is in? then it is not ducked
            let duck = if neg_in.is_empty() { 1.0 } else {
                let a = &self.amb_rt.world.ambients[ai];
                let centre = a.pos;
                let mut s = 1.0f32;
                for &(ni, nw) in &neg_in { let n = &self.amb_rt.world.negatives[ni]; if weight(&n.shape, n.pos, n.yaw, n.offset, centre) <= 0.0 { s = s.min(1.0 + (n.min_volume - 1.0) * nw); } }
                s
            };
            let ne = self.amb_rt.rt[ai].len();
            for ei in 0..ne {
                let (vol, min_d, max_d, fade_in, fade_out, on, nfiles, random) = {
                    let e = &self.amb_rt.world.ambients[ai].emitters[ei];
                    (e.volume, e.min_delay, e.max_delay, e.fade_in, e.fade_out, tod_active(e.min_tod, e.max_tod, hour), e.files.len(), e.random)
                };
                let st = &mut self.amb_rt.rt[ai][ei];
                // ToD fade (real seconds)
                let target = if on { 1.0 } else { 0.0 };
                let rate = if on { if fade_in > 0.0 { dt / fade_in } else { 1.0 } } else if fade_out > 0.0 { dt / fade_out } else { 1.0 };
                if !st.armed && w > 0.0 { st.tod_gain = target; } // entering range: no fade-in from 0 at the window edge
                st.tod_gain = if st.tod_gain < target { (st.tod_gain + rate).min(target) } else { (st.tod_gain - rate).max(target) };
                let g = vol * w * st.tod_gain * duck * AMB_GAIN;
                let continuous = min_d <= 0.0 && max_d <= 0.0;
                if w <= 0.0 || st.tod_gain <= 0.0 {
                    // leaving: loops fade, one-shots finish
                    if let Some(v) = st.voice.take() { if st.looping { self.out.fade_out(v, 1.0); } else if now < st.until { st.voice = Some(v); } }
                    if w <= 0.0 { st.armed = false; }
                    continue;
                }
                if !st.armed {
                    st.armed = true;
                    // stagger the first one-shot so a district does not fire everything at once
                    st.next_at = now + if continuous { 0.0 } else { (self.rng % 1000) as f64 / 1000.0 * min_d.max(1.0) as f64 };
                    self.rng ^= self.rng << 13; self.rng ^= self.rng >> 7; self.rng ^= self.rng << 17;
                }
                // finished?
                if let Some(v) = st.voice { if !st.looping && now >= st.until { st.voice = None; } else if st.looping && !self.out.is_active(v) { st.voice = None; } }
                let st = &mut self.amb_rt.rt[ai][ei];
                if let Some(v) = st.voice {
                    let full = g * st.base;
                    if (full - st.last_vol).abs() > 0.004 { self.out.update(v, VoiceUpdate { volume: Some(full), pitch: None, position: None }); st.last_vol = full; }
                    live_names.push(st.cue.clone());
                    continue;
                }
                if now < st.next_at || active_voices >= MAX_VOICES { continue; }
                // pick the file
                let idx = if random && nfiles > 1 { (self.rand() % nfiles as u64) as usize } else { self.amb_rt.rt[ai][ei].idx % nfiles };
                let cue = self.amb_rt.world.ambients[ai].emitters[ei].files[idx].clone();
                let looping = continuous && nfiles == 1;
                // one-shots: at the emitter (outside its inner shape) or around the listener (inside)
                let pos = if looping { None } else {
                    let a = &self.amb_rt.world.ambients[ai];
                    let centre_e = Vec3::new(-a.pos.x, a.pos.y, a.pos.z);
                    if w < 1.0 { Some(centre_e) } else {
                        let r = self.rand();
                        let ang = (r & 0xffff) as f32 / 65536.0 * std::f32::consts::TAU;
                        let d = 8.0 + ((r >> 16) % 1200) as f32 / 100.0;
                        Some(ear + Vec3::new(ang.cos() * d, 2.0, ang.sin() * d))
                    }
                };
                match self.amb_start(&cue, pos, g, looping) {
                    Some((v, secs, base)) => {
                        active_voices += 1;
                        let gap = if continuous { 0.0 } else { min_d + (self.rand() % 10_000) as f32 / 10_000.0 * (max_d - min_d).max(0.0) };
                        let st = &mut self.amb_rt.rt[ai][ei];
                        st.voice = Some(v); st.looping = looping; st.base = base; st.last_vol = g * base; st.cue = cue.clone();
                        st.until = now + secs as f64; st.next_at = st.until + gap as f64; st.idx = idx + 1;
                        live_names.push(cue);
                    }
                    None => {
                        // not decoded yet (requested) or missing: retry soon / skip a missing file
                        let st = &mut self.amb_rt.rt[ai][ei];
                        if self.failed.contains(&cue) { st.idx = idx + 1; st.next_at = now + 2.0; } else { st.next_at = now + 0.25; }
                    }
                }
            }
        }
        live_names.sort(); live_names.dedup();
        self.amb_rt.status = format!("emit {} voices neg {:.2} [{}]", self.amb_rt.plays, neg_scale, live_names.iter().take(10).cloned().collect::<Vec<_>>().join(","));
        let _ = active_voices;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SAMPLE: &str = "#Navpoints\n$Navpoint:\t\"n1\"\n$Type:\t\"ground\"\n$Pos:\t\t<-10 0 20>\n$Orient:\t[I]\n+Chunk:\t\"c\"\n\n$Navpoint:\t\"n2\"\n$Pos:\t<0 0 0>\n$Orient:\t[0.5]\n#Ambients\n// ---\n\n$Ambient:\t\"a1\"\n\t$Navpoint:\t\"n1\"\n\t$Shape:\t\"Sphere\"\n\t\t$Inner Radius:\t4.00\n\t\t$Outer Radius:\t40.00\n\t$Inner Offset:\t<0 0 0>\n\t$Emitter:\t\"list_conv\"\n\t\t$Volume:\t0.4000\n\t\t$Min Delay:\t5000\n\t\t$Max Delay:\t15000\n\t\t$Min ToD:\t800\n\t\t$Max ToD:\t1200\n\t\t$ToD Fade In:\t20000\n\t\t$ToD Fade Out:\t20000\n\t\t$Play Type:\t\"Random\"\n\t\t+File:\t\"amb_ext_dia_apt_b_10.wav\"\n\t\t+File:\t\"amb_res_hh_1.wav\"\n\t+Masked\n#Negative Regions\n$Negative:\t\"g\"\n\t$Navpoint:\t\"n2\"\n\t$Shape:\t\"Box\"\n\t\t$Inner Dimensions:\t<4 4 4>\n\t\t$Outer Dimensions:\t<8 8 8>\n\t$Inner Offset:\t<0 0 0>\n\t$Min Volume:\t0.300\n#End\n";
    #[test] fn parse_sample() {
        let mut w = AmbWorld::default();
        parse_into(&mut w, "t.cts", SAMPLE);
        assert_eq!(w.ambients.len(), 1);
        let a = &w.ambients[0];
        assert_eq!(a.pos, Vec3::new(-10.0, 0.0, 20.0));
        assert_eq!(a.shape, Shape::Sphere { inner: 4.0, outer: 40.0 });
        let e = &a.emitters[0];
        assert!(e.random && (e.volume - 0.4).abs() < 1e-6 && (e.min_delay - 5.0).abs() < 1e-6 && e.min_tod == 800 && e.max_tod == 1200);
        assert_eq!(e.files, vec!["AMB_EXT_DIA_APT_B_10".to_owned(), "AMB_RES_HH_1".to_owned()]);
        assert_eq!(w.negatives.len(), 1);
        assert!((w.negatives[0].min_volume - 0.3).abs() < 1e-6 && (w.negatives[0].yaw - 0.5).abs() < 1e-6);
    }
    #[test] fn weights() {
        let s = Shape::Sphere { inner: 4.0, outer: 40.0 };
        assert_eq!(weight(&s, Vec3::ZERO, 0.0, Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0)), 1.0);
        assert_eq!(weight(&s, Vec3::ZERO, 0.0, Vec3::ZERO, Vec3::new(50.0, 0.0, 0.0)), 0.0);
        let m = weight(&s, Vec3::ZERO, 0.0, Vec3::ZERO, Vec3::new(22.0, 0.0, 0.0));
        assert!((m - 0.5).abs() < 0.01, "{m}");
        let b = Shape::Box { inner: Vec3::splat(4.0), outer: Vec3::splat(8.0) };
        assert_eq!(weight(&b, Vec3::ZERO, 0.3, Vec3::ZERO, Vec3::new(1.0, 0.0, 1.0)), 1.0);
        assert_eq!(weight(&b, Vec3::ZERO, 0.0, Vec3::ZERO, Vec3::new(5.0, 0.0, 0.0)), 0.0);
        let c = Shape::Cylinder { inner_r: 2.0, outer_r: 10.0, inner_h: 4.0, outer_h: 8.0 };
        assert!(weight(&c, Vec3::ZERO, 0.0, Vec3::ZERO, Vec3::new(6.0, 0.0, 0.0)) > 0.4);
    }
    #[test] fn tod() {
        assert!(tod_active(0, 0, 3.0));
        assert!(tod_active(800, 1200, 9.5) && !tod_active(800, 1200, 12.5));
        assert!(tod_active(2000, 600, 23.0) && tod_active(2000, 600, 2.0) && !tod_active(2000, 600, 12.0));
    }
    /// Real data: SR1_AMB_CTS = research\interiors\cts dir.
    #[test] fn real_files() {
        let Ok(dir) = std::env::var("SR1_AMB_CTS") else { return };
        let mut w = AmbWorld::default();
        for f in std::fs::read_dir(&dir).unwrap().flatten() {
            let n = f.file_name().to_string_lossy().to_string();
            if n.starts_with("amb_") && !n.starts_with("amb_mp") { parse_into(&mut w, &n, &std::fs::read_to_string(f.path()).unwrap_or_default()); }
        }
        eprintln!("amb19: {} ambients {} negatives", w.ambients.len(), w.negatives.len());
        assert!(w.ambients.len() > 400);
    }
}
