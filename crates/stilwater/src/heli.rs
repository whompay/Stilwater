// SPDX-License-Identifier: Apache-2.0
//! heli47: one flyable SR2 helicopter (OPT-IN: STILWATER_HELI47=1).
//!
//! - Mesh: the retail `<heli>.car_pc` (sr2veh42 reader, sr2tex42 textures) through sr2cars42's
//!   `build_car` / drive's `upload`, like bike42. The rotor parts (car_pc part kind 27, VERIFIED
//!   dump _engine_scratch/s47/sr2/heli47/heli_dump.txt) are cut out of the body as one group per
//!   kind-27 root part and uploaded as "wheel" models so they can spin.
//! - Flight: `sr_vehicle::heli::HeliSim` with the retail `<Vehicle_Type><Helicopter>` values of
//!   `<heli>_veh.xtbl` (values VERIFIED, meaning + model GUESSED).
//! - Spawn: on the ground 14 m in front of the player when the game starts (--pos near the
//!   church = the "pad"), or at STILWATER_HELI47_POS="x y z". STILWATER_HELI47_NAME picks the heli
//!   (default heli_standard_01 'Horizon').
//! - Keys while flying: F get in / out (on the ground), W/S nose down / up, A/D turn, Q/E bank,
//!   Space climb, Left Shift / Left Ctrl descend.
//! - Camera: retail vehicle_cameras.xtbl heli_standard_01: Follow_Distance 22, Lookat_Offset y 3.
//! - QA: STILWATER_HELI47_AUTO=1 gets in after 2 s and flies a script (spool, climb, forward turn,
//!   hover).

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, channel};

use glam::{Mat4, Vec3};
use sr_render::{EntityInstance, FlyCamera, Renderer};
use sr_vehicle::heli::{HeliControls, HeliParams, HeliSim};
use winit::keyboard::KeyCode;

use crate::player::Player;

/// heli47 phase 5: the retail police heli on its own switch. STILWATER_HELI47_POLICE=1 on / =0 off;
/// unset = POLICE_DEFAULT (false until qa47 GREEN) or on with STILWATER_HELI47=1.
pub const POLICE_DEFAULT: bool = false;
pub fn police_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| match std::env::var("STILWATER_HELI47_POLICE").ok().map(|v| v.trim().to_string()) {
        Some(v) if v == "0" => false,
        Some(v) if !v.is_empty() => true,
        _ => POLICE_DEFAULT || on(),
    })
}

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_HELI47").is_ok_and(|v| v.trim() == "1"))
}

fn heli_name() -> String {
    std::env::var("STILWATER_HELI47_NAME").ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| "heli_standard_01".into())
}

const ENTER_RADIUS: f32 = 7.0;
/// heli47 phase 4: texture cache name of the rotor blur.
pub const BLUR_TEX: &str = "heli47_rotor_blur";
static CREW_LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static BLUR_LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn blur_gain() -> f32 { if crate::envc146::on() { static C146: std::sync::OnceLock<f32> = std::sync::OnceLock::new(); return *C146.get_or_init(blur_gain_raw146); } blur_gain_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn blur_gain_raw146() -> f32 {
    std::env::var("STILWATER_HELI47_BLURGAIN").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(3.0)
}
fn blur_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(blur_on_raw146); } blur_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn blur_on_raw146() -> bool {
    !std::env::var("STILWATER_HELI47_BLUR").is_ok_and(|v| v.trim() == "0")
}
/// heli47: parking pad near the church (road corner west of the 747 3 36 junction).
const PAD47: Vec3 = Vec3::new(733.0, -4.0, 36.0);
/// retail vehicle_cameras.xtbl heli_standard_01 Primary_Camera_Angle (VERIFIED values).
const CAM_FOLLOW: f32 = 22.0;
const CAM_LOOKAT_Y: f32 = 3.0;

/// One rotor group: engine-space pivot (heli space) and spin axis; `main` = the big rotor.
#[derive(Clone, Copy, Debug)]
struct Rotor {
    axis: Vec3,
    main: bool,
}

struct Loaded {
    params: HeliParams,
    data: crate::drive::CarData,
    /// per Sr2CarModel wheel (= rotor group) index
    rotors: Vec<Rotor>,
    seat: Option<Vec3>,
    /// retail engine loops (SR2 PC xwb, Foley/Engine of the _veh record)
    audio: Vec<Clip47>,
    layers: Vec<Vec<(f32, f32, f32)>>,
}

/// heli47: one decoded wave of an SR2 PC xwb: interleaved stereo i16, rate, loop (frames).
#[derive(Clone)]
pub struct Clip47 {
    pub pcm: Vec<i16>,
    pub rate: u32,
    pub loop_start: usize,
    pub loop_end: usize,
}

/// heli47: SR2 PC XACT wave bank (little-endian 'WBND' v44, VERIFIED HELI_STANDARD01.xwb head):
/// segments at 0x0c (5 x offset,len); bank data: flags, count, name[64], meta size 24, ...;
/// entry: flags_duration, format (codec bits 0-1: 0 = PCM, ch bits 2-4, rate 5-22, bit 31 = 16-bit),
/// play offset/length (bytes into segment 4), loop start/length (samples). Only 16-bit PCM decoded.
pub fn parse_xwb47(b: &[u8]) -> Vec<Clip47> {
    let u = |o: usize| -> u32 { b.get(o..o + 4).map_or(0, |x| u32::from_le_bytes([x[0], x[1], x[2], x[3]])) };
    let mut out = Vec::new();
    if b.get(0..4) != Some(b"WBND") { return out; }
    let (bank, meta, data) = (u(0x0c) as usize, u(0x14) as usize, u(0x2c) as usize);
    let count = u(bank + 4) as usize;
    let msize = (u(bank + 0x48) as usize).max(24);
    for i in 0..count.min(64) {
        let e = meta + i * msize;
        let fmt = u(e + 4);
        let (codec, ch, rate, b16) = (fmt & 3, ((fmt >> 2) & 7).max(1) as usize, (fmt >> 5) & 0x3ffff, fmt & 0x8000_0000 != 0);
        if codec != 0 || !b16 { log::info!("heli47: xwb entry {i} codec {codec} 16bit {b16} skipped"); continue; }
        let (off, len) = (data + u(e + 8) as usize, u(e + 12) as usize);
        let Some(raw) = b.get(off..off + len) else { continue };
        let mut pcm = Vec::with_capacity(len / ch * 2 / 2);
        for f in raw.chunks_exact(2 * ch) {
            let l = i16::from_le_bytes([f[0], f[1]]);
            let r = if ch > 1 { i16::from_le_bytes([f[2], f[3]]) } else { l };
            pcm.push(l);
            pcm.push(r);
        }
        let frames = pcm.len() / 2;
        let (ls, ll) = (u(e + 16) as usize, u(e + 20) as usize);
        let (loop_start, loop_end) = if ll > 0 { (ls.min(frames), (ls + ll).min(frames)) } else { (0, frames) };
        out.push(Clip47 { pcm, rate, loop_start, loop_end });
    }
    out
}

/// heli47: engine loop voices of one heli (GUESSED: wave 0 = low layer _1000, wave 1 = high layer _3000,
/// both looped; volume follows rotor spool, pitch 0.8..1.05 with rotor + climb effort).
/// heli47: `<engine>.engine_foley` (common.vpp_pc, text, VERIFIED): '#Layer' blocks of '$Set: rpm a b'.
/// HELI_STANDARD01: 4 layers, only 1-2 non-zero. GUESSED: a = volume, b = pitch offset (pitch = 1 + b),
/// layer k plays xwb wave k.
pub fn parse_engine_foley(t: &str) -> Vec<Vec<(f32, f32, f32)>> {
    let mut out: Vec<Vec<(f32, f32, f32)>> = Vec::new();
    for l in t.lines() {
        let l = l.trim();
        if l.starts_with("#Layer") { out.push(Vec::new()); continue; }
        if l.starts_with('#') { if !out.is_empty() && l.starts_with("#Gear") { break; } continue; }
        if let Some(r) = l.strip_prefix("$Set:") {
            let v: Vec<f32> = r.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            if let (Some(layer), 3) = (out.last_mut(), v.len()) { layer.push((v[0], v[1], v[2])); }
        }
    }
    out
}

fn curve(c: &[(f32, f32, f32)], rpm: f32) -> (f32, f32) {
    if c.is_empty() { return (0.0, 0.0); }
    if rpm <= c[0].0 { return (c[0].1, c[0].2); }
    for w in c.windows(2) {
        if rpm <= w[1].0 {
            let t = (rpm - w[0].0) / (w[1].0 - w[0].0).max(1e-3);
            return (w[0].1 + (w[1].1 - w[0].1) * t, w[0].2 + (w[1].2 - w[0].2) * t);
        }
    }
    let l = c[c.len() - 1];
    (l.1, l.2)
}

#[derive(Default)]
struct HeliSound {
    voices: Vec<stilwater_audio::VoiceId>,
    log: bool,
    log_t: f32,
}

impl HeliSound {
    fn frame(&mut self, clips: &[Clip47], layers: &[Vec<(f32, f32, f32)>], sim: &HeliSim, effort: f32, tag: &str) {
        if clips.is_empty() || !crate::sfx::enabled() { return; }
        let on = sim.rotor > 0.02;
        if !on {
            for v in self.voices.drain(..) { crate::sfx::heli47_stop(v); }
            return;
        }
        let pos = sim.pos + Vec3::Y * 2.0;
        // rpm GUESSED: spool -> 2500 (group Opt_RPM) at hover, + effort up to 5200 (Max_RPM)
        let rpm = sim.rotor * 2500.0 + effort.clamp(0.0, 1.0) * 2700.0;
        let lv: Vec<(f32, f32)> = (0..2).map(|k| layers.get(k).map_or((0.6, 0.0), |c| curve(c, rpm))).collect();
        let fade = sim.rotor.min(1.0).sqrt();
        if self.voices.is_empty() {
            for c in clips.iter().take(2) {
                if let Some(v) = crate::sfx::heli47_start(c.pcm.clone(), c.rate, pos, 0.0, c.loop_start, c.loop_end) { self.voices.push(v); }
            }
            if !self.log { self.log = true; log::info!("heli47: {tag} engine sound started: {} voices from {} retail waves ({:?})", self.voices.len(), clips.len(), clips.iter().map(|c| (c.rate, c.pcm.len() / 2, c.loop_start, c.loop_end)).collect::<Vec<_>>()); }
        }
        for (k, v) in self.voices.iter().enumerate() {
            let (vol, po) = lv.get(k).copied().unwrap_or((0.5, 0.0));
            crate::sfx::heli47_update(*v, pos, vol * fade, (1.0 + po).max(0.3));
        }
        self.log_t += 1.0 / 60.0;
        if self.log_t > 3.0 { self.log_t = 0.0; log::info!("heli47: {tag} sound rpm {rpm:.0} layers {lv:?} fade {fade:.2}"); }
    }
}

struct HeliMesh {
    models: crate::drive::CarModels,
    /// per car.wheels index (drive::upload's wheel index)
    rotors: Vec<Rotor>,
}

pub struct Helis {
    rx: Option<Receiver<anyhow::Result<Loaded>>>,
    mesh: Option<HeliMesh>,
    params: Option<HeliParams>,
    seat: Option<Vec3>,
    pub sim: Option<HeliSim>,
    flying: bool,
    toggle: bool,
    cam_yaw: Option<f32>,
    seat_t: f32,
    log_t: f32,
    auto_t: f32,
    started: bool,
    landed_t: f32,
    /// heli47: police heli (notoriety_spawn.xtbl police_heli)
    police: PoliceHeli,
    audio: Vec<Clip47>,
    layers: Vec<Vec<(f32, f32, f32)>>,
    sound: HeliSound,
    /// heli47 phase 3: retail pilot clips (rig + set), rider state, this frame's pose for player_pose47
    pilot_rx: Option<Receiver<Option<(sr_anim::Rig, sr_anim::sr2_carride::Sr2CarClips)>>>,
    pilot: Option<(sr_anim::Rig, sr_anim::sr2_carride::Sr2CarClips)>,
    rider: Option<sr_anim::sr2_carride::Sr2CarRider>,
    pose47: Option<(Vec<(glam::Quat, Vec3)>, Mat4)>,
    /// heli47 phase 4: rotor blur texture (retail heli_rotor.tga, kept alive here) + rotor pivots per heli
    blur_rx: Option<Receiver<Option<(u32, u32, Vec<u8>)>>>,
    blur_tex: Option<std::sync::Arc<sr_render::GpuTexture>>,
    blur_tried: bool,
    /// heli49: retail rotor-wash textures (heli_rotor_wash.effect_pc names ds_smoke_brn_haze.tga; _wtr names
    /// ds_liquid_wht.tga) loaded off-thread, uploaded as WASH_DUST49 / WASH_WTR49, kept alive here
    wash_rx49: Option<Receiver<Vec<(&'static str, Option<(u32, u32, Vec<u8>)>)>>>,
    wash_tex49: Vec<std::sync::Arc<sr_render::GpuTexture>>,
    /// heli47 phase 5: player heli hit points (retail Max_Hitpoints) + crash state (s since it died)
    heli_hp: f32,
    heli_dying: Option<f32>,
    heli_wreck: bool,
    heli_smoke_t: f32,
    /// heli48: water surface under the player heli (app.rs water48) + ditched flag
    water48: Option<f32>,
    heli_sunk: bool,
    sink_log49: f32, // heli49: sunk-heli log timer
    /// heli48: rotor wash emitter (timer, counter)
    wash48: (f32, u32),
    wash_p: Vec<WashP48>,
    /// heli50: uploaded wash texture names + last camera position (near-camera fade of the wash cards)
    wash_names50: Vec<&'static str>,
    wash_amax50: Vec<(&'static str, f32)>, // heli50: peak texture alpha per wash texture
    cam50: Vec3,
}

impl Helis {
    pub fn new() -> Self {
        let mut h = Helis { rx: None, mesh: None, params: None, seat: None, sim: None, flying: false, toggle: false, cam_yaw: None, seat_t: 0.0, log_t: 0.0, auto_t: 0.0, started: false, landed_t: 0.0, police: PoliceHeli::default(), audio: Vec::new(), layers: Vec::new(), sound: HeliSound::default(), pilot_rx: None, pilot: None, rider: None, pose47: None, blur_rx: None, blur_tex: None, blur_tried: false, heli_hp: 0.0, heli_dying: None, heli_wreck: false, heli_smoke_t: 0.0, water48: None, heli_sunk: false, sink_log49: 0.0, wash_rx49: None, wash_tex49: Vec::new(), wash48: (0.0, 0), wash_p: Vec::new(), wash_names50: Vec::new(), wash_amax50: Vec::new(), cam50: Vec3::ZERO };
        if on() {
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let name = heli_name();
                let t0 = std::time::Instant::now();
                let r = load(&name);
                if let Ok(l) = &r {
                    log::info!("heli47: loaded {name} ({} rotor groups {:?}) params {:?} in {:.0} ms", l.rotors.len(), l.rotors, l.params, t0.elapsed().as_secs_f32() * 1000.0);
                }
                let _ = tx.send(r);
            });
            h.rx = Some(rx);
            let (tx, rx) = channel();
            std::thread::spawn(move || { let _ = tx.send(load_pilot()); });
            h.pilot_rx = Some(rx);
            h.start_blur();
        }
        h
    }

    fn start_blur(&mut self) {
        if blur_on() && self.blur_rx.is_none() && self.blur_tex.is_none() && !self.blur_tried {
            self.blur_tried = true;
            let (tx, rx) = channel();
            std::thread::spawn(move || { let _ = tx.send(crate::sr2_assets::rgba("heli_rotor.tga", &["heli_rotor_main", "heli_standard_01_m_rotor"])); });
            self.blur_rx = Some(rx);
        }
    }

    fn poll_blur(&mut self, renderer: &mut Renderer) {
        if let Some(rx) = &self.blur_rx
            && let Ok(r) = rx.try_recv()
        {
            self.blur_rx = None;
            match r {
                Some((w, h, px)) => {
                    let mut d = sr_render::TextureData::from_rgba(BLUR_TEX, w, h, px);
                    d.alpha = sr_render::AlphaMode::Blend;
                    self.blur_tex = Some(renderer.upload_texture(&d));
                    log::info!("heli47: rotor blur texture heli_rotor.tga {w}x{h} uploaded as {BLUR_TEX}");
                }
                None => log::warn!("heli47: rotor blur texture heli_rotor.tga not found"),
            }
        }
    }

    /// heli47 phase 4: rotor blur discs as world-space particle quads (particle pass, alpha blended):
    /// retail rotor effect heli_<x>_m_rotor.effect_pc uses heli_rotor.tga (512x512 blade-sweep disc,
    /// VERIFIED probe 5403). Disc = rotor radius from the _veh.xtbl Rotor_Radius at the main rotor pivot,
    /// spun with the rotor, horizontal (heli tilt ignored), alpha = spool (GUESSED, effect_pc not decoded).
    /// app.rs puts them in combat.extra_cards (replacing the previous frame's heli cards).
    pub fn cards47(&self) -> Vec<sr_render::ParticleCard> {
        let mut out = Vec::new();
        for w in &self.wash_p { // heli48: rotor wash (dust brown / spray white, GUESSED look)
            let f = w.age / w.life;
            if let Some(e) = wash50_em(w.wet, w.em) { // heli50: retail emitter card (size f0, alpha key, texture)
                let Some(tex) = WASH50_TEX.iter().find(|t| t.1 == e.tex).map(|t| t.0).or(if e.tex == "ds_smoke_brn_haze.tga" { Some(WASH_DUST49) } else if e.tex == "ds_liquid_wht.tga" { Some(WASH_WTR49) } else { None }) else { continue };
                if !self.wash_names50.contains(&tex) { continue; }
                let size = if e.debris { e.size } else { (e.size * (1.0 + 0.5 * f)).min((w.cap - 0.35 * e.size).max(0.8)) }; // growth 1.5x GUESSED; card top <= skids
                let near = ((w.pos.distance(self.cam50) - size) / (size * 2.0)).clamp(0.0, 1.0); // heli50: no card right in front of the camera
                // heli50: alpha key x gain, normalised to the texture's peak alpha (the retail haze textures peak at 93/255:
                // retail blend unknown -> GUESSED); never above 1 after the texture multiply
                let amax = self.wash_amax50.iter().find(|t| t.0 == tex).map_or(1.0, |t| t.1);
                let wg = if w.wet { wtr_gain50() } else { 1.0 }; // heli50: water spray extra gain (GUESSED)
                let a = (e.alpha * wash_gain50() * wg / amax).min(1.0 / amax) * (1.0 - f) * (f * 8.0).min(1.0) * near;
                if a < 0.003 { continue; }
                let dbg = std::env::var("STILWATER_HELI50_WASHDBG").is_ok_and(|v| v.trim() == "1"); // heli50 QA: plain white opaque cards
                out.push(sr_render::ParticleCard { pos: w.pos, size, colour: [1.0, 1.0, 1.0, if dbg { 1.0 } else { a }], texture: if dbg { None } else { Some(tex.into()) }, soft: dbg, lit: true, // heli50: the retail textures carry their own round falloff (no extra soft mask)
                rotation: w.rot, ..Default::default() });
                continue;
            }
            let c = if w.wet { [0.85, 0.88, 0.9] } else { [0.52, 0.47, 0.38] };
            let tex = if self.wash_tex49.len() == 2 { if w.wet { WASH_WTR49 } else { WASH_DUST49 } } else { "heli47_wash" }; // heli49: retail textures
            out.push(sr_render::ParticleCard { pos: w.pos, size: 1.5 + 3.2 * f, colour: [c[0], c[1], c[2], if w.wet { 0.5 } else { 0.8 } * (1.0 - f) * (f * 6.0).min(1.0)], texture: Some(tex.into()), soft: true, lit: true, rotation: w.age * 0.7, ..Default::default() }); // heli49: bigger + denser (GUESSED)
        }
        if let (Some((from, to)), true) = (self.police.light, self.police.sim.is_some()) {
            // heli48: searchlight cone. Retail heli_spotlight effect (effects.xtbl: Radius 40, Fade_Distance 250,
            // texture ds_grad_blk02.tga) is not decoded -> look GUESSED: 6 stacked camera-facing beam slices that
            // widen nose -> ground (pool radius SPOT_POOL) + a flat soft pool disc on the ground. The ground is
            // also really lit by apply_light47 (a spot cone in the night38 light array).
            let ground = to - Vec3::Y * 0.9;
            let d = ground - from;
            let len = d.length();
            if len > 1.0 && len < 250.0 {
                let fade = (1.0 - (len - 150.0).max(0.0) / 100.0).clamp(0.0, 1.0); // retail Fade_Distance 250
                let pool = spot_pool50(len); // heli50: retail cone angle
                let n = if spot51_on() && self.wash_names50.contains(&SPOT_TEX51) { 0 } else { 6 }; // heli51: retail cone below
                // heli51: retail heli_spotlight.g_effect_pc cone (6 rings: radius 0.204 at the lamp + 0.1478/m, 17.535 m long,
                // NOT scaled to the ground - scale unknown, GUESSED 1), texture ds_grad_blk02 128x128 along the cone
                // (mesh v -1006/1024 at the lamp .. -15/1024 at the end, wrapped -> 0.018 .. 0.985: dark at the lamp, peak
                // 214/255 at ~3.5 m, ~0 at the end), colour consts 1.0, additive (blend GUESSED). Drawn as 8 tapered
                // view-facing beam segments; the lit ground pool stays the real light (apply_light47) + the pool card.
                if n == 0 {
                    let cl = len.min(17.535);
                    let dn = d / len;
                    let segs = 24; // heli51: 8 showed stair steps (5486 t1_05)
                    for k in 0..segs {
                        let z0 = cl * k as f32 / segs as f32;
                        let z1 = cl * (k + 1) as f32 / segs as f32;
                        let v0 = 0.018 + 0.967 * z0 / 17.535;
                        let v1 = 0.018 + 0.967 * z1 / 17.535;
                        let r = 0.204 + 0.1478 * (z0 + z1) * 0.5;
                        // heli51: no round mask (it banded each segment, 5485 s1_05); 3 nested widths at 1/3 each = brighter
                        // through the middle like a lit cone seen from the side (GUESSED stand-in for the 3D cone mesh).
                        for (wk, wf) in [1.0f32, 0.66, 0.33].into_iter().enumerate() {
                            let u0 = 0.5 - 0.5 * wf; let _ = wk;
                            out.push(sr_render::ParticleCard { pos: from + dn * z0, axis: dn * (z1 - z0), size: r * wf, colour: [1.0, 1.0, 1.0, fade * spot_gain() / 3.0], texture: Some(SPOT_TEX51.into()), additive: true, soft: false, uv: [u0, v1, 1.0 - u0, v0], ..Default::default() });
                        }
                    }
                }
                for k in 0..n {
                    let t0 = k as f32 / n as f32;
                    let t1 = (k + 1) as f32 / n as f32;
                    let w = 0.25 + pool * (t0 + t1) * 0.5;
                    let a = (0.10 - 0.012 * k as f32) * fade * spot_gain(); // heli48: s_06-16 at 0.22 = white fog dome
                    out.push(sr_render::ParticleCard { pos: from + d * t0, axis: d * (t1 - t0), size: w, colour: [1.0, 0.97, 0.88, a], texture: Some("heli47_light".into()), additive: true, soft: true, ..Default::default() });
                }
                let dir = Vec3::new(1.0, 0.0, 0.0);
                out.push(sr_render::ParticleCard { pos: ground + Vec3::Y * 0.12 - dir * pool, axis: dir * (2.0 * pool), size: pool, colour: [1.0, 0.97, 0.88, 0.10 * fade * spot_gain()], texture: Some("heli47_light".into()), additive: true, soft: true, world_yaw: Some(0.0), ..Default::default() });
            }
        }
        if self.blur_tex.is_none() { return out; }
        // heli50: retail blur material (dump _engine_scratch/s50/sr2/heli50/): heli_standard_01_m_rotor.effect_pc colour
        // consts 1.0 (0x220..), heli_4dr_police01_m_rotor colour 0.1725 (0x1f0), texture heli_rotor.tga alpha as is ->
        // a faint dark disc; the heli47 x2.2 colour + alpha x3 made a grey veil over the cabin (job 5475 r_03).
        // STILWATER_HELI50_BLUR=0 = heli47 look (STILWATER_HELI47_BLURGAIN still overrides the alpha).
        let retail50 = !std::env::var("STILWATER_HELI50_BLUR").is_ok_and(|v| v.trim() == "0");
        let gain50 = std::env::var("STILWATER_HELI47_BLURGAIN").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(if retail50 { 1.0 } else { blur_gain() });
        for (pi50, (sim, m)) in [(self.sim.as_ref(), self.mesh.as_ref()), (self.police.sim.as_ref(), self.police.mesh.as_ref())].into_iter().enumerate() {
            let col50 = if !retail50 { 2.2 } else if pi50 == 1 { 0.1725 } else { 1.0 };
            let (Some(sim), Some(m)) = (sim, m) else { continue };
            let k = ((sim.rotor - 0.3) / 0.6).clamp(0.0, 1.0);
            if k <= 0.0 { continue; }
            let t = Mat4::from_rotation_translation(sim.rotation(), sim.pos);
            for (wi, rest, _) in &m.models.wheels {
                let Some(r) = m.rotors.get(*wi) else { continue };
                if !r.main { continue; }
                let c = t.transform_point3(rest.w_axis.truncate()) + Vec3::Y * 0.05;
                let rad = sim.p.rotor_radius.max(1.0);
                let a = sim.yaw + sim.rotor_angle;
                let dir = Vec3::new(a.sin(), 0.0, a.cos());
                out.push(sr_render::ParticleCard {
                    pos: c - dir * rad,
                    axis: dir * (2.0 * rad),
                    size: rad,
                    colour: [col50, col50, col50, gain50 * k], // heli50: retail colour const + texture alpha (heli47: x2.2 / x3 GUESSED)
                    texture: Some(if std::env::var("STILWATER_HELI47_BLURWHITE").is_ok_and(|v| v.trim() == "1") { "heli47_white_missing".into() } else { BLUR_TEX.into() }),
                    uv: [0.0, 0.0, 1.0, 1.0],
                    world_yaw: Some((-dir.x).atan2(dir.z)),
                    ..Default::default()
                });
                if !BLUR_LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) { log::info!("heli47: rotor blur card at {c:?} r {rad} alpha {:.2}", blur_gain() * k); }
                break;
            }
        }
        out
    }

    /// heli47: app.rs hook after the other pose overrides - the player body plays the retail pilot
    /// clips (sr2cars45 retarget: SR2 local rotation + offset delta onto the SR1 bone of the same name).
    pub(crate) fn player_pose47(&self, entities: &mut crate::entities::Entities) {
        let (Some((local, model)), Some((rig2, _))) = (self.pose47.as_ref(), self.pilot.as_ref()) else { return };
        let Some(body) = entities.player_body() else { return };
        let r1 = &body.ch.rig;
        let l1: Vec<(glam::Quat, Vec3)> = r1.bones.iter().map(|b1| match rig2.bones.iter().position(|b2| b2.name_hash == b1.name_hash) {
            Some(i) if i < local.len() => (local[i].0, b1.local_offset + (local[i].1 - rig2.bones[i].local_offset)),
            _ => (glam::Quat::IDENTITY, b1.local_offset),
        }).collect();
        let gl = sr_anim::sr2_pose::global_from_local(r1, &l1);
        entities.override_player_pose(&gl, *model);
    }

    pub fn flying(&self) -> bool {
        self.flying
    }

    /// F pressed: true when the heli takes the key (in reach or already inside).
    pub fn request_toggle(&mut self, player: &Player) -> bool {
        if !on() {
            return false;
        }
        let near = self.sim.as_ref().is_some_and(|s| s.pos.distance(player.position()) < ENTER_RADIUS);
        let take = self.flying || (!player.in_vehicle() && near);
        if take {
            self.toggle = true;
        }
        take
    }

    pub fn frame(&mut self, keys: &HashSet<KeyCode>, dt: f32, camera: &mut FlyCamera, player: &mut Player, renderer: &mut Renderer) {
        self.cam50 = camera.pos; // heli50: wash near-camera fade
        // QA: STILWATER_HELI47_WATCH_POLICE=1 = camera 9 m from the police heli, looking at its crew door
        if !self.flying && std::env::var("STILWATER_HELI47_WATCH_POLICE").is_ok_and(|v| v.trim() == "1")
            && let Some(ps) = self.police.sim.as_ref()
        {
            let side = Vec3::new(ps.forward().z, 0.0, -ps.forward().x);
            camera.pos = ps.pos + side * 9.0 + Vec3::Y * 2.5;
            camera.look_at(ps.pos + Vec3::Y * 0.8);
        }
        // heli51 QA: STILWATER_HELI51_WATCH=1 = camera 10 m behind the player (away from the police heli), looking
        // between player and heli -> both in frame (mission runs: is the heli really fighting the player?).
        if !self.flying && std::env::var("STILWATER_HELI51_WATCH").is_ok_and(|v| v.trim() == "1")
            && let Some(ps) = self.police.sim.as_ref()
            && ps.pos.distance(player.position()) < 150.0
        {
            let me = player.position();
            let mut away = me - ps.pos;
            away.y = 0.0;
            let away = away.normalize_or_zero();
            camera.pos = me + away * 10.0 + Vec3::Y * 3.0;
            camera.look_at(me.lerp(ps.pos, 0.45) + Vec3::Y * 1.0);
        }
        if !on() {
            return;
        }
        if let Some(rx) = &self.rx
            && let Ok(r) = rx.try_recv()
        {
            self.rx = None;
            match r {
                Ok(mut l) => {
                    let rot: Vec<Rotor> = l.data.car.wheels.iter().map(|w| l.rotors.get(w.part).copied().unwrap_or(Rotor { axis: Vec3::Y, main: true })).collect();
                    match crate::drive::upload(renderer, &mut l.data) {
                        Some(models) => {
                            log::info!("heli47: uploaded {} body + {} rotor models", l.params.name, models.wheels.len());
                            self.mesh = Some(HeliMesh { models, rotors: rot });
                        }
                        None => log::warn!("heli47: upload failed"),
                    }
                    self.seat = l.seat;
                    self.params = Some(l.params);
                    self.audio = std::mem::take(&mut l.audio);
                    self.layers = std::mem::take(&mut l.layers);
                }
                Err(e) => log::warn!("heli47: load failed: {e}"),
            }
        }
        if let Some(rx) = &self.pilot_rx
            && let Ok(r) = rx.try_recv()
        {
            self.pilot_rx = None;
            self.pilot = r;
        }
        self.poll_blur(renderer);
        // heli48: wreck cleanup -> a fresh heli spawns again (retail spot near the player): after 60 s, or
        // after 20 s once the player is 60 m away (GUESSED; retail wreck removal rules not decoded)
        if self.heli_wreck && !self.flying
            && self.heli_dying.is_some_and(|t| t > 60.0 || (t > 20.0 && self.sim.as_ref().is_some_and(|s| s.pos.distance(player.position()) > 60.0)))
        {
            log::info!("heli48: player heli wreck removed (sunk {}) - a new heli will be parked", self.heli_sunk);
            for v in self.sound.voices.drain(..) { crate::sfx::heli47_stop(v); }
            self.sim = None;
            self.heli_wreck = false;
            self.heli_sunk = false;
            self.heli_dying = None;
            self.rider = None;
            self.pose47 = None;
        }
        // spawn once the player stands in the world
        if self.sim.is_none() && player.active && player.ready() && !player.in_vehicle() {
            if let Some(p) = self.params.clone() {
                let pos = std::env::var("STILWATER_HELI47_POS").ok().and_then(|s| {
                    let v: Vec<f32> = s.split_whitespace().filter_map(|x| x.parse().ok()).collect();
                    (v.len() == 3).then(|| Vec3::new(v[0], v[1], v[2]))
                });
                let f = player.facing(); // 0 = -Z
                let fwd = Vec3::new(-f.sin(), 0.0, -f.cos());
                // pad: the open road corner by the church junction (VERIFIED clear in out/heli47/a_01) when the
                // player starts within 250 m of the church, else 14 m in front of the player.
                let church = Vec3::new(712.6, -4.0, 85.0);
                let pad = (player.position().distance(church) < 250.0).then_some(PAD47);
                let retail = if pos.is_none() { pick_pad48(player, &p, fwd.x.atan2(fwd.z)) } else { None }; // heli48: retail heli spot first (heli49: + rotor/tail clearance)
                // heli48: no retail spot -> 14 m from the player in the first of 8 directions (facing first) with a clear
                // line from the player and ground near the player's height (job 5431: the old +30 m ray parked it
                // on the hospital roof 27 m above the player)
                let me = player.position();
                let ph = player.physics();
                let hp49 = &p; // heli49
                // heli50: two passes - first a spot whose skids are in plain view of the camera (the hospital respawn
                // picked a spot behind a low brick wall, qa49 10:25Z), then the old 1.5 m line from the player. STILWATER_HELI50_VIEW=0 = old single pass.
                let view50 = !std::env::var("STILWATER_HELI50_VIEW").is_ok_and(|v| v.trim() == "0");
                let cf50 = { let c = camera.forward(); let c = Vec3::new(c.x, 0.0, c.z).normalize_or_zero(); if view50 && c != Vec3::ZERO { c } else { fwd } }; // heli50: directions around the camera view
                let free = if pos.is_some() || retail.is_some() || pad.is_some() { None } else { [true, false].into_iter().filter(|&low| view50 || !low).find_map(|low| [1i32, -1, 0, 2, -2, 3, -3, 4].into_iter().flat_map(|k| [14.0f32, 20.0, 26.0].into_iter().take(if low { 3 } else { 1 }).map(move |r| (k, r))).map(|(k, r)| { // heli49: only when needed (clearance rays) heli50: +-45 deg of the camera view first, 14/20/26 m
                    let a = k as f32 * std::f32::consts::FRAC_PI_4;
                    let d = Vec3::new(cf50.x * a.cos() - cf50.z * a.sin(), 0.0, cf50.x * a.sin() + cf50.z * a.cos());
                    me + d * r
                }).find(|&p| {
                    let d = p - me;
                    let s = p + Vec3::Y * 0.6 - camera.pos; // heli50: skid height seen from the camera
                    ph.raycast_static(me + Vec3::Y * 1.5, d.normalize_or_zero(), d.length() + 6.0).is_none()
                        && (!low || ph.raycast_static(camera.pos, s.normalize_or_zero(), s.length()).is_none())
                        && ph.raycast_static(p + Vec3::Y * 3.0, Vec3::NEG_Y, 8.0).is_some_and(|g| (g.point.y - me.y).abs() < 1.5 && clear_yaw49(ph, g.point, hp49, fwd.x.atan2(fwd.z)).is_some()) // heli49: rotor/tail clearance (heli50: + ground at the player's level)
                }).inspect(|p| log::info!("heli50: free spot {p:?} {:.1} m ({} view pass, camera {:?})", p.distance(me), if low { "full" } else { "1.5 m" }, camera.pos))) };
                let at = pos.or(retail.as_ref().map(|r| r.1)).or(pad).or(free).unwrap_or(me + fwd * 14.0);
                let ground = match &retail {
                    Some(r) => r.1,
                    None if pos.is_none() && pad.is_none() && free.is_some() => ph.raycast_static(at + Vec3::Y * 3.0, Vec3::NEG_Y, 8.0).map_or(at, |h| h.point),
                    None => ph.raycast_static(at + Vec3::Y * 30.0, Vec3::NEG_Y, 80.0).map_or(at, |h| h.point),
                };
                // nose pointing away from the player (retail pad: its $Orient yaw, GUESSED meaning)
                let yaw = retail.as_ref().and_then(|r| r.0.yaw).unwrap_or(fwd.x.atan2(fwd.z));
                let yaw = if retail.is_some() { yaw } else { clear_yaw49(ph, ground, &p, yaw).unwrap_or(yaw) }; // heli49: turn the tail away from fences / posts
                self.heli_hp = p.max_hitpoints;
                self.sim = Some(HeliSim::new(p, ground, yaw));
                log::info!("heli47: {} parked at {ground:?} yaw {:.0} (player {:?})", heli_name(), yaw.to_degrees(), player.position());
            }
        }
        let Some(sim) = self.sim.as_mut() else { return };
        if !player.active {
            return;
        }
        // QA autopilot
        let auto = std::env::var("STILWATER_HELI47_AUTO").is_ok_and(|v| v.trim() == "1");
        if auto {
            self.auto_t += dt;
            if !self.flying && !self.started && self.auto_t > 2.0 {
                self.toggle = true;
            }
        }
        if std::mem::take(&mut self.toggle) && !self.heli_wreck {
            if !self.flying {
                self.flying = true;
                self.started = true;
                self.cam_yaw = None;
                player.set_in_vehicle(true);
                if self.pilot.is_some() && !std::env::var("STILWATER_HELI47_CLIPS").is_ok_and(|v| v.trim() == "0") {
                    let mut r = sr_anim::sr2_carride::Sr2CarRider::enter(false);
                    r.seat_height = self.seat.map(|s| s.y);
                    self.rider = Some(r);
                }
                log::info!("heli47: got in {} at {:?} (retail clips {})", sim.p.name, sim.pos, self.rider.is_some());
            } else if (sim.grounded || sim.pos.y < 0.0) && self.rider.as_ref().is_some_and(|r| r.state == sr_anim::sr2_carride::Sr2CarRideState::Seated) {
                self.rider.as_mut().unwrap().exit(); // heli47: retail AUTO_ExtL_Hi, placed at its end below
                log::info!("heli47: getting out (retail exit clip)");
            } else if self.rider.is_none() && (sim.grounded || sim.pos.y < 0.0) {
                self.flying = false;
                player.set_vehicle_body(None);
                let f = sim.forward();
                let left = Vec3::new(f.z, 0.0, -f.x);
                let side = sim.pos + left * 2.5 + Vec3::Y * 1.5;
                let feet = player.physics().raycast_static(side, Vec3::NEG_Y, 6.0).map_or(sim.pos, |g| g.point + Vec3::Y * 0.05);
                player.place(feet, (-f.x).atan2(-f.z));
                player.set_in_vehicle(false);
                log::info!("heli47: got out at {feet:?}");
            } else {
                log::info!("heli47: F ignored - land first (alt above ground)");
            }
        }
        let k = |c: KeyCode| keys.contains(&c);
        let ax = |a: bool, b: bool| (a as i32 - b as i32) as f32;
        let seated = self.rider.as_ref().is_none_or(|r| r.state == sr_anim::sr2_carride::Sr2CarRideState::Seated);
        let mut c = if self.flying && seated {
            HeliControls {
                pitch: ax(k(KeyCode::KeyW), k(KeyCode::KeyS)),
                yaw: ax(k(KeyCode::KeyD), k(KeyCode::KeyA)),
                roll: ax(k(KeyCode::KeyE), k(KeyCode::KeyQ)),
                lift: ax(k(KeyCode::Space), k(KeyCode::ShiftLeft) || k(KeyCode::ControlLeft)),
                engine: true,
            }
        } else {
            HeliControls::default()
        };
        if self.flying && let Some(r) = std::env::var("STILWATER_HELI47_DMG_QA").ok().and_then(|v| v.trim().parse::<f32>().ok()) && self.auto_t > 14.0 { self.heli_hp -= r * dt; }
        if let Some(t) = self.heli_dying {
            c = HeliControls { yaw: 1.0, lift: -1.0, pitch: 0.3, roll: 0.0, engine: t < 1.5 && !self.heli_wreck };
            sim.yaw_rate = if self.heli_wreck { 0.0 } else { sim.yaw_rate.max(2.5) };
        }
        if self.heli_wreck && self.flying {
            // thrown out of the wreck (the explosion killed the pilot - death33 takes over)
            self.flying = false;
            self.rider = None;
            self.pose47 = None;
            player.set_vehicle_body(None);
            let f = sim.forward();
            let side = sim.pos + Vec3::new(f.z, 0.0, -f.x) * 3.0 + Vec3::Y * 1.5;
            let feet = player.physics().raycast_static(side, Vec3::NEG_Y, 8.0).map_or(sim.pos, |g| g.point + Vec3::Y * 0.05);
            player.place(feet, (-f.x).atan2(-f.z));
            player.set_in_vehicle(false);
            log::info!("heli47: pilot thrown out of the wreck at {feet:?}");
        }
        if self.heli_wreck { sim.vel = Vec3::ZERO; sim.rotor = 0.0; }
        if !seated && self.flying {
            c = HeliControls::default(); // getting in / out: rotor idles down (engine starts when seated)
        }
        if auto && self.flying && seated && self.heli_dying.is_none() {
            let t = self.auto_t - 2.0;
            c = match t {
                t if t < 4.0 => HeliControls { engine: true, ..Default::default() },
                t if t < 9.0 => HeliControls { engine: true, lift: 1.0, ..Default::default() },
                t if t < 19.0 => HeliControls { engine: true, pitch: 0.8, yaw: 0.35, lift: 0.1, ..Default::default() },
                t if t < 23.0 => HeliControls { engine: true, ..Default::default() },
                _ if !sim.grounded => HeliControls { engine: true, lift: -1.0, ..Default::default() },
                _ => {
                    self.landed_t += dt;
                    if self.landed_t > 1.5 && self.landed_t - dt <= 1.5 {
                        self.toggle = true; // get out after landing
                    }
                    HeliControls { engine: true, ..Default::default() }
                }
            };
        }
        // heli50 QA: STILWATER_HELI50_HOVER=<m> = autopilot holds that height above the ground after the spool-up (wash test)
        if let Some((h, pitch50)) = std::env::var("STILWATER_HELI50_HOVER").ok().and_then(|v| { let mut it = v.split_whitespace().filter_map(|x| x.parse::<f32>().ok()); Some((it.next()?, it.next().unwrap_or(0.0))) }) // "<m> [pitch]"
            && auto && self.flying && seated && self.heli_dying.is_none() && self.auto_t > 6.0
        {
            let agl = player.physics().raycast_static(sim.pos + Vec3::Y, Vec3::NEG_Y, 40.0).map_or(40.0, |g| g.distance - 1.0);
            let agl = self.water48.map_or(agl, |w| agl.min(sim.pos.y - w)); // over water: height above the surface
            c = HeliControls { engine: true, lift: if agl < h - 0.5 { 1.0 } else if agl > h + 0.5 { -0.5 } else { 0.0 }, pitch: pitch50, ..Default::default() };
        }
        // heli48 QA: STILWATER_HELI48_DITCH_QA=1 = autopilot flies forward and sinks slowly (water test)
        if auto && self.flying && seated && self.heli_dying.is_none() && self.auto_t > 9.0 && std::env::var("STILWATER_HELI48_DITCH_QA").is_ok_and(|v| v.trim() == "1") {
            c = HeliControls { engine: true, pitch: 0.5, lift: -0.25, ..Default::default() };
        }
        // heli48 QA: STILWATER_HELI48_RAM_QA=1 = autopilot flies nose-down straight ahead ~8 m above the ground (wall crash test)
        if auto && self.flying && seated && self.heli_dying.is_none() && self.auto_t > 7.0 && std::env::var("STILWATER_HELI48_RAM_QA").is_ok_and(|v| v.trim() == "1") {
            let agl = player.physics().raycast_static(sim.pos + Vec3::Y, Vec3::NEG_Y, 40.0).map_or(40.0, |h| h.distance - 1.0);
            c = HeliControls { engine: true, pitch: 1.0, lift: if agl < 8.0 { 1.0 } else if agl > 11.0 { -0.5 } else { 0.0 }, ..Default::default() };
        }
        // horizontal collision with the city: stop the velocity into a wall (GUESSED, no bounce)
        let ph = player.physics();
        let vh = Vec3::new(sim.vel.x, 0.0, sim.vel.z);
        if vh.length() > 0.5 {
            let reach = vh.length() * dt + 3.0;
            for h in [1.0f32, 2.5] {
                if let Some(hit) = ph.raycast_static(sim.pos + Vec3::Y * h, vh.normalize(), reach) {
                    let n = hit.normal;
                    let into = sim.vel.dot(n);
                    if into < 0.0 {
                        sim.impact = sim.impact.max(-into); // heli48: crash damage
                        sim.vel -= n * into;
                    }
                }
            }
        }
        // heli49: a ditched heli no longer runs the flight sim (job 5441: it sat on the 0.3 m collision floor at the
        // docks with the body above the water); police_frame sinks it to SINK_DEPTH, rotor frozen.
        if self.heli_sunk { sim.vel = Vec3::ZERO; sim.rotor = 0.0; } else {
        sim.step(c, dt, &crate::bike::PhysGround(ph), 0.0);
        if !self.heli_wreck { body_push49(sim, ph, dt); } // heli49: rotor disc + tail boom stay out of walls / posts
        } // heli49
        // heli48: crash collision damage (walls + hard landings; GUESSED: retail damage-from-impact not decoded)
        let imp = sim.take_impact();
        if imp > IMPACT_SAFE && self.heli_dying.is_none() {
            let d = (imp - IMPACT_SAFE) * IMPACT_DMG;
            self.heli_hp -= d;
            log::info!("heli48: player heli impact {imp:.1} m/s -> {d:.0} damage, hp {:.0}", self.heli_hp);
        }
        self.sound.frame(&self.audio, &self.layers, sim, c.lift.max(0.0).max(c.pitch.abs()), "player heli"); // heli47 phase 3
        if self.flying {
            let m = Mat4::from_rotation_translation(sim.rotation(), sim.pos);
            player.place(sim.pos, (-sim.forward().x).atan2(-sim.forward().z)); // streaming + minimap follow the heli
            self.pose47 = None;
            if let (Some(r), Some((rig2, set))) = (self.rider.as_mut(), self.pilot.as_ref()) {
                let pose = r.update(set, rig2, c.yaw, sim.speed(), dt);
                let seat = self.seat.unwrap_or(Vec3::new(0.4, 0.9, 2.1));
                let model = m * Mat4::from_translation(seat) * sr_anim::sr2_carride::Sr2CarRider::mirror_root_x(pose.root);
                let name = "gml1_bs_sd";
                let duration = crate::movement::clip_info().and_then(|ci| ci.clips.iter().find(|c| c.0 == name).map(|c| c.1)).unwrap_or(1.0);
                player.set_vehicle_body(Some((stilwater_move::Animation { name: name.to_string(), time: 0.0, duration, looping: true, blend: 0.0 }, model)));
                self.pose47 = Some((pose.local, model));
                if r.state == sr_anim::sr2_carride::Sr2CarRideState::Out {
                    // exit clip done: on foot where it ended
                    self.rider = None;
                    self.pose47 = None;
                    self.flying = false;
                    player.set_vehicle_body(None);
                    let at = model.w_axis.truncate();
                    let feet = player.physics().raycast_static(at + Vec3::Y * 1.5, Vec3::NEG_Y, 6.0).map_or(at, |g| g.point + Vec3::Y * 0.05);
                    let f = sim.forward();
                    player.place(feet, (-f.x).atan2(-f.z));
                    player.set_in_vehicle(false);
                    log::info!("heli47: got out (retail clip) at {feet:?}");
                    return;
                }
            } else {
            // seated pilot: SR1 seated car clip at the retail 'driver' point (offset GUESSED)
            self.seat_t += dt;
            let name = "gml1_dr_dr";
            let duration = crate::movement::clip_info().and_then(|ci| ci.clips.iter().find(|c| c.0 == name).map(|c| c.1)).unwrap_or(1.0);
            let anim = stilwater_move::Animation { name: name.to_string(), time: self.seat_t % duration.max(0.01), duration, looping: true, blend: 0.0 };
            let seat = self.seat.unwrap_or(Vec3::new(0.4, 0.9, 2.1)) - Vec3::Y * 0.45;
            player.set_vehicle_body(Some((anim, m * Mat4::from_translation(seat) * Mat4::from_rotation_y(std::f32::consts::PI))));
            }
            // chase camera (FlyCamera yaw 0 looks along -Z)
            let off = std::env::var("STILWATER_HELI47_CAMYAW").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(0.0); // QA side view
            let behind = sim.yaw.to_degrees() + 180.0 + off;
            let cy = self.cam_yaw.get_or_insert(behind);
            let d = (behind - *cy + 540.0).rem_euclid(360.0) - 180.0;
            *cy += d * (1.0 - (-dt / 0.35).exp());
            let (y53, p53) = crate::veh_enter::bike_cam53(camera, *cy, -14.0, dt); // cars53 U7: mouse / stick look while boarding + flying (STILWATER_ENTERCAM53)
            camera.yaw_deg = y53.rem_euclid(360.0);
            camera.pitch_deg = p53;
            let target = sim.pos + Vec3::Y * CAM_LOOKAT_Y;
            let dist = std::env::var("STILWATER_HELI47_CAMDIST").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(CAM_FOLLOW); // QA close-up
            // camera collision: pull in in front of walls / trees (GUESSED 0.6 m margin)
            let back = -camera.forward();
            let dist = player.physics().raycast_static(target, back, dist).map_or(dist, |h| (h.distance - 0.6).max(2.0));
            camera.pos = target + back * dist;
            self.log_t += dt;
            if self.log_t > 1.0 {
                self.log_t = 0.0;
                log::info!("heli47: pilot {:?} fly {} pos ({:.1},{:.1},{:.1}) speed {:.1} m/s vy {:.1} yaw {:.0} pitch {:.1} roll {:.1} rotor {:.2} grounded {} hp {:.0}", self.rider.as_ref().map(|r| r.state), sim.p.name, sim.pos.x, sim.pos.y, sim.pos.z, sim.speed(), sim.vel.y, sim.yaw.to_degrees(), sim.pitch.to_degrees(), sim.roll.to_degrees(), sim.rotor, sim.grounded, self.heli_hp); // heli48: + player heli hp
            }
        }
    }

    /// heli48: water surface under both helis (app.rs passes World::water_height_at; cheap, 2 lookups).
    pub fn water48(&mut self, f: &dyn Fn(f32, f32) -> Option<f32>) {
        self.water48 = self.sim.as_ref().and_then(|s| f(s.pos.x, s.pos.z));
        self.police.water = self.police.sim.as_ref().and_then(|s| f(s.pos.x, s.pos.z));
    }

    /// heli48: the police searchlight really lights the ground: a spot cone (night38 light array,
    /// replaces the slot farthest from the camera). Retail: spotlight_fx point at the nose + heli_spotlight
    /// effect; colour/intensity/cone GUESSED (retail light values not decoded). app.rs calls it after night38::apply.
    pub fn apply_light47(&self, lighting: &mut sr_render::Lighting, cam: Vec3) {
        let (Some((from, to)), true) = (self.police.light, self.police.sim.is_some()) else { return };
        let ground = to - Vec3::Y * 0.9;
        let d = ground - from;
        let len = d.length();
        if !(1.0..250.0).contains(&len) { return; }
        let slot = (0..sr_render::PointLight::MAX)
            .max_by(|&a, &b| {
                let ka = if lighting.local_lights[a].intensity <= 0.0 { f32::MAX } else { (lighting.local_lights[a].position - cam).length() };
                let kb = if lighting.local_lights[b].intensity <= 0.0 { f32::MAX } else { (lighting.local_lights[b].position - cam).length() };
                ka.total_cmp(&kb)
            })
            .unwrap_or(0);
        let half = (spot_pool50(len) / len).atan(); // heli50
        lighting.local_lights[slot] = sr_render::PointLight { position: from, color: Vec3::new(1.0, 0.97, 0.88) * 2.0 * spot_gain(), radius: len + 25.0, intensity: 1.0 };
        lighting.local_spots[slot] = sr_render::SpotCone { direction: d / len, cos_inner: (half * 0.6).cos(), cos_outer: half.cos(), start: len };
        if !SPOT_LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) { log::info!("heli48: searchlight spot in light slot {slot}: len {len:.1} m half angle {:.1} deg", half.to_degrees()); }
    }

    pub fn instances(&self) -> Vec<EntityInstance<'_>> {
        let mut out = Vec::new();
        if let (Some(sim), Some(m)) = (self.sim.as_ref(), self.mesh.as_ref()) {
            draw(&mut out, sim, m, if self.heli_wreck && !self.heli_sunk { WRECK48 } else { [0.55, 0.06, 0.06] }, self.heli_wreck && !self.heli_sunk);
        }
        if let (Some(sim), Some(m)) = (self.police.sim.as_ref(), self.police.mesh.as_ref()) {
            draw(&mut out, sim, m, if self.police.exploded && !self.police.sunk { WRECK48 } else { [0.9, 0.9, 0.9] }, self.police.exploded && !self.police.sunk);
            if let Some(cg) = self.police.crew.as_ref() {
                for (mm, pals) in &cg.drawn {
                    for ((model, _), pal) in cg.parts.iter().zip(pals) {
                        out.push(EntityInstance { model, transform: *mm, palette: Some(pal), paint: [1.0, 1.0, 1.0] });
                    }
                }
            }
        }
        out
    }
}

/// heli48: burnt wreck paint = the SR1 car wreck paint (drive.rs vehdamage [0.09, 0.085, 0.08]).
const WRECK48: [f32; 3] = [0.09, 0.085, 0.08];

fn draw<'a>(out: &mut Vec<EntityInstance<'a>>, sim: &HeliSim, m: &'a HeliMesh, paint: [f32; 3], wreck: bool) {
    let t = Mat4::from_rotation_translation(sim.rotation(), sim.pos);
    out.push(EntityInstance { model: &m.models.body, transform: t, palette: None, paint });
    for (wi, rest, model) in &m.models.wheels {
        let r = m.rotors.get(*wi).copied().unwrap_or(Rotor { axis: Vec3::Y, main: true });
        let a = if r.main { sim.rotor_angle } else { sim.tail_angle };
        out.push(EntityInstance { model, transform: t * *rest * Mat4::from_axis_angle(r.axis, a), palette: None, paint: if wreck { WRECK48 } else { [1.0, 1.0, 1.0] } });
    }
}

/// heli47: retail police heli. notoriety_spawn.xtbl Table police_heli (VERIFIED values): levels 3 and 4,
/// min/max_spawn_time 8/15 s, max_vehicles 1, heli_4dr_police01, npc_swat x4 with m16 (crew NOT spawned yet).
/// AI = orbit the player (radius / height / speed GUESSED) through the same HeliSim controls.
pub const POLICE_HELI: &str = "heli_4dr_police01";
const POLICE_MIN_LEVEL: u8 = 3;
const POLICE_SPAWN_S: (f32, f32) = (8.0, 15.0);
const ORBIT_R: f32 = 30.0; // GUESSED
const ORBIT_H: f32 = 28.0; // GUESSED height above the player
const ORBIT_W: f32 = 0.12; // rad/s GUESSED

#[derive(Default)]
struct PoliceHeli {
    /// heli48: water surface under the police heli + ditched flag
    water: Option<f32>,
    sunk: bool,
    wash: (f32, u32),
    rx: Option<Receiver<anyhow::Result<Loaded>>>,
    params: Option<HeliParams>,
    mesh: Option<HeliMesh>,
    sim: Option<HeliSim>,
    wait: Option<f32>,
    sr1_go49: bool, // heli49: the SR1 police director dispatched its Helicopter wave
    calm_t: f32,
    orbit: f32,
    log_t: f32,
    rng: u32,
    audio: Vec<Clip47>,
    layers: Vec<Vec<(f32, f32, f32)>>,
    sound: HeliSound,
    /// heli47 phase 4: SWAT crew (retail npc_swat, POLI_* clips) + their gun timers
    crew_rx: Option<Receiver<Option<CrewCpu>>>,
    crew: Option<CrewGpu>,
    fire_t: [f32; 2],
    fire_anim: [f32; 2],
    shots: u32,
    hits: u32,
    seats: Vec<(Vec3, f32)>,
    clock: f32,
    light: Option<(Vec3, Vec3)>,
    log_t2: f32,
    hp: f32,
    bullet_hits: u32,
    dying: Option<f32>,
    exploded: bool,
    wreck_t: f32,
    smoke_t: f32,
    qa_fire_t: f32,
    /// heli52: m16 gun state per floor gunner (shots in the burst, spread 0..1 toward max), lock-on time, player speed
    burst52: [u32; 2],
    spread52: [f32; 2],
    lock52: f32,
    last_pp52: Option<Vec3>,
    speed52: f32,
    dmg52: f32,
    log52: f32,
    sum_sp52: f32,
    gap52: f32,
    car52: u32,
}

/// heli47: crew assets (CPU side, loaded on a thread).
struct CrewCpu {
    rig: sr_anim::Rig,
    body: crate::sr2_peds::CpuBody,
    /// POLI_Drv (pilots), POLI_RD_RideL (floor gunner ready), POLI_RD_RideL_Fire, POLI_RD_RideR, POLI_RD_RideR_Fire
    clips: Vec<Option<sr_anim::sr2_pose::Sr2Clip>>,
}

struct CrewGpu {
    rig: sr_anim::Rig,
    parts: Vec<(sr_render::GpuModel, Vec<u16>)>,
    clips: Vec<Option<sr_anim::sr2_pose::Sr2Clip>>,
    /// per crew member: (model matrix, per-part palettes) for this frame
    drawn: Vec<(Mat4, Vec<Vec<Mat4>>)>,
}

/// heli47: retail police heli crew. notoriety_spawn police_heli: npc_swat, max_vehicle_occupants 4,
/// weapon m16 (VERIFIED). Seats (heli_4dr_police01.car_pc points, VERIFIED): driver, passenger_1 (front),
/// passenger_4 / passenger_5 = floor riders facing out left / right (point yaw +-90). vehicle_interaction_info
/// 'Heli Police': floor seats ride 'Heli Floor Rider Left/Right' -> combat ready 'Ride Left Ready Left' =
/// POLI_RD_RideL (anim_police_4d), fire POLI_RD_RideL_Fire (VERIFIED rows). Fire rate / accuracy / damage GUESSED.
fn load_crew() -> Option<CrewCpu> {
    let rig = crate::sr2_peds::load_rig2()?;
    let dir = sr_formats::sr2_vpp::find_sr2_install()?;
    let vpp = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")).ok()?;
    let get = |n: &str| { let f = format!("{n}.anim_pc"); vpp.find(&f).or_else(|| vpp.find(&f.to_ascii_lowercase())).and_then(|e| vpp.read(e).ok()) };
    let clips: Vec<Option<sr_anim::sr2_pose::Sr2Clip>> = ["POLI_Drv", "POLI_RD_RideL", "POLI_RD_RideL_Fire", "POLI_RD_RideR", "POLI_RD_RideR_Fire"].iter().map(|n| {
        let k = get(n).and_then(|d| sr_anim::sr2_pose::Sr2Clip::parse(n, &d, &rig).ok());
        log::info!("heli47: crew clip {n}: {}", k.as_ref().map_or("NOT FOUND".into(), |k| format!("{:.2} s {} tracks", k.duration(), k.mapped)));
        k
    }).collect();
    let body = crate::sr2_peds::load_one_body(&rig, "npc_swat", 47);
    log::info!("heli47: crew body npc_swat: {}", if body.is_some() { "REAL SR2 mesh" } else { "NOT found -> stub" });
    let body = body.unwrap_or_else(|| crate::sr2_peds::stub_body(&rig, "heli47_swat", [0.1, 0.1, 0.15]));
    Some(CrewCpu { rig, body, clips })
}

const IMPACT_SAFE: f32 = 8.0; // heli48: m/s of impact without damage GUESSED
const IMPACT_DMG: f32 = 400.0; // heli48: hp per m/s above IMPACT_SAFE GUESSED (25 m/s wall = 6800 of 8000)
const SINK_SPEED: f32 = 1.2; // heli48: m/s a ditched heli sinks GUESSED
const SINK_DEPTH: f32 = 6.0; // heli48: m under the surface where it stops (or the sea floor) GUESSED
/// heli48: water spray ring where a heli hits the water (white smoke puffs; retail splash effect not decoded).
fn splash48(fx: &mut crate::fx::Fx, pos: Vec3, w: f32) {
    for k in 0..12 {
        let a = k as f32 * std::f32::consts::TAU / 12.0;
        fx.smoke_puff(Vec3::new(pos.x + a.cos() * 3.5, w + 0.4, pos.z + a.sin() * 3.5), 0.0);
    }
    fx.smoke_puff(Vec3::new(pos.x, w + 1.5, pos.z), 0.0);
}
/// heli48: rotor wash under a low, spooled heli: a dust ring on the ground / white spray on water, stronger the
/// lower it hovers (retail heli_rotor_wash / heli_rotor_wash_wtr effect_pc exist, not decoded: look GUESSED).
fn wash48(out: &mut Vec<WashP48>, sim: &HeliSim, physics: &sr_physics::PhysicsWorld, water: Option<f32>, st: &mut (f32, u32), dt: f32) {
    const H: f32 = 12.0; // m above the surface where the wash starts (GUESSED)
    if sim.rotor < 0.6 || std::env::var("STILWATER_HELI48_WASH").is_ok_and(|v| v.trim() == "0") { return; } // heli49: off switch
    let g = physics.raycast_static(sim.pos + Vec3::Y * 0.5, Vec3::NEG_Y, H + 1.0).map(|h| h.point.y);
    let wet = water.is_some_and(|w| g.is_none_or(|a| w > a));
    let Some(surf) = (if wet { water } else { g }) else { return };
    let agl = sim.pos.y - surf;
    if !(0.0..H).contains(&agl) { return; }
    let k = (1.0 - agl / H) * sim.rotor;
    if wash50_on() { wash50(out, sim, surf, wet, k, st, dt); return; } // heli50: retail emitters
    st.0 -= dt * k;
    let mut n = 0;
    while st.0 <= 0.0 && n < 6 {
        st.0 += 0.03; // heli49: ~33 puffs/s at the ground (was 20)
        n += 1;
        st.1 = st.1.wrapping_add(1);
        let a = st.1 as f32 * 2.399_963; // golden angle
        let r = sim.p.rotor_radius.max(2.0) * (0.8 + 0.3 * ((st.1 % 7) as f32 / 6.0)); // heli49: start at the rotor tips (was 0.55..1.0: cards covered the fuselage)
        let d = Vec3::new(a.cos(), 0.0, a.sin());
        if out.len() < 240 {
            out.push(WashP48 { pos: Vec3::new(sim.pos.x, surf + 0.4, sim.pos.z) + d * r, vel: d * (5.0 + 4.0 * k) + Vec3::Y * 0.6, age: 0.0, life: 1.8, wet, em: 255, floor: surf, cap: 99.0, rot: 0.0, spin: 0.7 }); // heli49: life 1.4 -> 1.8 (retail effect Radius 40: wide)
        }
    }
    if st.0 < -1.0 { st.0 = 0.0; }
}
/// heli50: one retail rotor-wash emitter. Values = retail bytes of heli_rotor_wash(_wtr).effect_pc (VERIFIED, dump
/// _engine_scratch/s49/sr2/heli49/, 6 + 5 emitter records of 0xC0 bytes at 0x50 step 0xC0); which field means what is
/// GUESSED: size = rec+0x38 f0 (paper 0.05, haze 3.0 -> metres), life = f5 (s), spread = track 2 (deg), speed =
/// track 3 (m/s), acc = track 4 (debris -8/-3 fall, haze +2), damp = f4 per 1/30 s (0.958 / 0.992 / 1.0; debris -0.8
/// read as no damping), alpha = the de91b218 key value, rate = rec+0x34 (15/10/20 -> per s at full strength).
#[derive(Clone, Copy)]
struct Em50 { tex: &'static str, size: f32, life: f32, spread: f32, speed: f32, acc: f32, damp: f32, alpha: f32, rate: f32, debris: bool }
const WASH50_DUST: [Em50; 6] = [
    Em50 { tex: "ds_debris_paper.tga", size: 0.05, life: 2.333, spread: 6.43, speed: 12.0, acc: -8.0, damp: 1.0, alpha: 0.4, rate: 15.0, debris: true },
    Em50 { tex: "ds_debris_me01.tga", size: 0.096, life: 1.667, spread: 6.0, speed: 12.0, acc: -3.0, damp: 1.0, alpha: 0.2, rate: 10.0, debris: true },
    Em50 { tex: "ds_smoke_brn_haze.tga", size: 3.0, life: 0.5, spread: 40.0, speed: 38.0, acc: 2.0, damp: 0.958, alpha: 0.7, rate: 20.0, debris: false },
    Em50 { tex: "ds_smoke_light_haze.tga", size: 2.0, life: 0.667, spread: 22.5, speed: 50.0, acc: 2.0, damp: 0.958, alpha: 0.8, rate: 15.0, debris: false },
    Em50 { tex: "ds_smoke_light_haze.tga", size: 1.65, life: 0.5, spread: 30.0, speed: 30.0, acc: -0.3, damp: 1.0, alpha: 0.8, rate: 15.0, debris: false },
    Em50 { tex: "ds_smk_vol_gray01.tga", size: 2.566, life: 0.667, spread: 22.5, speed: 30.0, acc: 2.0, damp: 0.992, alpha: 0.05, rate: 15.0, debris: false },
];
const WASH50_WTR: [Em50; 5] = [
    Em50 { tex: "ds_liquid_wht.tga", size: 1.0, life: 0.333, spread: 45.0, speed: 50.0, acc: 2.0, damp: 0.958, alpha: 0.2, rate: 15.0, debris: false },
    Em50 { tex: "ds_liquid_wht.tga", size: 2.0, life: 0.5, spread: 50.0, speed: 38.0, acc: 2.0, damp: 0.958, alpha: 0.35, rate: 25.0, debris: false },
    Em50 { tex: "ds_smoke_light_haze.tga", size: 1.65, life: 0.5, spread: 50.0, speed: 35.0, acc: -0.3, damp: 1.0, alpha: 0.99, rate: 25.0, debris: false },
    Em50 { tex: "ds_smoke_light_haze.tga", size: 3.9, life: 1.333, spread: 7.5, speed: 8.0, acc: 1.0, damp: 0.958, alpha: 0.06, rate: 10.0, debris: false },
    Em50 { tex: "ds_liquid_wht.tga", size: 2.566, life: 0.667, spread: 22.5, speed: 30.0, acc: 2.0, damp: 0.992, alpha: 0.2, rate: 15.0, debris: false },
];
/// heli50: extra wash textures (cache name, retail file); brn_haze / liquid_wht are WASH_DUST49 / WASH_WTR49.
const WASH50_TEX: [(&str, &str); 4] = [("heli47_wash_paper50", "ds_debris_paper.tga"), ("heli47_wash_me0150", "ds_debris_me01.tga"), ("heli47_wash_light50", "ds_smoke_light_haze.tga"), ("heli47_wash_vol50", "ds_smk_vol_gray01.tga")];
/// heli50: STILWATER_HELI50_WASHGAIN = alpha multiplier on the retail alpha keys (default 1), on top of the peak-alpha normalisation in cards47.
fn wash_gain50() -> f32 {
    static G: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *G.get_or_init(|| std::env::var("STILWATER_HELI50_WASHGAIN").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(1.0)) // (see wash_rate50)
}
/// heli50: STILWATER_HELI50_WASHRATE = multiplier on the retail rates (rec+0x34, meaning GUESSED). The retail haze
/// textures are very thin (job 5468: ds_smoke_brn_haze / light_haze alpha mean 10/255, max 93), so at the retail
/// rate x alpha the wash is invisible in our renderer (jobs 5466-5471) -> haze default x2 (debris x1; job 5473: x3 = 175 cards, ~1 ms) + alpha normalised to the texture peak (GUESSED look).
fn wash_rate50() -> f32 {
    static G: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *G.get_or_init(|| std::env::var("STILWATER_HELI50_WASHRATE").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(2.0))
}
/// heli50: STILWATER_HELI50_WTRGAIN = extra alpha on the water spray (default 3, GUESSED: ds_liquid_wht is sparse
/// droplets, alpha mean 13/255 -> at the retail alpha 0.2/0.35 only a faint patch, job 5472 y_06).
fn wtr_gain50() -> f32 {
    static G: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *G.get_or_init(|| std::env::var("STILWATER_HELI50_WTRGAIN").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(3.0))
}
/// heli50: STILWATER_HELI50_WASH=0 = the heli49 wash cards.
fn wash50_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(wash50_on_raw146); } wash50_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn wash50_on_raw146() -> bool {
    !std::env::var("STILWATER_HELI50_WASH").is_ok_and(|v| v.trim() == "0")
}
fn wash50_em(wet: bool, em: u8) -> Option<&'static Em50> {
    if wet { WASH50_WTR.get(em as usize) } else { WASH50_DUST.get(em as usize) }
}
/// heli50: spawn from the retail emitters. Placement GUESSED: on the surface under the rotor hub (the retail effect is
/// put at the ground), radially out (rotor downwash) with an elevation in [0, spread]; starts at half the rotor radius.
fn wash50(out: &mut Vec<WashP48>, sim: &HeliSim, surf: f32, wet: bool, k: f32, st: &mut (f32, u32), dt: f32) {
    let ems: &[Em50] = if wet { &WASH50_WTR } else { &WASH50_DUST };
    let cap = (sim.pos.y - surf).max(0.0); // card half size <= skid height above the ground (cards stay below the skids)
    st.0 += dt * k; // emission phase (s at full strength)
    let t0 = st.0 - dt * k;
    for (i, e) in ems.iter().enumerate() {
        let rate = if e.debris { e.rate } else { e.rate * wash_rate50() }; // debris at the retail rate
        let n = ((st.0 * rate).floor() - (t0 * rate).floor()).max(0.0) as u32; // particles due this frame (any FPS)
        for _ in 0..n.min(8) {
            if out.len() >= 700 { return; }
            st.1 = st.1.wrapping_add(1);
            let h = st.1.wrapping_mul(2654435761);
            let r01 = |s: u32| ((h.rotate_left(s) >> 8) & 0xffff) as f32 / 65535.0;
            let a = st.1 as f32 * 2.399_963 + r01(3) * 0.5;
            let el = (r01(11) * e.spread).to_radians();
            let d = Vec3::new(a.cos(), 0.0, a.sin());
            let r = sim.p.rotor_radius.max(2.0) * 0.5;
            let vel = (d * el.cos() + Vec3::Y * el.sin()) * e.speed * (0.4 + 0.6 * k);
            out.push(WashP48 { pos: Vec3::new(sim.pos.x, surf + 0.2, sim.pos.z) + d * r, vel, age: 0.0, life: e.life, wet, em: i as u8, floor: surf, cap, rot: r01(19) * 6.28, spin: if e.debris { (r01(23) - 0.5) * 8.0 } else { (r01(23) - 0.5) * 0.08 } });
        }
    }
    if st.0 > 1000.0 { st.0 = 0.0; }
}
/// heli48: one rotor-wash puff (own particles: drawn as soft lit cards in cards47).
#[derive(Clone, Copy)]
struct WashP48 {
    pos: Vec3,
    vel: Vec3,
    age: f32,
    life: f32,
    wet: bool,
    /// heli50: retail emitter index (WASH50_DUST / WASH50_WTR; 255 = heli48/49 card), ground height, max half size
    /// (skid height above the ground), rotation + spin
    em: u8,
    floor: f32,
    cap: f32,
    rot: f32,
    spin: f32,
}
const SPOT_POOL: f32 = 5.0; // heli48: searchlight pool radius on the ground (m) GUESSED
/// heli50: pool radius at beam length `len`. Retail heli_spotlight.effect_pc is a cone mesh, bbox (0x408)
/// x/y +-2.796 m, z 0..17.535 m -> half angle atan(2.796/17.535) = 9.06 deg (VERIFIED bytes; that the game scales the
/// cone to the ground distance is GUESSED). STILWATER_HELI50_SPOT=0 = heli48 fixed 5 m pool.
fn spot_pool50(len: f32) -> f32 {
    if std::env::var("STILWATER_HELI50_SPOT").is_ok_and(|v| v.trim() == "0") { return SPOT_POOL; }
    (len * (2.796f32 / 17.535)).clamp(1.5, 20.0)
}
/// heli51: retail beam texture (heli_spotlight.effect_pc names ds_grad_blk02.tga). STILWATER_HELI51_SPOT=0 = heli48 beam.
const SPOT_TEX51: &str = "heli47_spot51";
fn spot51_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(spot51_on_raw146); } spot51_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn spot51_on_raw146() -> bool { !std::env::var("STILWATER_HELI51_SPOT").is_ok_and(|v| v.trim() == "0") }
static SPOT_LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn spot_gain() -> f32 { if crate::envc146::on() { static C146: std::sync::OnceLock<f32> = std::sync::OnceLock::new(); return *C146.get_or_init(spot_gain_raw146); } spot_gain_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn spot_gain_raw146() -> f32 {
    std::env::var("STILWATER_HELI48_SPOTGAIN").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(1.0)
}
const CREW_FIRE_EVERY: f32 = 0.7; // s per shot per gunner (GUESSED)
const CREW_HIT_CHANCE: f32 = 0.25; // GUESSED
const CREW_DAMAGE: f32 = 12.0; // GUESSED (mission actors use 30)
const CREW_RANGE: f32 = 90.0; // GUESSED
// heli52: police heli door gun = retail SR1 weapons.xtbl 'm16' (notoriety_spawn police_heli weapon m16, npc_swat crew).
// STILWATER_HELI52_GUN=0 = the heli47 GUESSED gun above. Per-shot hit = a random ray inside the spread cone vs the player capsule.
const CREW52_REFIRE: f32 = 0.100; // m16 Refire_Delay 100 ms (m16 has no npc_refire_delay row; that NPCs then use Refire_Delay is GUESSED)
const CREW52_BURST: u32 = 3; // GUESSED: burst length = NPC_To_Spread_Max (3 shots to max spread)
const CREW52_BURST_GAP: f32 = 0.75; // GUESSED: pause = NPC_To_Spread_Min 750 ms (time for the spread to fall back to min)
const CREW52_SPREAD_MIN: f32 = 0.7; // deg, m16 NPC_Spread_Min
const CREW52_SPREAD_MAX: f32 = 6.0; // deg, m16 NPC_Spread_Max
const CREW52_TO_MAX: f32 = 3.0; // shots, NPC_To_Spread_Max
const CREW52_TO_MIN: f32 = 0.75; // s, NPC_To_Spread_Min 750 ms
const CREW52_SHOOTER: f32 = 2.0; // m16 NPC Movement_Multiplier_Vehicle (gunner rides the heli; that it applies is GUESSED)
const CREW52_LOCK_DEG: f32 = 11.0; // ai_rank_attribs Rank 2 (SWAT) Weapon_lock_on_constant (added, decays linearly = GUESSED)
const CREW52_LOCK_TIME: f32 = 5.0; // ai_rank_attribs Rank 2 Weapon_lock_on_time (s)
const CREW52_DAMAGE: f32 = 40.0; // m16 Damage_Max/Player_Damage (player Hit_Points 1000, spawn_info_ranks)
const CREW52_RANGE: f32 = 200.0; // m16 AI_Range_Max 200
const CREW52_BODY_R: f32 = 0.35; // GUESSED player capsule radius (feet+0.3 .. 1.5 m)
const CREW52_VEH_DAMAGE: f32 = 175.0; // m16 Damage_Max/NPC_Damage (non-player target; SR1 m16 has no Vehicle_Damage_Scale = 1.0)
const CREW52_LOCK_RESTART: f32 = 2.5; // GUESSED, same as police38 foot cops: lock-on restarts after 2.5 s without a shot
/// heli52: app.rs sets this every frame before police_frame (player sits in a car -> gunner hits go to the car, police37 style).
static PLAYER_IN_CAR52: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn set_player_in_car52(b: bool) { PLAYER_IN_CAR52.store(b, std::sync::atomic::Ordering::Relaxed); }
fn gun52_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(gun52_on_raw146); } gun52_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn gun52_on_raw146() -> bool { !std::env::var("STILWATER_HELI52_GUN").is_ok_and(|v| v.trim() == "0") }
/// heli52: m16 SpreadTargetMovementMultipliers by player speed (walk 1.25 run 1.5 sprint 2.0 vehicle 1.5; speed bands GUESSED).
fn target_mult52(speed: f32, in_car: bool) -> f32 {
    if in_car { if speed > 0.3 { 1.5 } else { 1.0 } } else { crate::police::target_mult38(speed) } // police38 speed bands (sr1 walk 1.1 run 4.5 sprint 10.6)
}
/// heli47 phase 5: damage of one player bullet on a heli (GUESSED; retail weapon damage vs vehicle hp not decoded):
/// police heli 7000 hp -> ~47 hits.
const BULLET_DMG: f32 = 150.0;
/// heli47 phase 5: damage of one police gunner hit on the player's heli (GUESSED; 8000 hp -> ~130 hits).
const HELI_BULLET_DMG: f32 = 60.0;

/// heli47: ray (origin, unit dir) vs capsule a0-a1 radius r -> distance along the ray (approx: closest approach).
fn ray_capsule(o: Vec3, d: Vec3, a0: Vec3, a1: Vec3, r: f32) -> Option<f32> {
    let u = a1 - a0;
    let w0 = o - a0;
    let (a, b, c, dd, e) = (d.dot(d), d.dot(u), u.dot(u), d.dot(w0), u.dot(w0));
    let den = a * c - b * b;
    let (mut t, mut s) = if den.abs() < 1e-6 { (0.0, e / c.max(1e-6)) } else { ((b * e - c * dd) / den, (a * e - b * dd) / den) };
    s = s.clamp(0.0, 1.0);
    if den.abs() >= 1e-6 { t = (a0 + u * s - o).dot(d) / a.max(1e-6); }
    if t < 0.0 { return None; }
    let p = o + d * t;
    let q = a0 + u * s;
    ((p - q).length() <= r).then_some(t)
}

impl Helis {
    /// heli47: police heli at notoriety 3-4 (app.rs hook every frame, OPT-IN with STILWATER_HELI47=1).
    pub fn police_frame(&mut self, combat: &mut crate::combat::Combat, player_pos: Vec3, player_active: bool, hour: f32, dt: f32, renderer: &mut Renderer, physics: &sr_physics::PhysicsWorld) {
        let level = combat.notoriety_level();
        { // heli50: wash log every 5 s
            static T50: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
            static L50: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let s = T50.get_or_init(std::time::Instant::now).elapsed().as_secs();
            if !self.wash_p.is_empty() && s % 5 == 0 && L50.swap(s, std::sync::atomic::Ordering::Relaxed) != s { // every 5 s
                let w = &self.wash_p[self.wash_p.len() / 2];
                log::info!("heli50: wash alive {} (em {} wet {} pos {:.1?} age {:.2}/{:.2} cap {:.1}) textures {:?} cam {:.1?}", self.wash_p.len(), w.em, w.wet, w.pos, w.age, w.life, w.cap, self.wash_names50, self.cam50);
            }
        }
        for w in self.wash_p.iter_mut() { // heli48: rotor wash puffs fly outwards and fade
            w.age += dt;
            w.pos += w.vel * dt;
            w.rot += w.spin * dt;
            if let Some(e) = wash50_em(w.wet, w.em) { // heli50: retail damping (per 1/30 s, GUESSED meaning) + accel; haze rolls along the ground, debris lands
                w.vel *= e.damp.powf(dt * 30.0);
                if e.debris {
                    w.vel.y += e.acc * dt;
                    if w.pos.y < w.floor + 0.03 { w.pos.y = w.floor + 0.03; w.vel = Vec3::new(w.vel.x * 0.85, w.vel.y.abs() * 0.3, w.vel.z * 0.85); w.spin *= 0.9; }
                } else {
                    w.pos.y = w.floor + 0.35 * e.size; // low over the ground (lower part hidden by it); top stays below the skids (cap, cards47)
                }
            } else {
                w.vel *= (-1.6 * dt).exp();
            }
        }
        self.wash_p.retain(|w| w.age < w.life);
        if police_on() && (combat.notoriety_level() >= POLICE_MIN_LEVEL || self.police.sim.is_some()) { self.start_blur(); } // heli48: player heli damage below now runs without the police switch
        self.poll_blur(renderer);
        // heli47 phase 5: the player's heli: smoke when damaged, crash + explode at 0 hp
        if let Some(ps) = self.sim.as_mut() {
            let maxhp = ps.p.max_hitpoints.max(1.0);
            // heli48: water - skids > 0.3 m under the surface = ditched: engine dead, no fireball, sinks
            // (retail heli_rotor_wash_wtr exists; sink speed/depth GUESSED). The pilot swims out (frame()).
            if let Some(w) = self.water48 {
                if ps.pos.y < w - 0.3 && !self.heli_sunk {
                    self.heli_sunk = true;
                    if self.heli_dying.is_none() { self.heli_dying = Some(0.0); }
                    self.heli_wreck = true;
                    self.heli_hp = self.heli_hp.min(0.0);
                    for v in self.sound.voices.drain(..) { crate::sfx::heli47_stop(v); }
                    splash48(&mut combat.fx, ps.pos, w);
                    log::info!("heli48: PLAYER HELI ditched in the water at {:?} (surface {w:.2}, pilot inside {})", ps.pos, self.flying);
                }
                if self.heli_sunk {
                    let t = (ps.pos.y - SINK_SPEED * dt).max(w - SINK_DEPTH);
                    if t < ps.pos.y { ps.pos.y = t; }
                    ps.vel = Vec3::ZERO;
                    ps.rotor = 0.0;
                    ps.pitch += (0.25 - ps.pitch) * (1.0 - (-0.5 * dt).exp()); // heli49: nose dips while sinking (GUESSED)
                    self.sink_log49 -= dt;
                    if self.sink_log49 <= 0.0 { self.sink_log49 = 2.0; log::info!("heli49: sunk player heli y {:.2} (surface {w:.2}, depth {:.2}) rotor {:.2} angle {:.2}", ps.pos.y, w - ps.pos.y, ps.rotor, ps.rotor_angle); }
                }
            }
            if self.heli_hp <= 0.0 && self.heli_dying.is_none() {
                self.heli_dying = Some(0.0);
                combat.fx.explosion(ps.pos + Vec3::Y * 1.5); if crate::sfx::expsnd173_on() { crate::sfx::explosion130("Vehicle", ps.pos + Vec3::Y * 1.5); } // fix173 EXPSND173 #165: heli blasts had no sound (cue GUESSED = Vehicle, no heli entry in explosions.xtbl)
                log::info!("heli47: PLAYER HELI destroyed in the air at {:?}", ps.pos);
            }
            self.heli_smoke_t -= dt;
            if let Some(t) = self.heli_dying.as_mut() {
                *t += dt;
                if self.heli_smoke_t <= 0.0 && !self.heli_sunk { self.heli_smoke_t = 0.08; combat.fx.smoke_puff(ps.pos + Vec3::Y * 1.5, 0.9); if !self.heli_wreck { combat.fx.flame(ps.pos + Vec3::Y * 1.8); } }
                if !self.heli_wreck && ((ps.grounded && *t > 0.3) || *t > 15.0) {
                    self.heli_wreck = true;
                    combat.fx.explosion(ps.pos + Vec3::Y * 1.0);
                    combat.fx.explosion(ps.pos + Vec3::Y * 2.0); if crate::sfx::expsnd173_on() { crate::sfx::explosion130("Vehicle", ps.pos + Vec3::Y * 2.0); } // fix173 EXPSND173 #165: heli blasts had no sound (cue GUESSED = Vehicle, no heli entry in explosions.xtbl)
                    for v in self.sound.voices.drain(..) { crate::sfx::heli47_stop(v); }
                    if self.flying { combat.ctl.health.health.damage(100000.0, sr_gameplay::DeathCause::Damage); }
                    log::info!("heli47: PLAYER HELI crashed + exploded at {:?} (pilot inside {})", ps.pos, self.flying);
                }
            } else if self.heli_hp < 0.35 * maxhp && self.heli_smoke_t <= 0.0 {
                self.heli_smoke_t = 0.15;
                combat.fx.smoke_puff(ps.pos + Vec3::Y * 2.0 + ps.rotation() * Vec3::new(0.0, 0.0, -1.5), 0.6);
            }
        }
        // heli49: player-heli rotor wash now runs before the police early return (it never ran with POLICE=0)
        self.wash_tex_poll49(renderer);
        if let Some(ps) = self.sim.as_ref() && !self.heli_wreck { wash48(&mut self.wash_p, ps, physics, self.water48, &mut self.wash48, dt); } // heli48
        if !police_on() {
            return; // heli48: moved below the player-heli damage block (DMG_QA crash never ran with POLICE=0)
        }
        let player_flying = self.flying;
        let mut heli_hits = 0u32; // gunner hits on the player's heli this frame
        let p = &mut self.police;
        // QA: STILWATER_HELI47_POLICE_QA=1 = act as if the level were 3 (the heli only; no cops)
        let qa = std::env::var("STILWATER_HELI47_POLICE_QA").is_ok_and(|v| v.trim() == "1");
        let level = if qa { level.max(POLICE_MIN_LEVEL) } else { level };
        // heli49: real SR1 police system: the heli is wanted at the SR1 notoriety_spawn Helicopter rows (levels 4-5,
        // police2::rules, heli_4dr_police01, 4 x lw_w_m_swat01, 8-15 s) and spawns when the SR1 director dispatches
        // that wave (police.rs spawn_cop -> sr1_dispatch49). QA (_POLICE_QA=1) and STILWATER_HELI49_SR1=0 = heli48 (SR2 levels 3+).
        let sr1 = sr1_mode49() && !qa;
        let wanted = if sr1 { crate::police2::rules::row_for(crate::police2::rules::ResourceTier::Helicopter, level).is_some() } else { level >= POLICE_MIN_LEVEL };
        // a wave dispatched while a heli (or its wreck) is still out is dropped: the next one comes with the director's next 8-15 s dispatch
        if SR1_HELI49.swap(false, std::sync::atomic::Ordering::Relaxed) && sr1 && p.sim.is_none() {
            if !p.sr1_go49 { log::info!("heli49: SR1 police director dispatched the Helicopter wave (level {level})"); }
            p.sr1_go49 = true;
        }
        if sr1 && wanted && p.sim.is_none() && p.params.is_some() && std::mem::take(&mut p.sr1_go49) && p.wait.is_none() {
            p.wait = Some(0.0); // the director already ran the retail 8-15 s timer
        }
        if wanted && p.params.is_none() && p.rx.is_none() {
            let (tx, rx) = channel();
            std::thread::spawn(move || { let _ = tx.send(load(POLICE_HELI)); });
            p.rx = Some(rx);
            let (tx, rx) = channel();
            std::thread::spawn(move || { let _ = tx.send(load_crew()); });
            p.crew_rx = Some(rx);
            log::info!("heli47: police level {level} -> loading {POLICE_HELI}");
        }
        if let Some(rx) = &p.rx
            && let Ok(r) = rx.try_recv()
        {
            p.rx = None;
            match r {
                Ok(mut l) => {
                    let rot: Vec<Rotor> = l.data.car.wheels.iter().map(|w| l.rotors.get(w.part).copied().unwrap_or(Rotor { axis: Vec3::Y, main: true })).collect();
                    if let Some(models) = crate::drive::upload(renderer, &mut l.data) {
                        p.mesh = Some(HeliMesh { models, rotors: rot });
                    }
                    p.params = Some(l.params);
                    p.audio = std::mem::take(&mut l.audio);
                    p.layers = std::mem::take(&mut l.layers);
                }
                Err(e) => log::warn!("heli47: police heli load failed: {e}"),
            }
        }
        if let Some(rx) = &p.crew_rx
            && let Ok(r) = rx.try_recv()
        {
            p.crew_rx = None;
            if let Some(mut c) = r {
                let mut parts = Vec::new();
                let real = !c.body.textures.is_empty();
                if real {
                    let mut b = std::mem::replace(&mut c.body, crate::sr2_peds::stub_body(&c.rig, "heli47_none", [1.0; 3]));
                    b.lods.truncate(1);
                    if let Some(g) = crate::sr2_peds::upload_body(renderer, b) {
                        for part in g.lods.into_iter().next().into_iter().flatten() { parts.push((part.model, part.slots)); }
                    }
                } else {
                    for pt in c.body.lods.first().into_iter().flatten() {
                        for (k, (verts, idx, draws, slots)) in crate::sr2_peds::split_part(pt, sr_render::MAX_BONES).into_iter().enumerate() {
                            let draws: Vec<sr_render::EntityDraw> = draws.iter().map(|d| sr_render::EntityDraw { first: d.first, count: d.count, shade: d.shade, tint: d.tint, ..Default::default() }).collect();
                            if let Some(m) = renderer.upload_skinned(&format!("heli47_swat:{k}"), bytemuck::cast_slice(&verts), &idx, &draws) { parts.push((m, slots)); }
                        }
                    }
                }
                log::info!("heli47: crew uploaded ({} parts, real {real})", parts.len());
                p.crew = Some(CrewGpu { rig: c.rig, parts, clips: c.clips, drawn: Vec::new() });
            }
        }
        // spawn after the retail 8-15 s delay
        if ((wanted && !sr1) || p.wait.is_some()) && p.sim.is_none() && p.params.is_some() { // dispatched: the 8-15 s timer runs out even if the level drops (heli49: SR1 mode waits for the director)
            p.rng = p.rng.wrapping_mul(1664525).wrapping_add(1013904223);
            let w = p.wait.get_or_insert(POLICE_SPAWN_S.0 + (p.rng >> 8) as f32 / (1u32 << 24) as f32 * (POLICE_SPAWN_S.1 - POLICE_SPAWN_S.0));
            *w -= dt;
            if *w <= 0.0 {
                p.wait = None;
                let a = (p.rng >> 4) as f32 / (1u32 << 28) as f32 * std::f32::consts::TAU;
                let at = player_pos + Vec3::new(a.sin() * 150.0, 45.0, a.cos() * 150.0);
                let mut sim = HeliSim::new(p.params.clone().unwrap_or_default(), at, a + std::f32::consts::PI);
                sim.rotor = 1.0;
                sim.grounded = false;
                p.orbit = a;
                p.calm_t = 0.0;
                log::info!("heli47: POLICE HELI {POLICE_HELI} spawned at {at:?} (level {level})");
                p.hp = sim.p.max_hitpoints;
                p.dying = None;
                p.sim = Some(sim);
            }
        }
        let Some(sim) = p.sim.as_mut() else { return };
        p.calm_t = if wanted { 0.0 } else { p.calm_t + dt };
        let leaving = p.calm_t > 10.0; // GUESSED: flies off 10 s after the level drops below 3
        p.orbit += ORBIT_W * dt;
        let target = if leaving {
            sim.pos + Vec3::new((sim.pos - player_pos).x, 0.0, (sim.pos - player_pos).z).normalize_or_zero() * 100.0 + Vec3::Y * 20.0
        } else {
            {
                // QA: STILWATER_HELI47_ORBIT="radius height" (close look at the crew)
                let (r, h) = std::env::var("STILWATER_HELI47_ORBIT").ok().and_then(|v| { let mut it = v.split_whitespace().filter_map(|x| x.parse::<f32>().ok()); Some((it.next()?, it.next()?)) }).unwrap_or((ORBIT_R, ORBIT_H));
                player_pos + Vec3::new(p.orbit.sin() * r, h, p.orbit.cos() * r)
            }
        };
        // heli48: keep the police heli clear of the city: target >= 12 m over the roof below it, and climb
        // when a building is within 25 m ahead (GUESSED; retail AI heli pathing not decoded)
        let target = match physics.raycast_static(Vec3::new(target.x, target.y + 150.0, target.z), Vec3::NEG_Y, 300.0) {
            Some(h) => Vec3::new(target.x, target.y.max(h.point.y + 12.0), target.z),
            None => target,
        };
        let mv = Vec3::new(sim.vel.x, 0.0, sim.vel.z);
        let blocked = mv.length() > 1.0 && physics.raycast_static(sim.pos + Vec3::Y * 1.5, mv.normalize(), 25.0).is_some();
        let to = target - sim.pos;
        let flat = Vec3::new(to.x, 0.0, to.z);
        // nose toward the target when far, toward the player when on station (spotting)
        let on_st = !(flat.length() > 25.0 || leaving);
        let look = if on_st { player_pos - sim.pos } else { flat };
        // on station: turn the left door (floor gunner passenger_4) to the player (GUESSED retail circling)
        let want_yaw = look.x.atan2(look.z) + if on_st && p.dying.is_none() { -std::f32::consts::FRAC_PI_2 } else { 0.0 };
        let dyaw = (want_yaw - sim.yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
        let fwd = sim.forward();
        let right = Vec3::new(fwd.z, 0.0, -fwd.x);
        let v_f = sim.vel.dot(fwd);
        let v_r = sim.vel.dot(right);
        let c = HeliControls {
            yaw: (dyaw * 1.5).clamp(-1.0, 1.0),
            pitch: (flat.dot(fwd) / 25.0 - v_f / 12.0).clamp(-1.0, 1.0),
            roll: (flat.dot(right) / 25.0 - v_r / 12.0).clamp(-1.0, 1.0),
            lift: if blocked { 1.0 } else { (to.y / 6.0 - sim.vel.y / 8.0).clamp(-1.0, 1.0) }, // heli48: climb over
            engine: true,
        };
        // QA: STILWATER_HELI47_SHOOT_QA=1 = the player fires (combat QA_FIRE33) every 0.25 s while the police heli flies
        // (use with STILWATER_HELI47_WATCH_POLICE=1 so the aim camera looks at it, and --give <gun>).
        if std::env::var("STILWATER_HELI47_SHOOT_QA").is_ok_and(|v| v.trim() == "1") && p.dying.is_none() && (sim.pos - player_pos).length() < 70.0 {
            p.qa_fire_t -= dt;
            if p.qa_fire_t <= 0.0 { p.qa_fire_t = 0.25; crate::combat::QA_FIRE33.store(true, std::sync::atomic::Ordering::Relaxed); }
        }
        // heli47 phase 5: the player's bullets (combat.shots of last frame: origin, dir, distance to what they hit)
        // vs a capsule along the heli body (radius / length GUESSED from the car_pc bbox -1.07..1.07 x, -8.1..5.8 z).
        if p.dying.is_none() {
            let up = sim.rotation() * Vec3::Y;
            let fw = sim.rotation() * Vec3::Z;
            let a0 = sim.pos + up * 1.4 + fw * 4.5;
            let a1 = sim.pos + up * 1.4 - fw * 6.5;
            for &(o, d, dist) in &combat.shots {
                if let Some(t) = ray_capsule(o, d, a0, a1, 1.35)
                    && t <= dist + 0.5
                {
                    // heli52: retail damage of the player's gun on a vehicle (NPC_Damage x Vehicle_Damage_Scale, like Drive car hits)
                    let wd = combat.ctl.inventory.current().map(|s| s.state.weapon.damage_max_npc * s.state.weapon.vehicle_damage_scale).filter(|d| *d > 0.0);
                    p.hp -= if gun52_on() { wd.unwrap_or(BULLET_DMG) } else { BULLET_DMG };
                    p.bullet_hits += 1;
                    combat.fx.impact(o + d * t, -d, d);
                }
            }
            if p.hp <= 0.0 {
                p.dying = Some(0.0);
                combat.fx.explosion(sim.pos + Vec3::Y * 1.5); if crate::sfx::expsnd173_on() { crate::sfx::explosion130("Vehicle", sim.pos + Vec3::Y * 1.5); } // fix173 EXPSND173 #165: heli blasts had no sound (cue GUESSED = Vehicle, no heli entry in explosions.xtbl)
                log::info!("heli47: POLICE HELI SHOT DOWN after {} hits at {:?}", p.bullet_hits, sim.pos);
            }
        }
        let mut c = c;
        if let Some(t) = p.dying.as_mut() {
            *t += dt;
            // going down: spinning, losing lift (GUESSED crash: auto-rotation spiral), smoke trail
            c = HeliControls { yaw: 1.0, lift: -1.0, pitch: 0.3, roll: 0.0, engine: *t < 1.5 };
            sim.yaw_rate = sim.yaw_rate.max(2.5);
            p.smoke_t -= dt;
            if p.smoke_t <= 0.0 && !p.sunk { p.smoke_t = 0.08; combat.fx.smoke_puff(sim.pos + Vec3::Y * 1.5, 0.9); if !p.exploded { combat.fx.flame(sim.pos + Vec3::Y * 1.8); } }
            if !p.exploded && (sim.grounded || *t > 15.0) {
                p.exploded = true;
                p.wreck_t = 0.0;
                combat.fx.explosion(sim.pos + Vec3::Y * 1.0);
                combat.fx.explosion(sim.pos + Vec3::Y * 2.0); if crate::sfx::expsnd173_on() { crate::sfx::explosion130("Vehicle", sim.pos + Vec3::Y * 2.0); } // fix173 EXPSND173 #165: heli blasts had no sound (cue GUESSED = Vehicle, no heli entry in explosions.xtbl)
                for v in p.sound.voices.drain(..) { crate::sfx::heli47_stop(v); }
                log::info!("heli47: police heli CRASHED + exploded at {:?}", sim.pos);
            }
        } else if (p.hp / sim.p.max_hitpoints.max(1.0)) < 0.35 {
            p.smoke_t -= dt;
            if p.smoke_t <= 0.0 { p.smoke_t = 0.15; combat.fx.smoke_puff(sim.pos + Vec3::Y * 2.0 + sim.rotation() * Vec3::new(0.0, 0.0, -1.5), 0.6); }
        }
        if !p.sunk { sim.step(c, dt, &crate::bike::PhysGround(physics), 0.0); } // heli49: a ditched police heli only sinks
        let imp = sim.take_impact(); // heli48: crash collision damage (police heli)
        if imp > IMPACT_SAFE && p.dying.is_none() {
            p.hp -= (imp - IMPACT_SAFE) * IMPACT_DMG;
            log::info!("heli48: police heli impact {imp:.1} m/s, hp {:.0}", p.hp);
            if p.hp <= 0.0 { p.dying = Some(0.0); combat.fx.explosion(sim.pos + Vec3::Y * 1.5); if crate::sfx::expsnd173_on() { crate::sfx::explosion130("Vehicle", sim.pos + Vec3::Y * 1.5); } } // fix173 EXPSND173 #165
        }
        // heli48: police heli into the water = ditched (no fireball), sinks, removed with the wreck timer
        if let Some(w) = p.water {
            if sim.pos.y < w - 0.3 && !p.exploded {
                p.exploded = true;
                p.wreck_t = 0.0;
                p.sunk = true;
                if p.dying.is_none() { p.dying = Some(0.0); }
                for v in p.sound.voices.drain(..) { crate::sfx::heli47_stop(v); }
                splash48(&mut combat.fx, sim.pos, w);
                log::info!("heli48: police heli ditched in the water at {:?} (surface {w:.2})", sim.pos);
            }
            if p.sunk {
                let t = (sim.pos.y - SINK_SPEED * dt).max(w - SINK_DEPTH);
                if t < sim.pos.y { sim.pos.y = t; }
            }
        }
        if p.exploded {
            p.wreck_t += dt;
            sim.vel = Vec3::ZERO;
            sim.rotor = 0.0;
            if let Some(cg) = p.crew.as_mut() { cg.drawn.clear(); }
            p.light = None;
            if p.wreck_t > 12.0 {
                log::info!("heli47: police heli wreck removed");
                p.sim = None;
                p.exploded = false;
                p.dying = None;
                p.sunk = false; // heli48
            }
            return;
        }
        p.sound.frame(&p.audio, &p.layers, sim, 0.5, "police heli");
        wash48(&mut self.wash_p, sim, physics, p.water, &mut p.wash, dt); // heli48
        // heli47 phase 4: crew poses + floor gunners firing at the player
        p.clock += dt;
        if p.seats.is_empty() {
            // engine heli space (x mirrored, y + 1.54 ground shift like the mesh): driver, passenger_1, passenger_4 (left floor, faces out), passenger_5
            p.seats = vec![(Vec3::new(0.328, 1.01, 1.372), 0.0), (Vec3::new(-0.328, 1.01, 1.372), 0.0), (Vec3::new(0.401, 0.73, 0.647), std::f32::consts::FRAC_PI_2), (Vec3::new(-0.401, 0.73, 0.647), -std::f32::consts::FRAC_PI_2)];
        }
        let hm = Mat4::from_rotation_translation(sim.rotation(), sim.pos);
        let gun52 = gun52_on();
        let on_station = !leaving && (sim.pos - player_pos).length() < if gun52 { CREW52_RANGE } else { CREW_RANGE };
        // heli52: player speed (target movement multiplier) + lock-on time while the crew engages
        if dt > 0.0 { if let Some(lp) = p.last_pp52 { let v = (player_pos - lp).length() / dt; p.speed52 += (v.min(60.0) - p.speed52) * (1.0 - (-dt * 4.0).exp()); } }
        p.last_pp52 = Some(player_pos);
        if on_station && player_active && p.dying.is_none() && level >= POLICE_MIN_LEVEL { p.lock52 += dt; } else { p.lock52 = 0.0; }
        p.gap52 += dt;
        let in_car52 = PLAYER_IN_CAR52.load(std::sync::atomic::Ordering::Relaxed) && !player_flying;
        if let Some(cg) = p.crew.as_mut() {
            cg.drawn.clear();
            for (k, &(seat, yaw)) in p.seats.clone().iter().enumerate() {
                let gunner = k >= 2;
                let g = k.saturating_sub(2).min(1);
                let m = hm * Mat4::from_translation(seat) * Mat4::from_rotation_y(yaw);
                let out_dir = m.transform_vector3(Vec3::Z).normalize_or_zero();
                let to_p = (player_pos + Vec3::Y * 1.2 - m.w_axis.truncate()).normalize_or_zero();
                let can = gunner && on_station && p.dying.is_none() && player_active && level >= POLICE_MIN_LEVEL && out_dir.dot(to_p) > 0.2;
                if gunner {
                    p.fire_t[g] -= dt;
                    p.fire_anim[g] = (p.fire_anim[g] - dt).max(0.0);
                    p.spread52[g] = (p.spread52[g] - dt / CREW52_TO_MIN).max(0.0); // heli52: spread recovers to min in 750 ms
                    if gun52 && can && p.fire_t[g] <= 0.0 {
                        // heli52: retail m16 burst shot
                        p.burst52[g] += 1;
                        if p.gap52 > CREW52_LOCK_RESTART { p.lock52 = 0.0; }
                        p.gap52 = 0.0;
                        p.fire_t[g] = if p.burst52[g] >= CREW52_BURST { p.burst52[g] = 0; CREW52_REFIRE + CREW52_BURST_GAP } else { CREW52_REFIRE };
                        p.fire_anim[g] = 0.3;
                        let sp = (CREW52_SPREAD_MIN + (CREW52_SPREAD_MAX - CREW52_SPREAD_MIN) * p.spread52[g].min(1.0)) * CREW52_SHOOTER * target_mult52(p.speed52, in_car52)
                            + CREW52_LOCK_DEG * (1.0 - p.lock52 / CREW52_LOCK_TIME).max(0.0);
                        p.spread52[g] = (p.spread52[g] + 1.0 / CREW52_TO_MAX).min(1.0);
                        let mut rnd = || { p.rng = p.rng.wrapping_mul(1664525).wrapping_add(1013904223); (p.rng >> 8) as f32 / (1u32 << 24) as f32 };
                        let (u, v) = (rnd(), rnd());
                        let from = m.transform_point3(Vec3::new(0.0, 0.5, 0.6));
                        let aim = player_pos + Vec3::Y * 1.0;
                        let dir0 = (aim - from).normalize_or_zero();
                        // uniform over the cone's disk (half angle sp, GUESSED distribution)
                        let side = dir0.cross(Vec3::Y).normalize_or(Vec3::X);
                        let up = side.cross(dir0).normalize_or(Vec3::Y);
                        let ang = sp.to_radians() * u.sqrt();
                        let ph = v * std::f32::consts::TAU;
                        let dir = (dir0 + (side * ph.cos() + up * ph.sin()) * ang.tan()).normalize_or_zero();
                        // target: the player's body; in a car / flying the vehicle around him (car 1.1 m, heli 1.35 m radius, GUESSED)
                        let tr = if player_flying { 1.35 } else if in_car52 { 1.1 } else { CREW52_BODY_R };
                        let hit_t = ray_capsule(from, dir, player_pos + Vec3::Y * 0.3, player_pos + Vec3::Y * 1.5, tr);
                        let clear = hit_t.is_some_and(|t| physics.raycast_static(from, dir, (t - 0.3).max(0.1)).is_none());
                        combat.fx.muzzle_flash(from, dir);
                        crate::sfx::weapon("M16_FIRE_NPC", from);
                        p.shots += 1;
                        p.sum_sp52 += sp;
                        if let (Some(t), true) = (hit_t, clear) {
                            let at = from + dir * t;
                            p.hits += 1;
                            if player_flying {
                                heli_hits += 1;
                                combat.fx.impact(at, -dir, dir);
                            } else if in_car52 && crate::police::carfire37_on() {
                                crate::police::push_car_hit37(at, CREW52_VEH_DAMAGE); // the car takes the bullet (drive.apply_damage), not the driver
                                p.car52 += 1;
                                combat.fx.impact(at, -dir, dir);
                            } else {
                                combat.ctl.health.health.damage(CREW52_DAMAGE, sr_gameplay::DeathCause::Damage);
                                p.dmg52 += CREW52_DAMAGE;
                                combat.fx.blood(at, dir);
                            }
                            combat.fx.tracer(from, at);
                        } else {
                            combat.fx.tracer(from, from + dir * ((aim - from).length() + 6.0));
                        }
                    } else if !gun52 && can && p.fire_t[g] <= 0.0 {
                        p.fire_t[g] = CREW_FIRE_EVERY;
                        p.fire_anim[g] = 0.3;
                        p.rng = p.rng.wrapping_mul(1664525).wrapping_add(1013904223);
                        let roll = (p.rng >> 8) as f32 / (1u32 << 24) as f32;
                        let from = m.transform_point3(Vec3::new(0.0, 0.5, 0.6));
                        let aim = player_pos + Vec3::Y * 1.2;
                        let dir = (aim - from).normalize_or_zero();
                        let clear = physics.raycast_static(from, dir, ((aim - from).length() - if crate::los188::on() { 0.05 } else { 0.5 }).max(0.1)).is_none();
                        combat.fx.muzzle_flash(from, dir);
                        p.shots += 1;
                        if clear && roll < CREW_HIT_CHANCE {
                            p.hits += 1;
                            if player_flying {
                                heli_hits += 1; // the bullet hits the player's heli (phase 5), not the pilot
                                combat.fx.impact(aim, -dir, dir);
                            } else {
                                combat.ctl.health.health.damage(CREW_DAMAGE, sr_gameplay::DeathCause::Damage);
                                p.dmg52 += CREW_DAMAGE; // heli52 A/B stat
                                combat.fx.blood(aim, dir);
                            }
                            combat.fx.tracer(from, aim);
                        } else {
                            let side = Vec3::new(-dir.z, 0.0, dir.x) * (0.8 + roll * 2.0);
                            combat.fx.tracer(from, aim + side + dir * 6.0);
                        }
                    }
                }
                let ci = if !gunner { 0 } else if p.fire_anim[g] > 0.0 { 2 + 2 * g } else { 1 + 2 * g };
                let Some(clip) = cg.clips.get(ci).and_then(|c| c.as_ref()).or_else(|| cg.clips.first().and_then(|c| c.as_ref())) else { continue };
                let local = clip.sample_local_trs(&cg.rig, (p.clock + k as f32 * 0.37) % clip.duration().max(0.05));
                let gl = sr_anim::sr2_pose::global_from_local(&cg.rig, &local);
                // pelvis onto the seat point (the POLI clips' origin is not the pelvis: shot n_sheet showed the crew under the skids)
                let pel = cg.rig.find("Pelvis").and_then(|i| gl.get(i)).map_or(0.0, |g| g.w_axis.y);
                let m = m * Mat4::from_translation(Vec3::new(0.0, -pel, 0.0));
                if !CREW_LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) { log::info!("heli47: crew clip pelvis y {pel:.2} (shifted onto the seat)"); }
                let pal = sr_anim::sr2_pose::skin_matrices_mirror_x(&cg.rig, &gl);
                let pals = cg.parts.iter().map(|(_, slots)| slots.iter().map(|&s| pal.get(s as usize).copied().unwrap_or(Mat4::IDENTITY)).collect()).collect();
                cg.drawn.push((m, pals));
            }
        }
        // searchlight at night: retail point spotlight_fx + heli_spotlight effect (beam look GUESSED)
        p.light = None;
        if (crate::night38::lit(hour, 0.0) || std::env::var("STILWATER_HELI47_LIGHT_QA").is_ok_and(|v| v.trim() == "1")) && !leaving {
            p.light = Some((hm.transform_point3(Vec3::new(0.0, 0.5, 2.583)), player_pos));
        }
        p.log_t2 += dt;
        p.log52 += dt;
        if p.log52 > 10.0 { p.log52 = 0.0; log::info!("heli52: gun {} shots {} hits {} (car {}) player dmg {:.0} mean spread {:.1} deg lock {:.1} s player speed {:.1} dist {:.0} health {:.2}", if gun52 { "m16" } else { "heli47" }, p.shots, p.hits, p.car52, p.dmg52, p.sum_sp52 / p.shots.max(1) as f32, p.lock52, p.speed52, (sim.pos - player_pos).length(), combat.ctl.health.health.fraction()); }
        if p.log_t2 > 3.0 { p.log_t2 = 0.0; log::info!("heli47: police crew {} drawn, gunner shots {} hits {} (player health {:.2}), searchlight {}, police heli hp {:.0} (player bullet hits {})", p.crew.as_ref().map_or(0, |c| c.drawn.len()), p.shots, p.hits, combat.ctl.health.health.fraction(), p.light.is_some(), p.hp, p.bullet_hits); }
        p.log_t += dt;
        if p.log_t > 1.0 {
            p.log_t = 0.0;
            log::info!("heli47: police heli pos ({:.0},{:.0},{:.0}) dist {:.0} m alt {:.0} speed {:.1} level {level} leaving {leaving}", sim.pos.x, sim.pos.y, sim.pos.z, (sim.pos - player_pos).length(), sim.pos.y - player_pos.y, sim.speed());
        }
        if heli_hits > 0 {
            self.heli_hp -= heli_hits as f32 * if gun52_on() { CREW52_VEH_DAMAGE } else { HELI_BULLET_DMG }; // heli52: m16 NPC_Damage
        }
        if leaving && (sim.pos - player_pos).length() > 250.0 {
            log::info!("heli47: police heli gone");
            for v in p.sound.voices.drain(..) { crate::sfx::heli47_stop(v); }
            if let Some(c) = p.crew.as_mut() { c.drawn.clear(); }
            p.light = None;
            p.sim = None;
        }
    }
}

/// heli47: retail pilot clips (vehicle_interaction_info 'Heli Standard' -> vi_enter 'Heli Police Driver' =
/// Enter Left Open Default + Enter Left, vi_exit 'Exit Left High', vi_ride 'Heli Driver' = Drive;
/// anim_police_4d.xtbl: auto_entrl_opn, POLI_EntrL, AUTO_ExtL_Hi, POLI_Drv - VERIFIED rows).
/// The sr2rig43 car set (Hi size) with EnterL / Drive replaced by the POLI clips; door close = AUTO_RideL_Close (GUESSED).
fn load_pilot() -> Option<(sr_anim::Rig, sr_anim::sr2_carride::Sr2CarClips)> {
    use sr_anim::sr2_carride::{Sr2CarClip, Sr2CarClips, Sr2CarSize};
    let rig = crate::sr2_peds::load_rig2()?;
    let dir = sr_formats::sr2_vpp::find_sr2_install()?;
    let vpp = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")).ok()?;
    let get = |n: &str| { let f = format!("{n}.anim_pc"); vpp.find(&f).or_else(|| vpp.find(&f.to_ascii_lowercase())).and_then(|e| vpp.read(e).ok()) };
    let mut set = Sr2CarClips::load(&rig, Sr2CarSize::Hi, |n| get(n));
    for (c, n) in [(Sr2CarClip::EnterL, "POLI_EntrL"), (Sr2CarClip::Drive, "POLI_Drv"), (Sr2CarClip::IdleDrive, "POLI_Drv"), (Sr2CarClip::ExitL, "AUTO_ExtL_Hi")] {
        let Some(i) = Sr2CarClip::ALL.iter().position(|x| *x == c) else { continue };
        match get(n).and_then(|d| sr_anim::sr2_pose::Sr2Clip::parse(n, &d, &rig).ok()) {
            Some(k) => {
                log::info!("heli47: pilot clip {n}: {:.2} s, {} tracks, root motion {:?}", k.duration(), k.mapped, k.anim.root_motion_translation);
                set.clips[i] = Some(k);
                set.names[i] = n.to_ascii_lowercase();
            }
            None => log::warn!("heli47: pilot clip {n} NOT found"),
        }
    }
    log::info!("heli47: pilot clip set {} found ({:?})", set.found(), set.names);
    Some((rig, set))
}

/// heli48: a retail SR2 heli spot. Crib helipads = garage_sr2_city.cts navpoints of the 4 'crib helipad'
/// garages (garage_sr2_city.xtbl: AI_Hotel_Helipad, HE_Loft_Crib_Airport, SR_Mega_Crib_Heli, SaintsHQ_heli -
/// their *_inside / *_interior save-vehicle box), AI landing spots = heli_land_sr2_city.cts (399 'ground'
/// navpoints). SR2 world coords = our SR1 engine coords (VERIFIED: the heli_land points by the church sit at
/// y -4.0 = SR1 street level); a spot is used only when our SR1 collision has ground within 1.5 m of the
/// retail height (SR2-only buildings/islands are skipped).
#[derive(Clone, Debug)]
pub struct Pad48 {
    pub name: String,
    pub pos: Vec3,
    pub yaw: Option<f32>,
    pub crib: bool,
}
static PADS48: std::sync::OnceLock<Vec<Pad48>> = std::sync::OnceLock::new();
const PAD48_RANGE: f32 = 300.0; // GUESSED: retail does not park helis for the player (ParkingSpawn 0)

/// heli48: `$Navpoint` / `$Pos` / `$Orient` triples of a retail .cts text (single-float orient = yaw, else None).
pub fn parse_navpoints48(t: &str) -> Vec<(String, Vec3, Option<f32>)> {
    let mut out = Vec::new();
    let (mut name, mut pos) = (None, None);
    for line in t.lines() {
        let l = line.trim();
        if let Some(r) = l.strip_prefix("$Navpoint:") {
            name = Some(r.trim().trim_matches('"').to_string());
            pos = None;
        } else if let Some(r) = l.strip_prefix("$Pos:") {
            let v: Vec<f32> = r.trim().trim_start_matches('<').trim_end_matches('>').split_whitespace().filter_map(|x| x.parse().ok()).collect();
            if v.len() == 3 { pos = Some(Vec3::new(v[0], v[1], v[2])); }
        } else if let Some(r) = l.strip_prefix("$Orient:")
            && let (Some(n), Some(p)) = (name.take(), pos.take())
        {
            let yaw = r.trim().strip_prefix('[').and_then(|x| x.strip_suffix(']')).and_then(|x| x.trim().parse::<f32>().ok());
            out.push((n, p, yaw));
        }
    }
    out
}

fn load_pads48(inst: &sr_formats::sr2_tables::Sr2Install) -> Vec<Pad48> {
    let mut v = Vec::new();
    if let Some(b) = inst.read("garage_sr2_city.cts") {
        for (n, p, y) in parse_navpoints48(&String::from_utf8_lossy(&b)) {
            let l = n.to_ascii_lowercase();
            if (l.contains("heli") && (l.ends_with("_inside") || l.ends_with("_interior"))) || l.ends_with("he_crib_airport_inside") {
                v.push(Pad48 { name: n, pos: p, yaw: y, crib: true });
            }
        }
    }
    if let Some(b) = inst.read("heli_land_sr2_city.cts") {
        for (n, p, y) in parse_navpoints48(&String::from_utf8_lossy(&b)) {
            v.push(Pad48 { name: n, pos: p, yaw: y, crib: false });
        }
    }
    log::info!("heli48: retail heli spots: {} crib helipads + {} heli_land navpoints", v.iter().filter(|p| p.crib).count(), v.iter().filter(|p| !p.crib).count());
    v
}

/// heli48: nearest retail heli spot within PAD48_RANGE whose ground exists in our SR1 collision.
/// STILWATER_HELI48_PADS=0 = old heli47 pad; STILWATER_HELI48_PAD=<name part> = only spots whose name contains it.
fn pick_pad48(player: &Player, hp: &HeliParams, pref_yaw: f32) -> Option<(Pad48, Vec3)> {
    if std::env::var("STILWATER_HELI48_PADS").is_ok_and(|v| v.trim() == "0") { return None; }
    let want = std::env::var("STILWATER_HELI48_PAD").ok().map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty());
    let pads = PADS48.get()?;
    let me = player.position();
    let hd = |p: Vec3| ((p.x - me.x).powi(2) + (p.z - me.z).powi(2)).sqrt();
    let mut c: Vec<&Pad48> = pads.iter().filter(|p| hd(p.pos) < PAD48_RANGE && want.as_ref().is_none_or(|w| p.name.to_ascii_lowercase().contains(w.as_str()))).collect();
    c.sort_by(|a, b| hd(a.pos).total_cmp(&hd(b.pos)));
    if std::env::var("STILWATER_HELI49_SURVEY").is_ok_and(|v| v.trim() == "1") { // heli49 QA: clearance of the 40 nearest spots
        for p in c.iter().take(40) {
            if let Some(h) = player.physics().raycast_static(p.pos + Vec3::Y * 3.0, Vec3::NEG_Y, 8.0).filter(|h| (h.point.y - p.pos.y).abs() < 1.5) {
                let r: Vec<&str> = (0..8).map(|k| clear49(player.physics(), h.point, k as f32 * std::f32::consts::FRAC_PI_4, hp).unwrap_or("ok")).collect();
                log::info!("heli49 survey: {} at ({:.1},{:.1},{:.1}) {:.0} m: yaw0..315 {r:?}", p.name, h.point.x, h.point.y, h.point.z, hd(p.pos));
            }
        }
    }
    let (mut tested, mut log) = (0, String::new());
    for p in c.iter().take(40) {
        tested += 1;
        let hit = player.physics().raycast_static(p.pos + Vec3::Y * 3.0, Vec3::NEG_Y, 8.0);
        let dy = hit.as_ref().map(|h| h.point.y - p.pos.y);
        if log.len() < 600 { log += &format!(" {}:{:.0}m/dy {:?}", p.name.trim_start_matches("heli_land_sr2_city_"), hd(p.pos), dy.map(|d| (d * 100.0).round() / 100.0)); }
        if let (Some(h), Some(d)) = (hit, dy)
            && d.abs() < 1.5
        {
            // heli49: rotor disc + tail boom must be clear of fences, lamp posts, trees, walls (any of 8 yaws)
            let Some(y) = clear_yaw49(player.physics(), h.point, hp, p.yaw.unwrap_or(pref_yaw)) else {
                if log.len() < 600 { log += " blocked"; }
                continue;
            };
            log::info!("heli48: retail heli spot {} (crib {}) at {:?} yaw {:?} -> {:.0} deg clear ground dy {d:.2} ({tested} tested:{log})", p.name, p.crib, h.point, p.yaw, y.to_degrees());
            let mut c = (*p).clone();
            c.yaw = Some(y);
            return Some((c, h.point));
        }
    }
    log::info!("heli48: no retail heli spot with SR1 ground within {PAD48_RANGE} m ({tested} tested:{log})");
    None
}

const WASH_DUST49: &str = "heli47_wash_dust49"; // heli50: was "heli49_wash_dust" - app.rs only drops cards whose texture starts with "heli47", so the heli49 wash cards piled up in combat.extra_cards every frame
const WASH_WTR49: &str = "heli47_wash_wtr49"; // heli50: see WASH_DUST49
impl Helis {
    /// heli49: load (once, when a heli exists) + upload the retail rotor-wash textures. STILWATER_HELI49_WASHTEX=0 = old white cards.
    fn wash_tex_poll49(&mut self, renderer: &mut Renderer) {
        if self.wash_rx49.is_none() && self.wash_tex49.is_empty() && (self.sim.is_some() || self.police.sim.is_some())
            && !std::env::var("STILWATER_HELI49_WASHTEX").is_ok_and(|v| v.trim() == "0")
        {
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let mut v = vec![(WASH_DUST49, crate::sr2_assets::rgba("ds_smoke_brn_haze.tga", &[])), (WASH_WTR49, crate::sr2_assets::rgba("ds_liquid_wht.tga", &[]))];
                if wash50_on() { // heli50: the other retail wash textures (debris cards + light haze + smoke volume)
                    for (k, f) in WASH50_TEX.iter() { v.push((*k, crate::sr2_assets::rgba(f, &[]))); }
                }
                if spot51_on() { v.push((SPOT_TEX51, crate::sr2_assets::rgba("ds_grad_blk02.tga", &["heli_spotlight"]))); } // heli51: retail beam texture
                let _ = tx.send(v);
            });
            self.wash_rx49 = Some(rx);
        }
        if let Some(rx) = &self.wash_rx49
            && let Ok(v) = rx.try_recv()
        {
            for (name, r) in v {
                match r {
                    Some((w, h, px)) => {
                        { // heli50: texture alpha / colour stats (why the retail-alpha wash is faint)
                            let n = (px.len() / 4).max(1) as f32;
                            let (mut am, mut ax, mut rgb) = (0.0f32, 0u8, [0.0f32; 3]);
                            for c in px.chunks_exact(4) { am += c[3] as f32; ax = ax.max(c[3]); for k in 0..3 { rgb[k] += c[k] as f32; } }
                            log::info!("heli50: wash texture {name} alpha mean {:.1} max {ax} rgb mean {:.0?}", am / n, rgb.map(|v| v / n));
                            self.wash_amax50.push((name, (ax as f32 / 255.0).max(0.05)));
                        }
                        if name == SPOT_TEX51 { // heli51: profile of the retail beam gradient (rows = v, cols = u)
                            let at = |x: u32, y: u32| { let i = ((y.min(h - 1) * w + x.min(w - 1)) * 4) as usize; [px[i], px[i + 1], px[i + 2], px[i + 3]] };
                            let rows: Vec<[u8; 4]> = (0..9).map(|k| at(w / 2, k * (h - 1) / 8)).collect();
                            let cols: Vec<[u8; 4]> = (0..9).map(|k| at(k * (w - 1) / 8, h / 2)).collect();
                            log::info!("heli51: spot texture ds_grad_blk02 {w}x{h} rgba down the middle column (v 0..1) {rows:?} across the middle row (u 0..1) {cols:?}");
                        }
                        let mut d = sr_render::TextureData::from_rgba(name, w, h, px);
                        d.alpha = sr_render::AlphaMode::Blend;
                        self.wash_tex49.push(renderer.upload_texture(&d));
                        self.wash_names50.push(name); // heli50
                        log::info!("heli49: rotor wash texture {name} {w}x{h} uploaded");
                    }
                    None => log::warn!("heli49: rotor wash texture {name} not found"),
                }
            }
            // keep wash_rx49 Some(..) after the answer so it is not loaded again (the channel is closed)
        }
    }
}

/// heli49: set by the SR1 police director's Helicopter wave (police.rs), read by police_frame.
static SR1_HELI49: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// heli49: STILWATER_HELI49_SR1 (default 1) = the police heli follows the SR1 police director.
pub fn sr1_mode49() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(sr1_mode49_raw146); } sr1_mode49_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn sr1_mode49_raw146() -> bool {
    !std::env::var("STILWATER_HELI49_SR1").is_ok_and(|v| v.trim() == "0")
}
/// heli49: police.rs calls this for each unit of an SR1 Helicopter wave. true = the flying police heli takes the
/// wave (police heli switch on, SR1 mode), so the host must NOT spawn those units as foot / car cops.
pub fn sr1_dispatch49() -> bool {
    if !police_on() || !sr1_mode49() { return false; }
    SR1_HELI49.store(true, std::sync::atomic::Ordering::Relaxed);
    true
}

/// heli49: main rotor hub height above the skids (heli_standard_01 mesh pivot 'rotorHeadGrips' y 2.77, VERIFIED log).
const HUB49: f32 = 2.8;

/// heli49: why a parked heli at ground point `g` with `yaw` would clip the city (None = clear). Uses the full
/// static query incl. soft props (lamp posts, fences, trash cans) and parked cars. Sizes: rotor disc = retail
/// Rotor_Radius + 0.4 m at the hub, tail boom = |Tail_Rotor_Center.z| + 0.6 m (margins GUESSED).
fn clear49(ph: &sr_physics::PhysicsWorld, g: Vec3, yaw: f32, hp: &HeliParams) -> Option<&'static str> {
    let fwd = Vec3::new(yaw.sin(), 0.0, yaw.cos());
    let right = Vec3::new(fwd.z, 0.0, -fwd.x);
    let hub = g + Vec3::Y * HUB49;
    let r = hp.rotor_radius.max(4.0) + 0.4;
    for k in 0..16 {
        let a = k as f32 * std::f32::consts::TAU / 16.0;
        if ph.raycast(hub, Vec3::new(a.cos(), 0.0, a.sin()), r).is_some() { return Some("rotor"); }
    }
    for k in 0..8 { // overhangs / canopies just above the blades
        let a = k as f32 * std::f32::consts::FRAC_PI_4;
        if ph.raycast(hub + Vec3::new(a.cos(), 0.0, a.sin()) * r * 0.7, Vec3::Y, 2.5).is_some() { return Some("overhead"); }
    }
    let tl = hp.tail_rotor_center.z.abs().max(5.0) + 0.6;
    for h in [0.4f32, 1.0, 1.8] {
        if ph.raycast(g + Vec3::Y * h, -fwd, tl).is_some() { return Some("tail"); }
        if ph.raycast(g + Vec3::Y * h, fwd, 3.5).is_some() { return Some("nose"); }
        if ph.raycast(g + Vec3::Y * h, right, 1.8).is_some() || ph.raycast(g + Vec3::Y * h, -right, 1.8).is_some() { return Some("side"); }
    }
    let te = g - fwd * (tl - 0.6);
    if ph.raycast(te + Vec3::Y * 3.0, Vec3::NEG_Y, 4.5).is_some_and(|h| h.point.y > g.y + 1.0) { return Some("tail ground"); }
    None
}

/// heli49: rotor disc + tail boom contact (the sim only probes the body): rays from the hub (12 directions, rotor
/// radius) and along the tail boom (from 1.2 m behind the centre, so the pilot's capsule is not hit); a hit pushes
/// the heli out by the overlap (max 6 m/s), removes the velocity into it and stops the yaw when the tail touches.
/// GUESSED response (retail: rotor/tail collision not decoded). STILWATER_HELI49_PUSH=0 = off.
fn body_push49(sim: &mut HeliSim, ph: &sr_physics::PhysicsWorld, dt: f32) {
    if std::env::var("STILWATER_HELI49_PUSH").is_ok_and(|v| v.trim() == "0") { return; }
    // only a moving / turning heli in the air (job 5449: pushing a vertical descent between the church spires shoved it
    // off the roof; parked / landing helis rely on the spot clearance clear49)
    let hs = Vec3::new(sim.vel.x, 0.0, sim.vel.z).length();
    if sim.grounded || (hs < 1.0 && sim.yaw_rate.abs() < 0.3) { return; }
    let fwd = sim.forward();
    let hub = sim.pos + Vec3::Y * HUB49;
    let r = sim.p.rotor_radius.max(4.0);
    let mut push = Vec3::ZERO;
    for k in 0..12 {
        let a = k as f32 * std::f32::consts::TAU / 12.0;
        let d = Vec3::new(a.cos(), 0.0, a.sin());
        if let Some(h) = ph.raycast(hub, d, r) { push -= d * (r - h.distance); }
    }
    let tl = sim.p.tail_rotor_center.z.abs().max(5.0);
    let mut tail = false;
    for h in [0.8f32, 1.7] {
        let o = sim.pos + Vec3::Y * h - fwd * 1.2;
        if let Some(hit) = ph.raycast(o, -fwd, tl - 1.2) { push += fwd * (tl - 1.2 - hit.distance); tail = true; }
    }
    let push = Vec3::new(push.x, 0.0, push.z);
    let len = push.length();
    if len < 1e-3 { return; }
    let n = push / len;
    sim.pos += n * len.min(6.0 * dt);
    let into = sim.vel.dot(n);
    if into < 0.0 { sim.vel -= n * into; sim.impact = sim.impact.max(-into); } // rotor / tail strike counts as a crash impact (heli48 damage)
    if tail { sim.yaw_rate = 0.0; }
    static LOG: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if LOG.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 60 == 0 { log::info!("heli49: rotor/tail contact at {:?}: push {len:.2} m (tail {tail})", sim.pos); }
}

/// heli49: first clear yaw of 8 (preferred first, then +-45, +-90 ...), or None if no yaw is clear.
/// STILWATER_HELI49_CLEAR=0 = old behaviour (no check).
fn clear_yaw49(ph: &sr_physics::PhysicsWorld, g: Vec3, hp: &HeliParams, pref: f32) -> Option<f32> {
    if std::env::var("STILWATER_HELI49_CLEAR").is_ok_and(|v| v.trim() == "0") { return Some(pref); }
    let mut why = Vec::new();
    for k in [0i32, 1, -1, 2, -2, 3, -3, 4] {
        let y = pref + k as f32 * std::f32::consts::FRAC_PI_4;
        match clear49(ph, g, y, hp) {
            None => {
                if k != 0 { log::info!("heli49: spot {g:?} yaw {:.0} -> {:.0} deg for clearance (blocked: {why:?})", pref.to_degrees(), y.to_degrees()); }
                return Some(y);
            }
            Some(w) => why.push(w),
        }
    }
    log::info!("heli49: spot {g:?} rejected - no clear yaw ({why:?})");
    None
}

/// heli47: retail heli mesh (body + rotor groups) + flight params, off the main thread.
fn load(name: &str) -> anyhow::Result<Loaded> {
    use crate::sr2_cars::{Sr2CarMat, Sr2CarModel, Sr2Wheel};
    use sr_formats::sr2_vehicle as sv;
    use sr_vehicle::Geometry;
    let inst = sr_formats::sr2_tables::Sr2Install::find_default().ok_or_else(|| anyhow::anyhow!("no SR2 install"))?;
    if PADS48.get().is_none() { let _ = PADS48.set(load_pads48(&inst)); } // heli48
    let x = inst.xtbl(&format!("{name}_veh")).map_err(|e| anyhow::anyhow!("{e}"))?;
    let params = x.records().first().and_then(HeliParams::from_record).ok_or_else(|| anyhow::anyhow!("{name}: no <Helicopter> block"))?;
    let v = sv::load_sr2_vehicle(name).map_err(|e| anyhow::anyhow!("{e}"))?;
    let vids = v.default_vids.clone().unwrap_or_default();
    let shown = |i: usize| v.default_vids.is_none() || v.part_visible(i, &vids);
    // rotor groups = kind-27 parts grouped by their top kind-27 ancestor
    let mut root_of: HashMap<usize, usize> = HashMap::new();
    for (i, p) in v.parts.iter().enumerate() {
        if p.kind != 27 || !shown(i) {
            continue;
        }
        let mut r = i;
        for _ in 0..16 {
            let par = v.parts[r].parent;
            if par >= 0 && v.parts.get(par as usize).is_some_and(|q| q.kind == 27) { r = par as usize } else { break }
        }
        root_of.insert(i, r);
    }
    let mut roots: Vec<usize> = root_of.values().copied().collect::<HashSet<_>>().into_iter().collect();
    roots.sort();
    let rotor_names: HashSet<String> = root_of.keys().map(|&i| v.parts[i].name.clone()).collect();
    let hidden: HashSet<String> = (0..v.parts.len()).filter(|&i| !shown(i)).map(|i| v.parts[i].name.clone()).collect();
    let body_lod = v.assemble(0, &|n: &str| !rotor_names.contains(n) && !hidden.contains(n));
    if body_lod.indices.is_empty() {
        anyhow::bail!("no triangles");
    }
    let ground = body_lod.vertices.iter().map(|x| x.pos[1]).fold(f32::MAX, f32::min);
    let main_pt = v.point("rotor_main").map(|p| p.pos);
    let draws = crate::sr2_assets::mesh_file(&format!("{name}.car_pc")).and_then(|d| crate::sr2_assets::car_draws(&d)).map(|x| x.1);
    let grey = format!("sr2grey_{name}");
    let mut mats: Vec<Sr2CarMat> = Vec::new();
    let mut mat_of: Vec<(u16, u16)> = Vec::new();
    let mut tex_keys: Vec<String> = Vec::new();
    let mut conv = |lod: &sv::Sr2Lod, shift: Vec3| -> Geometry {
        let mut g = Geometry::default();
        for x in &lod.vertices {
            g.positions.push([-x.pos[0] - shift.x, x.pos[1] - shift.y, x.pos[2] - shift.z]);
            g.normals.push([-x.normal[0], x.normal[1], x.normal[2]]);
            g.uvs.push(x.uv);
            g.uvs1.push(x.uv1);
        }
        for sm in &lod.submeshes {
            let d = draws.as_ref().and_then(|d| d.get(sm.material as usize));
            if d.is_some_and(|d| d.skip) {
                continue;
            }
            let mi = match mat_of.iter().find(|m| m.0 == sm.material) {
                Some(m) => m.1,
                None => {
                    let mut m = Sr2CarMat { diffuse: Some(grey.clone()), ..Default::default() };
                    if let Some(d) = d {
                        for k in [&d.diffuse, &d.normal, &d.spec].into_iter().flatten() {
                            if !tex_keys.contains(k) { tex_keys.push(k.clone()); }
                        }
                        m = Sr2CarMat { diffuse: d.diffuse.clone().or(m.diffuse), normal: d.normal.clone(), spec: d.spec.clone(), paint: d.paint, glass: d.glass, ..Default::default() };
                        if m.glass && d.diffuse.is_none() { m.diffuse = None; }
                    }
                    mats.push(m);
                    mat_of.push((sm.material, (mats.len() - 1) as u16));
                    (mats.len() - 1) as u16
                }
            };
            let first = g.indices.len() as u32;
            let (a, b) = (sm.first_index as usize, (sm.first_index + sm.index_count) as usize);
            for t in lod.indices[a.min(lod.indices.len())..b.min(lod.indices.len())].chunks_exact(3) {
                g.indices.extend_from_slice(&[t[0], t[2], t[1]]); // mirrored x flips the winding
            }
            g.draws.push((first, g.indices.len() as u32 - first, mi));
        }
        g
    };
    let body = conv(&body_lod, Vec3::new(0.0, ground, 0.0));
    let eng = |p: [f32; 3]| Vec3::new(-p[0], p[1] - ground, p[2]);
    // main rotor = the group nearest the retail 'rotor_main' point (else the highest)
    let main_root = roots
        .iter()
        .copied()
        .min_by(|&a, &b| {
            let d = |r: usize| { let w = v.part_world(r).1; main_pt.map_or(-w[1], |m| (w[0] - m[0]).powi(2) + (w[2] - m[2]).powi(2) + 0.1 * (w[1] - m[1]).powi(2)) };
            d(a).total_cmp(&d(b))
        });
    let mut wheels = Vec::new();
    let mut rotors = Vec::new();
    for &r in &roots {
        let names: HashSet<String> = root_of.iter().filter(|(_, rr)| **rr == r).map(|(&i, _)| v.parts[i].name.clone()).collect();
        let lod = v.assemble(0, &|n: &str| names.contains(n));
        if lod.indices.is_empty() {
            continue;
        }
        let c = v.part_world(r).1;
        let main = Some(r) == main_root;
        // spin axis: main = up; others = the thinner of x / z extent of the group (tail rotor x, pusher prop z)
        let axis = if main {
            Vec3::Y
        } else {
            // blades only (the hub is wider than the blade disc is thick); single-part groups use themselves
            let blades: HashSet<String> = names.iter().filter(|n| **n != v.parts[r].name).cloned().collect();
            let bl = if blades.is_empty() { lod.clone() } else { v.assemble(0, &|n: &str| blades.contains(n)) };
            let (lo, hi) = bl.bbox().unwrap_or(([0.0; 3], [0.0; 3]));
            if (hi[0] - lo[0]) <= (hi[2] - lo[2]) { Vec3::X } else { Vec3::Z }
        };
        let rad = lod.vertices.iter().map(|x| ((x.pos[0] - c[0]).powi(2) + (x.pos[2] - c[2]).powi(2)).sqrt()).fold(0.1f32, f32::max);
        let geometry = conv(&lod, Vec3::new(-c[0], c[1], c[2]));
        log::info!("heli47: {name} rotor group '{}' ({} parts, {} tris) pivot {:?} axis {axis:?} main {main} r {rad:.2}", v.parts[r].name, names.len(), lod.indices.len() / 3, eng(c));
        wheels.push(Sr2Wheel { center: eng(c), radius: 0.3, width: 0.3, steered: false, geometry });
        rotors.push(Rotor { axis, main });
    }
    let seat = v.point("driver").map(|p| eng(p.pos));
    let seats = seat.map(|s| vec![("driver".to_string(), s)]).unwrap_or_default();
    let mut textures = vec![crate::entities::Rgba { name: grey.clone(), w: 1, h: 1, rgba: vec![150, 150, 155, 255] }];
    let mut missing = 0;
    for k in &tex_keys {
        match crate::sr2_assets::rgba(k, &[name]) {
            Some((w, h, rgba)) => textures.push(crate::entities::Rgba { name: k.to_ascii_lowercase(), w, h, rgba }),
            None => missing += 1,
        }
    }
    if missing > 0 {
        let have: HashSet<String> = textures.iter().map(|t| t.name.clone()).collect();
        for m in &mut mats {
            for t in [&mut m.diffuse, &mut m.normal, &mut m.spec] {
                if t.as_ref().is_some_and(|n| !have.contains(&n.to_ascii_lowercase())) { *t = None; }
            }
            if m.diffuse.is_none() && !m.glass { m.diffuse = Some(grey.clone()); }
        }
    }
    log::info!("heli47: {name} REAL SR2 mesh: {} body verts, {} mats, {} rotor groups, textures {}/{}, ground {ground:.2}", body_lod.vertices.len(), mats.len(), wheels.len(), tex_keys.len() - missing, tex_keys.len());
    let model = Sr2CarModel { name: name.to_string(), body, mats, wheels, seats, textures, mass: Some(params.mass), ..Default::default() };
    let (car, tex) = crate::sr2_cars::build_car(name, model);
    // engine sound: _veh <Foley><Engine> (HELI_STANDARD01 ...) -> <engine>.xwb in audio.vpp_pc
    let foley = x.records().first().and_then(|r| r.get("Foley/Engine").map(str::to_string)).unwrap_or_default();
    let audio = if foley.is_empty() { Vec::new() } else { inst.read(&format!("{foley}.xwb")).map(|b| parse_xwb47(&b)).unwrap_or_default() };
    log::info!("heli47: {name} engine foley {foley}: {} PCM waves {:?}", audio.len(), audio.iter().map(|c| (c.rate, c.pcm.len() / 2, c.loop_start, c.loop_end)).collect::<Vec<_>>());
    // heli47 phase 3 probe: rotor blur texture of the retail rotor effect (heli_<x>_m_rotor.effect_pc -> heli_rotor.tga)
    if std::env::var("STILWATER_HELI47_BLURPROBE").is_ok_and(|v| v.trim() == "1") {
        match crate::sr2_assets::rgba("heli_rotor.tga", &["heli_rotor_main", &format!("{name}_m_rotor")]) {
            Some((w, h, px)) => {
                let a: f32 = px.chunks_exact(4).map(|p| p[3] as f32).sum::<f32>() / (px.len() / 4).max(1) as f32;
                log::info!("heli47: blur texture heli_rotor.tga {w}x{h} mean alpha {a:.0}");
                let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../out/heli47/heli_rotor_tex.ppm");
                let mut b = format!("P6\n{w} {h}\n255\n").into_bytes();
                for p in px.chunks_exact(4) { let k = p[3] as u32; b.extend([(p[0] as u32 * k / 255) as u8, (p[1] as u32 * k / 255) as u8, (p[2] as u32 * k / 255) as u8]); }
                let _ = std::fs::write(out, b);
            }
            None => log::info!("heli47: blur texture heli_rotor.tga NOT found"),
        }
    }
    let layers = inst.read(&format!("{foley}.engine_foley")).map(|b| parse_engine_foley(&String::from_utf8_lossy(&b))).unwrap_or_default();
    log::info!("heli47: {foley}.engine_foley: {} layers, {:?} points", layers.len(), layers.iter().map(|l| l.len()).collect::<Vec<_>>());
    Ok(Loaded { params, data: crate::drive::CarData::new_sr2(car, Default::default(), tex), rotors, seat, audio, layers })
}

// heli51: SR1 retail weapon numbers for the police heli crew (SR1 notoriety rules give the heli M16).
#[cfg(test)]
mod heli51_tests {
    #[test]
    #[ignore]
    fn heli51_weapons_dump() {
        let tables = sr_tables::TableSet::open_default().expect("packfiles");
        let w = sr_gameplay::Weapon::load_all(&tables).expect("weapons.xtbl");
        let mut s = String::new();
        for x in &w {
            s += &format!("{} class {} refire {} npc_refire {:?} dmg npc {} player {} min {:?}/{:?} dist {:?}/{:?} ai_range {} range {} cone {} npc_spread {:?}\n",
                x.name, x.class_name, x.refire_ms, x.npc_refire_ms, x.damage_max_npc, x.damage_max_player, x.damage_min_npc, x.damage_min_player, x.damage_max_dist_m, x.damage_min_dist_m, x.ai_range_max_m, x.range_max_m, x.fire_cone_angle_deg, x.npc_spread);
        }
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s51/heli51_weapons.txt");
        std::fs::write(&out, &s).unwrap();
        eprintln!("heli51: {} weapons -> {}", w.len(), out.display());
    }
}
