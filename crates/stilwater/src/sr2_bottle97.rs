// SPDX-License-Identifier: Apache-2.0
//! bottle97 (session 97): generic retail cutscene effect playback (<Shot><CSEffects><CSEffect>), first user TSSP02-01 shot 8
//! ctscn_tssp02-01 = the bottle the player smashes on BH1's head (USER s96: "doesn't have any effects for the bottle breaking").
//! Child module of sr2_cutscene (#[path]) so it can use the scene -> world mapping of the camera. STILWATER_BOTTLE97 (default ON,
//! =0 old: cutscene effects ignored). Knobs: STILWATER_BOTTLE97_RATE (particle count multiplier, default 1),
//! STILWATER_BOTTLE97_MESH=0 (no broken-bottle mesh object), STILWATER_BOTTLE97_LOG=1 (per-frame log).
//!
//! RETAIL (VERIFIED from bytes, bottle96 decode + header check on 6 effect_pc files, bottle97_parse test):
//! - '71BW' v14 header: +0x18 bitmap count, +0x1c bitmap name-offset table; +0x20 mesh-object count, +0x24 offset;
//!   +0x28 emitter count, +0x2c offset (records start at offset + 4); emitter stride 0xC0: kind u32, bitmap block u32 @+0x18
//!   (block = [hash, bitmap index]), 20 floats @+0x38, 5 tracks (count, offset) @+0x88: 0 pos (t,x,y,z) 1 quat 2 RATE (t,v)
//!   3 / 4 scalars (t,v). Mesh object @+4: (count, offset) pos keys (t,x,y,z) @+0x8, quat keys (t,x,y,z,w) @+0x10, @+0x18 scalar,
//!   @+0x20 (t,v) 'visibility' (GUESSED meaning: TSSP02-01 (0,0)(6.828,0)(6.894,0.92)).
//! - TSSP02-01 only lists the effect in shot 8 (EntireCutscene True, Position/Orient 0); all 8 emitters burst 6.70-6.80 s.
//! GUESSED (marked): time base = start of the shot that lists the CSEffect (bottle96 evidence: object start == BTLB2 shot-8 pos,
//! smash at the end of shot 8, BTLB2 hidden from shot 9); EntireCutscene = keeps running after its shot; rate = particles per
//! second (glass_shoot / melee_blood give 2-7 particles per burst with that reading); f[0] = card size m, f[5] = life s,
//! track 3 = speed m/s; direction = random sphere biased up (track 4 / orient not decoded); drag / gravity / colours / fades;
//! floor = last key height of the effect's mesh object. Broken bottle: the effect mesh geometry (g_effect_pc) is NOT decoded,
//! so the cutscene's own bottle character (CS_BottleWithCap) in its retail 'broken' variant rides the mesh-object track.

use glam::{Mat4, Quat, Vec3};
use std::cell::RefCell;
use std::collections::HashMap;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| { let on = std::env::var("STILWATER_BOTTLE97").map_or(true, |v| v.trim() != "0"); log::info!("bottle97: STILWATER_BOTTLE97 {}", if on { "ON" } else { "OFF" }); on })
}
/// fx98 (session 98): STILWATER_FX98 (default ON, =0 = bottle97 behaviour): every mesh object of an effect (retail record
/// 0x30 B), every mesh def's geometry decoded from g_effect_pc, effects attached to a character tag (<Character> +
/// <CharacterTagName>, e.g. muzz_handgun on CGUN2 $prop-muzzle), <ShotStartFrame>/<ShotEndFrame> window.
pub(crate) fn fx98_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| { let on = on() && std::env::var("STILWATER_FX98").map_or(true, |v| v.trim() != "0"); log::info!("fx98: STILWATER_FX98 {}", if on { "ON" } else { "OFF" }); on })
}
/// fx98c (session 98): STILWATER_FX98C (default ON, =0 = fx98b): effect light-helper meshes (glare_glow_* quads, shd_whiteopaque
/// cones) are not drawn as opaque meshes (glare -> additive glow card, cone -> not drawn).
pub(crate) fn fx98c_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| { let on = fx98_on() && std::env::var("STILWATER_FX98C").map_or(true, |v| v.trim() != "0"); log::info!("fx98c: STILWATER_FX98C {}", if on { "ON" } else { "OFF" }); on })
}
fn mesh_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(mesh_on_raw146); } mesh_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn mesh_on_raw146() -> bool { std::env::var("STILWATER_BOTTLE97_MESH").map_or(true, |v| v.trim() != "0") }
fn rate_k() -> f32 { if crate::envc146::on() { static C146: std::sync::OnceLock<f32> = std::sync::OnceLock::new(); return *C146.get_or_init(rate_k_raw146); } rate_k_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn rate_k_raw146() -> f32 { std::env::var("STILWATER_BOTTLE97_RATE").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(1.0f32).clamp(0.0, 50.0) }
fn log_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(log_on_raw146); } log_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn log_on_raw146() -> bool { std::env::var("STILWATER_BOTTLE97_LOG").is_ok_and(|v| v.trim() == "1") }

/// One retail <CSEffect> of a shot.
#[derive(Clone, Debug, Default)]
pub(crate) struct CsFx {
    pub shot: usize,
    pub name: String,
    pub entire: bool,
    pub pos: Vec3,
    /// Orient X/Y/Z degrees (GUESSED Euler order YXZ; all retail TSSP02-01 values are 0)
    pub orient: Vec3,
    /// fx98: <Character> / <CharacterTagName> attach + <ShotStartFrame> / <ShotEndFrame> (frames at 30 fps in the shot)
    pub chr: String,
    pub tag: String,
    pub f0: f32,
    pub f1: f32,
}

/// parse_def hook: the shot's <CSEffects>.
pub(crate) fn parse97(s: &sr_formats::sr2_tables::XElem, shot: usize, out: &mut Vec<CsFx>) {
    if !on() { return; }
    let Some(ef) = s.child("CSEffects") else { return };
    for e in ef.children_named("CSEffect") {
        let Some(name) = e.get("Name").map(|v| v.trim().to_string()).filter(|v| !v.is_empty()) else { continue };
        let v = |p: &str| Vec3::new(e.f32(&format!("{p}/X")).unwrap_or(0.0), e.f32(&format!("{p}/Y")).unwrap_or(0.0), e.f32(&format!("{p}/Z")).unwrap_or(0.0));
        let gs = |k: &str| e.get(k).map(|x| x.trim().to_string()).unwrap_or_default();
        let (chr, tag, f0, f1) = if fx98_on() { (gs("Character"), gs("CharacterTagName"), e.f32("ShotStartFrame").unwrap_or(0.0), e.f32("ShotEndFrame").unwrap_or(0.0)) } else { Default::default() }; // fx98
        out.push(CsFx { shot, name, entire: e.bool("EntireCutscene").unwrap_or(false), pos: v("Position"), orient: v("Orient"), chr, tag, f0, f1 });
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Em97 { pub kind: u32, pub bmp: usize, pub f: [f32; 20], pub pos: Vec3, pub rate: Vec<(f32, f32)>, pub speed: f32, pub spread: f32 }
#[derive(Clone, Debug, Default)]
pub(crate) struct Obj97 { pub pos: Vec<(f32, Vec3)>, pub rot: Vec<(f32, Quat)>, pub vis: Vec<(f32, f32)>, pub def: usize }
#[derive(Clone, Debug, Default)]
pub(crate) struct Effect97 { pub bitmaps: Vec<String>, pub ems: Vec<Em97>, pub objs: Vec<Obj97> }

/// Parse a retail .effect_pc (see the module doc for the layout).
pub(crate) fn parse_effect(d: &[u8]) -> Option<Effect97> {
    if d.get(0..4)? != b"71BW" { return None; }
    let u = |o: usize| d.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let f = |o: usize| u(o).map(f32::from_bits).filter(|x| x.is_finite());
    let cstr = |o: usize| -> Option<String> { let e = d.get(o..)?.iter().position(|&b| b == 0)?; Some(String::from_utf8_lossy(&d[o..o + e]).into_owned()) };
    let mut fx = Effect97::default();
    let (nb, tb) = (u(0x18)? as usize, u(0x1c)? as usize);
    if nb < 256 { fx.bitmaps = (0..nb).filter_map(|i| cstr(u(tb + 4 * i)? as usize)).collect(); }
    let trk = |b: usize, k: usize| -> (usize, usize) { (u(b + 8 * k).unwrap_or(0) as usize, u(b + 8 * k + 4).unwrap_or(0) as usize) };
    let (ne, eo) = (u(0x28)? as usize, u(0x2c)? as usize + 4);
    for e in 0..ne.min(256) {
        let b = eo + e * 0xC0;
        if b + 0xC0 > d.len() { break; }
        let mut em = Em97 { kind: u(b)?, bmp: u(b + 0x18).and_then(|bb| u(bb as usize + 4)).unwrap_or(0) as usize, ..Default::default() };
        for i in 0..20 { em.f[i] = f(b + 0x38 + 4 * i).unwrap_or(0.0); }
        let (n0, o0) = trk(b + 0x88, 0);
        if n0 >= 1 { em.pos = Vec3::new(f(o0 + 4).unwrap_or(0.0), f(o0 + 8).unwrap_or(0.0), f(o0 + 12).unwrap_or(0.0)); }
        let (n2, o2) = trk(b + 0x88, 2);
        if n2 <= 256 { em.rate = (0..n2).filter_map(|i| Some((f(o2 + 8 * i)?, f(o2 + 8 * i + 4)?))).collect(); }
        let (n3, o3) = trk(b + 0x88, 3);
        if n3 >= 1 { em.speed = f(o3 + 4).unwrap_or(0.0); }
        let (n4, o4) = trk(b + 0x88, 4);
        if n4 >= 1 { em.spread = f(o4 + 4).unwrap_or(0.0); }
        fx.ems.push(em);
    }
    // mesh objects: bottle97 = first object only; fx98: records of 0x30 B from +0x24 (VERIFIED: 0x4c + n * 0x30 = first key
    // block for ro11-01_glassbreak (20) and tsse04-02_glass (32)): +0 flag, +4/+8 -1, (count, offset) pos @+0xc, quat @+0x14,
    // scalar @+0x1c, vis @+0x24, mesh def offset @+0x2c (defs are shared between objects).
    let nobj = if fx98_on() { (u(0x20)? as usize).min(256) } else { u(0x20)?.min(1) as usize };
    for oi in 0..nobj {
        let b = u(0x24)? as usize + 4 + oi * 0x30;
        let (np, op) = trk(b + 8, 0);
        let (nq, oq) = trk(b + 0x10, 0);
        let (nv, ov) = trk(b + 0x20, 0);
        if np < 4096 && nq < 4096 && nv < 4096 {
            let o = Obj97 {
                pos: (0..np).filter_map(|i| Some((f(op + 16 * i)?, Vec3::new(f(op + 16 * i + 4)?, f(op + 16 * i + 8)?, f(op + 16 * i + 12)?)))).collect(),
                rot: (0..nq).filter_map(|i| Some((f(oq + 20 * i)?, Quat::from_xyzw(f(oq + 20 * i + 4)?, f(oq + 20 * i + 8)?, f(oq + 20 * i + 12)?, f(oq + 20 * i + 16)?).normalize()))).collect(),
                vis: (0..nv).filter_map(|i| Some((f(ov + 8 * i)?, f(ov + 8 * i + 4)?))).collect(),
                def: u(b + 0x28).unwrap_or(0) as usize,
            };
            fx.objs.push(o);
        }
    }
    Some(fx)
}

fn key_at<T: Copy>(k: &[(f32, T)], t: f32, lerp: impl Fn(T, T, f32) -> T) -> Option<T> {
    let first = k.first()?;
    if t <= first.0 { return Some(first.1); }
    for w in k.windows(2) {
        if t <= w[1].0 { let s = if w[1].0 > w[0].0 { (t - w[0].0) / (w[1].0 - w[0].0) } else { 1.0 }; return Some(lerp(w[0].1, w[1].1, s)); }
    }
    k.last().map(|x| x.1)
}

/// spawn times of a rate track (particles per second, piecewise linear; GUESSED unit)
fn spawns(rate: &[(f32, f32)], mult: f32) -> Vec<f32> {
    let mut out = Vec::new();
    let (mut c, mut next) = (0.0f32, 0.5f32);
    for w in rate.windows(2) {
        let ((t0, r0), (t1, r1)) = (w[0], w[1]);
        let dt = t1 - t0;
        if dt <= 0.0 { continue; }
        for i in 0..16 {
            let (a, b) = (t0 + dt * i as f32 / 16.0, t0 + dt * (i + 1) as f32 / 16.0);
            let ra = r0 + (r1 - r0) * (i as f32 / 16.0);
            let rb = r0 + (r1 - r0) * ((i + 1) as f32 / 16.0);
            let inc = (ra + rb).max(0.0) * 0.5 * (b - a) * mult;
            while inc > 0.0 && c + inc >= next && out.len() < 600 { out.push(a + (next - c) / inc * (b - a)); next += 1.0; }
            c += inc;
        }
    }
    out
}

fn h01(a: u32, b: u32, c: u32) -> f32 {
    let mut x = a.wrapping_mul(0x9E37_79B1) ^ b.wrapping_mul(0x85EB_CA77) ^ c.wrapping_mul(0xC2B2_AE3D) ^ 0x2545_F491;
    x ^= x >> 15; x = x.wrapping_mul(0x2C1B_3C6D); x ^= x >> 12; x = x.wrapping_mul(0x297A_2D39); x ^= x >> 15;
    (x % 100_000) as f32 / 100_000.0
}

#[derive(Default)]
struct St {
    effects: HashMap<String, Option<Effect97>>,
    tex: HashMap<String, Option<String>>,
    cards: Vec<sr_render::ParticleCard>,
    stamp: Option<std::time::Instant>,
    obj: Option<(Mat4, usize)>,
    mesh_tried: bool,
    objs98: Vec<(Mat4, String, usize)>,
    meshes98: std::collections::HashSet<String>,
    tags98: HashMap<usize, (f32, Vec<(String, Mat4)>)>,
    warned98: std::collections::HashSet<String>,
    /// fx98c: light-helper mesh defs (key fx98:<stem>:<def>) -> (1 glare quad / 2 light cone, half extent m)
    lights98: HashMap<String, (u8, f32)>,
    log_t: f32,
}
thread_local! { static ST: RefCell<St> = RefCell::new(St::default()); }

/// sr2_marker66 frame hook: this frame's cutscene effect cards (empty when no cutscene effect is live).
pub(crate) fn cards97() -> Vec<sr_render::ParticleCard> {
    if !on() { return Vec::new(); }
    ST.with(|s| { let s = s.borrow(); if s.stamp.is_some_and(|t| t.elapsed().as_secs_f32() < 0.3) { s.cards.clone() } else { Vec::new() } })
}

fn load_effect(name: &str) -> Option<Effect97> {
    let lo = name.to_ascii_lowercase();
    let mut stems = vec![lo.clone()];
    // effects.xtbl Name -> VFX file stem (ctscn_tssp02-01 -> ctscn_tssp02-01.EFFECTX)
    if let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() && let Ok(x) = inst.xtbl("effects") {
        x.root.walk(&mut |e, _| {
            if e.get("Name").is_some_and(|n| n.trim().eq_ignore_ascii_case(name)) && let Some(v) = e.str("VFX") {
                let n = v.rsplit(['\\', '/']).next().unwrap_or(v);
                let s = n.rsplit_once('.').map_or(n, |(a, _)| a).to_ascii_lowercase();
                if !stems.contains(&s) { stems.push(s); }
            }
        });
    }
    for s in &stems {
        if let Some(d) = crate::sr2_assets::mesh_file(&format!("{s}.effect_pc")) {
            let fx = parse_effect(&d);
            match &fx {
                Some(e) => log::info!("bottle97: effect {name} = {s}.effect_pc {} bytes: bitmaps {:?}, {} emitters {:?}, {} mesh objects {:?}", d.len(), e.bitmaps, e.ems.len(),
                    e.ems.iter().map(|m| format!("{:x} bmp{} size {:.3} life {:.2} pos {:.2?} rate {:?} speed {:.2} spread {:.1}", m.kind, m.bmp, m.f[0], m.f[5], m.pos, m.rate, m.speed, m.spread)).collect::<Vec<_>>(),
                    e.objs.len(), e.objs.iter().map(|o| format!("{} pos keys {:?}..{:?} vis {:?}", o.pos.len(), o.pos.first(), o.pos.last(), o.vis)).collect::<Vec<_>>()),
                None => log::warn!("bottle97: effect {name}: {s}.effect_pc not parsed"),
            }
            return fx;
        }
    }
    log::warn!("bottle97: effect {name}: no effect_pc ({stems:?})");
    None
}

/// bottle97: the effect's mesh object geometry: <stem>.g_effect_pc = V vertices (stride 32: pos f32x3 @0, normal u8x4 @12,
/// uv i16x2/1024 @24) then I u16 strip indices (VERIFIED for ctscn_tssp02-01: 696 * 32 + 1618 * 2 = 25508 = file size, both
/// counts stored in the effect_pc mesh def @0xdd4 / @0xdfc). Counts are found by that size rule (GUESSED generic), one material
/// = the mesh def's first bitmap (liquorbottle_gl.tga; the label / spec maps are not applied).
fn load_mesh97(stem: &str) -> Option<crate::sr2_peds::CpuBody> {
    use sr_formats::sr2_charmesh::{Sr2CharLod, Sr2CharMesh, Sr2CharSubmesh, Sr2CharVertex};
    let cpu = crate::sr2_assets::mesh_file(&format!("{stem}.effect_pc"))?;
    let g = crate::sr2_assets::mesh_file(&format!("{stem}.g_effect_pc"))?;
    let u = |o: usize| cpu.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let (ne, eo) = (u(0x28)? as usize, u(0x2c)? as usize);
    let end = if ne > 0 { eo } else { cpu.len() };
    let mut vc = None;
    let mut o = u(0x24)? as usize;
    while o + 4 <= end.min(cpu.len()) {
        let v = u(o)? as usize;
        if v >= 3 && v * 32 < g.len() && (g.len() - v * 32) % 2 == 0 {
            let ic = (g.len() - v * 32) / 2;
            if ic >= 3 && (o.saturating_sub(64)..(o + 64).min(end)).step_by(4).any(|k| u(k) == Some(ic as u32)) { vc = Some((v, ic)); break; }
        }
        o += 4;
    }
    let Some((v, ic)) = vc else { log::warn!("bottle97: {stem}.g_effect_pc ({} bytes): vertex / index counts not found", g.len()); return None };
    let f = |o: usize| f32::from_le_bytes([g[o], g[o + 1], g[o + 2], g[o + 3]]);
    let i16v = |o: usize| i16::from_le_bytes([g[o], g[o + 1]]) as f32 / 1024.0;
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    let verts: Vec<Sr2CharVertex> = (0..v).map(|i| {
        let b = i * 32;
        let pos = [f(b), f(b + 4), f(b + 8)];
        for k in 0..3 { lo[k] = lo[k].min(pos[k]); hi[k] = hi[k].max(pos[k]); }
        let n = Vec3::new(g[b + 12] as f32 / 127.5 - 1.0, g[b + 13] as f32 / 127.5 - 1.0, g[b + 14] as f32 / 127.5 - 1.0).normalize_or(Vec3::Y);
        let uv = [i16v(b + 24), i16v(b + 26)];
        Sr2CharVertex { pos, normal: n.into(), uv, uv1: uv, uv2: [-8.0, -8.0], uv3: [-8.0, -8.0], weights: [1.0, 0.0, 0.0, 0.0], joints: [0; 4] }
    }).collect();
    let ix: Vec<u16> = (0..ic).map(|i| u16::from_le_bytes([g[v * 32 + 2 * i], g[v * 32 + 2 * i + 1]])).collect();
    if ix.iter().any(|&x| x != 0xFFFF && x as usize >= v) { log::warn!("bottle97: {stem}.g_effect_pc index out of range ({v} verts)"); return None; }
    // strip -> list (0xFFFF restart, degenerates dropped)
    let mut tris: Vec<u32> = Vec::new();
    let mut run: Vec<u16> = Vec::new();
    let mut flush = |run: &mut Vec<u16>, tris: &mut Vec<u32>| {
        for k in 2..run.len() {
            let (a, b, c) = (run[k - 2], run[k - 1], run[k]);
            if a == b || b == c || a == c { continue; }
            if k % 2 == 0 { tris.extend([a as u32, b as u32, c as u32]); } else { tris.extend([b as u32, a as u32, c as u32]); }
        }
        run.clear();
    };
    for &x in &ix { if x == 0xFFFF { flush(&mut run, &mut tris); } else { run.push(x); } }
    flush(&mut run, &mut tris);
    let n = tris.len() as u32;
    let mesh = Sr2CharMesh { texture_names: Vec::new(), bones: vec![0], aabb: (lo, hi), lod_count_declared: 1,
        lods: vec![Sr2CharLod { vertices: verts, indices: tris, submeshes: vec![Sr2CharSubmesh { vid: 0, vids: Vec::new(), material: 0, alt_materials: Vec::new(), first_index: 0, index_count: n, strip_first: 0, strip_count: ic as u32 }], vertex_format: 0, stride: 32 }],
        ..Default::default() };
    let texs: Vec<String> = { let mut t = Vec::new(); let mut cur = Vec::new(); for &b in cpu.iter() { if (0x20..0x7f).contains(&b) { cur.push(b); continue; } if cur.len() >= 5 { let s = String::from_utf8_lossy(&cur).to_ascii_lowercase(); if s.ends_with(".tga") && !s.starts_with("missing") && !t.contains(&s) { t.push(s); } } cur.clear(); } t };
    let diffuse = texs.iter().find(|t| !t.contains("shard") && !t.starts_with("ds_") && !t.starts_with("smk") && !t.ends_with("_sp.tga")).cloned();
    let draw = crate::sr2_assets::Sr2Draw { shader_name: "bb-standard", colour: [1.0; 4], tint: [1.0; 3], diffuse: diffuse.as_deref().map(crate::sr2_assets::key), glass: std::env::var("STILWATER_BOTTLE97_GLASS").map_or(true, |v| v.trim() != "0"), ..Default::default() }; // GUESSED: glass shade (retail shader of the mesh not decoded)
    let draws = vec![draw];
    let textures = crate::sr2_assets::textures_for(&draws, &[stem]);
    let lods = crate::sr2_peds::mesh_to_lods51(&mesh, &|_| true, &draws, &HashMap::new());
    log::info!("bottle97: effect mesh {stem}: {v} verts, {ic} strip indices -> {} tris, bounds {lo:.3?}..{hi:.3?}, diffuse {diffuse:?} ({} textures loaded), {} parts", n / 3, textures.len(), lods.first().map_or(0, |l| l.len()));
    if lods.first().is_none_or(|l| l.is_empty()) { return None; }
    Some(crate::sr2_peds::CpuBody { name: format!("bottle97:{stem}"), lods, textures, weight: 1.0, female: None, cats: Vec::new(), role: None })
}


/// fx98: one geometry block of an effect's g_effect_pc, in file order. RETAIL layout (VERIFIED on tssp02-01, br02-02_glass,
/// ro11-01_glassbreak, tsse04-02_glass: the walk ends at the file size): each mesh def in effect_pc lists its LODs as
/// (0x10000, index count, -1, -1, 0, fmt, vertex count); fmt = stride << 16 | uv pairs << 8 | flags (4 = normal + tangent,
/// 2 = normal, 0 = none); the geometry is LOD by LOD: vertices, pad 16, u16 strip indices, pad 16 (some LOD0 blocks start 16 B
/// later - found by validating positions + index range).
#[derive(Clone, Copy, Debug)]
struct Lod98 { o: usize, ic: usize, fmt: u32, vc: usize, vs: usize, is: usize }

fn walk98(cpu: &[u8], g: &[u8]) -> Vec<Lod98> {
    let u = |o: usize| cpu.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let mut l = Vec::new();
    let mut o = 0;
    while o + 28 <= cpu.len() {
        if u(o) == Some(0x10000) && u(o + 8) == Some(!0) && u(o + 12) == Some(!0) && u(o + 16) == Some(0) {
            let (ic, fmt, vc) = (u(o + 4).unwrap_or(0) as usize, u(o + 20).unwrap_or(0), u(o + 24).unwrap_or(0) as usize);
            if (8..64).contains(&((fmt >> 16) as usize)) && (3..70000).contains(&vc) && (3..400_000).contains(&ic) { l.push((o, ic, fmt, vc)); }
        }
        o += 4;
    }
    let chk = |vs: usize, ic: usize, st: usize, vc: usize| -> Option<usize> {
        if vs + vc * st > g.len() { return None; }
        let f = |o: usize| f32::from_le_bytes([g[o], g[o + 1], g[o + 2], g[o + 3]]);
        if (0..vc).any(|k| (0..3).any(|c| { let x = f(vs + k * st + 4 * c); !x.is_finite() || x.abs() > 200.0 })) { return None; }
        let is = (vs + vc * st + 15) & !15;
        if is + 2 * ic > g.len() { return None; }
        let ix = |k: usize| u16::from_le_bytes([g[is + 2 * k], g[is + 2 * k + 1]]) as usize;
        let mut mx = 0;
        for k in 0..ic { let x = ix(k); if x == 0xFFFF { continue; } if x >= vc { return None; } mx = mx.max(x); }
        (mx + 1 == vc).then_some(is + 2 * ic)
    };
    let mut out = Vec::new();
    let mut p = 0usize;
    for (o, ic, fmt, vc) in l {
        p = (p + 15) & !15;
        let st = (fmt >> 16) as usize;
        let Some((vs, e)) = (0..256).map(|k| p + 16 * k).find_map(|vs| chk(vs, ic, st, vc).map(|e| (vs, e))) else { log::warn!("fx98: g_effect_pc walk lost at lod @{o:#x} ({vc} verts, {ic} idx)"); break };
        out.push(Lod98 { o, ic, fmt, vc, vs, is: (vs + vc * st + 15) & !15 });
        p = e;
    }
    out
}

/// fx98: build one rigid body from a Lod98 (uv0 after pos + normal/tangent per fmt flags; GUESSED from the 4 formats seen).
fn body98(stem: &str, g: &[u8], l: &Lod98, diffuse: Option<String>, glass: bool) -> Option<crate::sr2_peds::CpuBody> {
    use sr_formats::sr2_charmesh::{Sr2CharLod, Sr2CharMesh, Sr2CharSubmesh, Sr2CharVertex};
    let (st, fl) = ((l.fmt >> 16) as usize, l.fmt & 0xff);
    let uvo = 12 + if fl & 4 != 0 { 8 } else if fl & 2 != 0 { 4 } else { 0 };
    let f = |o: usize| f32::from_le_bytes([g[o], g[o + 1], g[o + 2], g[o + 3]]);
    let i16v = |o: usize| i16::from_le_bytes([g[o], g[o + 1]]) as f32 / 1024.0;
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    let verts: Vec<Sr2CharVertex> = (0..l.vc).map(|i| {
        let b = l.vs + i * st;
        let pos = [f(b), f(b + 4), f(b + 8)];
        for k in 0..3 { lo[k] = lo[k].min(pos[k]); hi[k] = hi[k].max(pos[k]); }
        let n = if fl >= 2 { Vec3::new(g[b + 12] as f32 / 127.5 - 1.0, g[b + 13] as f32 / 127.5 - 1.0, g[b + 14] as f32 / 127.5 - 1.0).normalize_or(Vec3::Y) } else { Vec3::Y };
        let uv = if uvo + 4 <= st { [i16v(b + uvo), i16v(b + uvo + 2)] } else { [0.0, 0.0] };
        Sr2CharVertex { pos, normal: n.into(), uv, uv1: uv, uv2: [-8.0, -8.0], uv3: [-8.0, -8.0], weights: [1.0, 0.0, 0.0, 0.0], joints: [0; 4] }
    }).collect();
    let ix: Vec<u16> = (0..l.ic).map(|k| u16::from_le_bytes([g[l.is + 2 * k], g[l.is + 2 * k + 1]])).collect();
    let mut tris: Vec<u32> = Vec::new();
    let mut run: Vec<u16> = Vec::new();
    let flush = |run: &mut Vec<u16>, tris: &mut Vec<u32>| {
        for k in 2..run.len() {
            let (a, b, c) = (run[k - 2], run[k - 1], run[k]);
            if a == b || b == c || a == c { continue; }
            if k % 2 == 0 { tris.extend([a as u32, b as u32, c as u32]); } else { tris.extend([b as u32, a as u32, c as u32]); }
        }
        run.clear();
    };
    for &x in &ix { if x == 0xFFFF { flush(&mut run, &mut tris); } else { run.push(x); } }
    flush(&mut run, &mut tris);
    let n = tris.len() as u32;
    if n == 0 { return None; }
    let mesh = Sr2CharMesh { texture_names: Vec::new(), bones: vec![0], aabb: (lo, hi), lod_count_declared: 1,
        lods: vec![Sr2CharLod { vertices: verts, indices: tris, submeshes: vec![Sr2CharSubmesh { vid: 0, vids: Vec::new(), material: 0, alt_materials: Vec::new(), first_index: 0, index_count: n, strip_first: 0, strip_count: l.ic as u32 }], vertex_format: 0, stride: st as u16 }],
        ..Default::default() };
    let draw = crate::sr2_assets::Sr2Draw { shader_name: "bb-standard", colour: [1.0; 4], tint: [1.0; 3], diffuse: diffuse.as_deref().map(crate::sr2_assets::key), glass, ..Default::default() };
    let draws = vec![draw];
    let textures = crate::sr2_assets::textures_for(&draws, &[stem]);
    let lods = crate::sr2_peds::mesh_to_lods51(&mesh, &|_| true, &draws, &HashMap::new());
    log::info!("fx98: effect mesh {stem} def @{:#x}: {} verts fmt {:#x}, {} strip idx -> {} tris, bounds {lo:.3?}..{hi:.3?}, diffuse {diffuse:?} ({} tex)", l.o, l.vc, l.fmt, l.ic, n / 3, textures.len());
    if lods.first().is_none_or(|l| l.is_empty()) { return None; }
    Some(crate::sr2_peds::CpuBody { name: format!("fx98:{stem}:{:x}", l.o), lods, textures, weight: 1.0, female: None, cats: Vec::new(), role: None })
}

/// fx98: every mesh def used by the effect's objects -> (def offset, body). LOD0 = the first LOD after the def offset.
fn load_meshes98(stem: &str, e: &Effect97) -> Vec<(usize, Option<crate::sr2_peds::CpuBody>, u8, f32)> {
    let (Some(cpu), Some(g)) = (crate::sr2_assets::mesh_file(&format!("{stem}.effect_pc")), crate::sr2_assets::mesh_file(&format!("{stem}.g_effect_pc"))) else { return Vec::new() };
    let lods = walk98(&cpu, &g);
    let mut defs: Vec<usize> = e.objs.iter().map(|o| o.def).filter(|&d| d > 0 && d < cpu.len()).collect();
    defs.sort(); defs.dedup();
    log::info!("fx98: {stem}: {} objects, {} mesh defs, {} geometry blocks ({} bytes walked of {})", e.objs.len(), defs.len(), lods.len(), lods.last().map_or(0, |l| l.is + 2 * l.ic), g.len());
    let mut out = Vec::new();
    for (k, &d) in defs.iter().enumerate() {
        let next = defs.get(k + 1).copied().unwrap_or(usize::MAX);
        let Some(l) = lods.iter().find(|l| l.o > d && l.o < next) else { log::warn!("fx98: {stem} def @{d:#x}: no geometry"); continue };
        // the def's texture names (GUESSED diffuse = first name that is not a spec / normal / reflection / missing map)
        let mut names = Vec::new();
        let mut cur = Vec::new();
        for &b in &cpu[d..l.o] { if (0x20..0x7f).contains(&b) { cur.push(b); continue; } if cur.len() >= 5 { let s = String::from_utf8_lossy(&cur).to_ascii_lowercase(); if s.ends_with(".tga") { names.push(s); } } cur.clear(); }
        let diffuse = names.iter().find(|t| !t.starts_with("missing") && !t.contains("flat-normal") && !t.contains("_sp.") && !t.ends_with("_n.tga") && !t.starts_with("ref")).cloned();
        let glass = stem.contains("glass") || stem.contains("tssp02-01") || names.iter().any(|t| t.contains("glass") || t.contains("bottle")); // GUESSED glass shade
        // fx98c: light helpers are not solid geometry: glare_glow_* = flat glow quad, shd_whiteopaque = volumetric light cone
        // (RO10-02: 0.75 m x 4.45 m cone + 0.28 / 0.87 m quads drawn as a big flat grey disc + bar mid-scene). Kind by retail
        // texture name (GUESSED meaning; retail shader / blend of effect meshes not decoded).
        let dl = diffuse.clone().unwrap_or_default();
        let kind = if !fx98c_on() { 0 } else if dl.starts_with("glare_glow") { 1u8 } else if dl.starts_with("shd_whiteopaque") { 2 } else { 0 };
        if kind != 0 {
            let st = (l.fmt >> 16) as usize;
            let f = |o: usize| f32::from_le_bytes([g[o], g[o + 1], g[o + 2], g[o + 3]]);
            let h = (0..l.vc).map(|k| f(l.vs + k * st).abs().max(f(l.vs + k * st + 4).abs())).fold(0.0f32, f32::max);
            log::info!("fx98c: {stem} def @{d:#x}: light helper {} ({dl}, half extent {h:.2} m) -> {}", if kind == 1 { "glare quad" } else { "light cone" }, if kind == 1 { "additive glow card" } else { "not drawn" });
            out.push((d, None, kind, h));
            continue;
        }
        if let Some(b) = body98(stem, &g, l, diffuse, glass && std::env::var("STILWATER_BOTTLE97_GLASS").map_or(true, |v| v.trim() != "0")) { out.push((d, Some(b), 0, 0.0)); }
    }
    out
}

/// fx98: pose() hook - world matrices of the actor's rig tags this frame (for effects attached by <CharacterTagName>).
pub(crate) fn note98(actor: usize, rig: &sr_anim::Rig, g: &[Mat4], mirror: bool, base: &Mat4, t: f32) {
    if !fx98_on() { return; }
    let s = Mat4::from_scale(Vec3::new(-1., 1., 1.));
    let v: Vec<(String, Mat4)> = rig.tags.iter().filter_map(|tg| {
        let h = *g.get(tg.bone)? * Mat4::from_translation(tg.translation) * Mat4::from_mat3(tg.rotation.transpose());
        let m = *base * if mirror { s * h * s } else { h };
        m.is_finite().then(|| (tg.name.trim_start_matches('$').to_ascii_lowercase(), m))
    }).chain(rig.bones.iter().enumerate().filter_map(|(i, b)| { // fx98b: prop rigs carry the attach point as a BONE ('$prop-muzzle' on cs_pistol, 7 bones)
        let h = *g.get(i)?;
        let m = *base * if mirror { s * h * s } else { h };
        m.is_finite().then(|| (b.name.trim_start_matches('$').to_ascii_lowercase(), m))
    })).collect();
    ST.with(|st| { st.borrow_mut().tags98.insert(actor, (t, v)); });
}

impl super::Sr2Cutscene {
    /// update() hook (after pose): live cutscene effects -> particle cards (scene coords -> world like camera()).
    pub(super) fn fx97_frame(&mut self, renderer: &mut sr_render::Renderer) {
        if !on() { return; }
        let Some(d) = self.def.as_deref() else { return };
        if d.fx97.is_empty() { return; }
        let t = self.t;
        let shot = self.shot_at(t);
        let cur_slate = d.shots.get(shot).map_or(String::new(), |s| s.slate.to_ascii_lowercase());
        let (origin, yaw) = super::slate_in(&self.slates, &cur_slate);
        let nav = if super::cutcam82_on() { d.navs82.get(&cur_slate).copied().unwrap_or(Vec3::ZERO) } else { Vec3::ZERO };
        let fid = if super::fiddle83_on() { d.fiddle83.get(&cur_slate).copied().unwrap_or(0.0) } else { 0.0 };
        let (q, qf) = (Quat::from_rotation_y(yaw), Quat::from_rotation_y(-fid.to_radians()));
        let map = |p: Vec3| super::engine(origin + q * (qf * (p - nav)));
        let rk = rate_k();
        let fxs: Vec<CsFx> = d.fx97.clone();
        let mut cards = Vec::new();
        let mut obj = None;
        let mut logs = Vec::new();
        let mut objs98: Vec<(Mat4, String, usize)> = Vec::new(); // fx98
        // broken-bottle stand-in: the scene's bottle character in its retail 'broken' variant (GUESSED stand-in, see doc)
        let need_mesh = mesh_on() && !fx98_on() && !ST.with(|s| s.borrow().mesh_tried); // fx98: own per-effect loader below
        if need_mesh {
            ST.with(|s| s.borrow_mut().mesh_tried = true);
            let stem0 = d.fx97.first().map(|f| f.name.to_ascii_lowercase()).unwrap_or_default();
            if let Some(b) = load_mesh97(&stem0) && let Some(g) = crate::sr2_peds::upload_body(renderer, b) { self.items96.insert("bottle97:broken".into(), g); log::info!("bottle97: effect mesh {stem0}.g_effect_pc uploaded"); }
            else if let Some(i) = d.chars.iter().position(|c| c.mesh.to_ascii_lowercase().contains("bottle")) && let Some(rig) = self.rigs.get(i) {
                let b = crate::sr2_peds::load_named_body(rig, &d.chars[i].mesh, "broken", 0x9797);
                log::info!("bottle97: broken stand-in {} variant broken (actor {}) {}", d.chars[i].mesh, d.chars[i].name, if b.is_some() { "loaded" } else { "MISSING" });
                if let Some(b) = b && let Some(g) = crate::sr2_peds::upload_body(renderer, b) { self.items96.insert("bottle97:broken".into(), g); }
            }
        }
        let slot = d.chars.iter().position(|c| c.mesh.to_ascii_lowercase().contains("bottle")).unwrap_or(0);
        if fx98_on() && !fxs.is_empty() && ST.with(|s| s.borrow_mut().warned98.insert(format!("shots:{}", d.name))) { // fx98b: camera-time windows of every CSEffect
            log::info!("fx98b: {} CSEffects (shot, name, owner shot start s, window s): {:?}", d.name, fxs.iter().map(|f| (f.shot + 1, f.name.clone(), (self.shot_start(f.shot) * 100.0).round() / 100.0, ((self.shot_start(f.shot) + f.f0 / super::FPS) * 100.0).round() / 100.0, ((self.shot_start(f.shot) + f.f1 / super::FPS) * 100.0).round() / 100.0, f.chr.clone(), f.tag.clone())).collect::<Vec<_>>());
        }
        for fx in &fxs {
            if fx.shot > shot { continue; }
            if !fx.entire && fx.shot != shot { continue; }
            // only while the camera is in the owner shot's scene frame (same slate)
            let own_slate = d.shots.get(fx.shot).map_or(String::new(), |s| s.slate.to_ascii_lowercase());
            if own_slate != cur_slate { continue; }
            let tf = t - self.shot_start(fx.shot) - fx.f0 / super::FPS; // GUESSED time base: owner shot start (fx98: + ShotStartFrame)
            if fx98_on() && tf < 0.0 { continue; }
            // fx98: spawning stops at ShotEndFrame (GUESSED meaning; 0 = no end)
            let t_end = if fx98_on() && fx.f1 > fx.f0 { (fx.f1 - fx.f0) / super::FPS } else { f32::INFINITY };
            // fx98: attached to a character tag (muzz_handgun -> CGUN2 $prop-muzzle): that tag's world position this frame
            let mut at98: Option<Mat4> = None; // fx98b: full tag matrix (engine-local -> world), not only its position
            if fx98_on() && !fx.chr.is_empty() {
                let ci = d.chars.iter().position(|c| c.name.eq_ignore_ascii_case(&fx.chr));
                let want = fx.tag.trim_start_matches('$').to_ascii_lowercase();
                let want = want.strip_prefix("prop-").map(|x| x.to_string()).unwrap_or(want); // fx98b: '$prop-muzzle' = the prop rig's tag 'muzzle' (cs_pistol tags effect1..3, muzzle)
                let m = ci.and_then(|ci| ST.with(|s| s.borrow().tags98.get(&ci).filter(|(tt, _)| (*tt - t).abs() < 1e-4).and_then(|(_, v)| v.iter().find(|(n, _)| *n == want || want.is_empty()).map(|x| x.1))));
                let names98 = ci.and_then(|ci| ST.with(|s| s.borrow().tags98.get(&ci).map(|(tt, v)| format!("posed t {tt:.2}: {:?}", v.iter().map(|x| x.0.clone()).collect::<Vec<_>>())))); // fx98b diag
                match m {
                    Some(m) => at98 = Some(m),
                    None => {
                        let key = format!("{}:{}:{}", fx.name, fx.chr, fx.tag);
                        if ST.with(|s| s.borrow_mut().warned98.insert(key)) { log::warn!("fx98: {} attached to {} tag {}: character {} / tag not posed this frame -> effect skipped ({names98:?})", fx.name, fx.chr, fx.tag, if ci.is_some() { "found" } else { "MISSING" }); }
                        continue;
                    }
                }
            }
            // fx98b: attached = tag-local retail point -> engine-local (X mirror, as note98's S*h*S) -> world through the tag matrix
            let place = |p: Vec3| -> Vec3 { match at98 { Some(m) => m.transform_point3(super::engine(p)), None => map(p) } };
            let e = ST.with(|s| s.borrow().effects.get(&fx.name).cloned());
            let e = match e { Some(e) => e, None => {
                let e = load_effect(&fx.name); ST.with(|s| s.borrow_mut().effects.insert(fx.name.clone(), e.clone()));
                if fx98_on() { log::info!("fx98: {} first live at t {t:.2}: owner shot {} starts {:.2} (+frames {}..{}), attach {:?} {:?}, all fx shots {:?}", fx.name, fx.shot + 1, self.shot_start(fx.shot), fx.f0, fx.f1, fx.chr, fx.tag, fxs.iter().map(|f| (f.shot + 1, f.name.clone(), (self.shot_start(f.shot) * 100.0).round() / 100.0, f.f0)).collect::<Vec<_>>()); }
                e } };
            let Some(e) = e else { continue };
            // fx98: the effect's mesh objects (all defs), once per effect
            let stem98 = fx.name.to_ascii_lowercase();
            if fx98_on() && mesh_on() && !e.objs.is_empty() && ST.with(|s| s.borrow_mut().meshes98.insert(stem98.clone())) {
                let mut stems = vec![stem98.clone()];
                if let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() && let Ok(x) = inst.xtbl("effects") {
                    x.root.walk(&mut |el, _| { if el.get("Name").is_some_and(|n| n.trim().eq_ignore_ascii_case(&fx.name)) && let Some(v) = el.str("VFX") { let n = v.rsplit(['\\', '/']).next().unwrap_or(v); let st = n.rsplit_once('.').map_or(n, |(a, _)| a).to_ascii_lowercase(); if !stems.contains(&st) { stems.push(st); } } });
                }
                for st in &stems {
                    let bodies = load_meshes98(st, &e);
                    if bodies.is_empty() { continue; }
                    for (dof, b, kind, h) in bodies {
                        if kind != 0 { ST.with(|s| s.borrow_mut().lights98.insert(format!("fx98:{stem98}:{dof:x}"), (kind, h))); continue; } // fx98c
                        if let Some(b) = b && let Some(gb) = crate::sr2_peds::upload_body(renderer, b) { self.items96.insert(format!("fx98:{stem98}:{dof:x}"), gb); }
                    }
                    break;
                }
            }
            let fq = Quat::from_euler(glam::EulerRot::YXZ, fx.orient.y.to_radians(), fx.orient.x.to_radians(), fx.orient.z.to_radians());
            let to_scene = |p: Vec3| fx.pos + fq * p;
            let floor = if at98.is_some() { None } else { e.objs.first().and_then(|o| o.pos.last()).map(|k| k.1.y) };
            // textures (retail peg of the effect: <stem>.peg_pc)
            let stem = fx.name.to_ascii_lowercase();
            let tex: Vec<Option<String>> = e.bitmaps.iter().map(|b| {
                let k = b.to_ascii_lowercase();
                if let Some(v) = ST.with(|s| s.borrow().tex.get(&k).cloned()) { return v; }
                let v = if fx98_on() && k.ends_with(".mov") {
                    // fx98b: retail movie textures (fire_a.mov) are not decoded -> '<name>.tga' if retail has one, else the retail flare
                    // exp_flare04.tga (GUESSED stand-in; muzz_handgun lists it too). Used to be a big opaque WHITE card.
                    if let Some(k99) = super::prop96::mov99(renderer, b) { Some(k99) } else { // gun99b: decoded retail flipbook frame (fire_a.mov)
                    let alt = format!("{}.tga", &b[..b.len() - 4]);
                    [alt.as_str(), "exp_flare04.tga"].into_iter().find_map(|n| crate::sr2_assets::ensure_gpu(renderer, n, &[stem.as_str()]).map(|_| crate::sr2_assets::key(n)))
                    } // gun99b
                } else if k.ends_with(".tgn") || k.ends_with(".mov") { None } else if crate::sr2_assets::ensure_gpu(renderer, b, &[stem.as_str()]).is_some() { Some(crate::sr2_assets::key(b)) } else { None };
                log::info!("bottle97: {stem} bitmap {b} -> {}", if v.is_some() { "loaded" } else { "MISSING (white card)" });
                ST.with(|s| s.borrow_mut().tex.insert(k, v.clone()));
                v
            }).collect();
            for (ei, em) in e.ems.iter().enumerate() {
                let bname = e.bitmaps.get(em.bmp).map(|s| s.to_ascii_lowercase()).unwrap_or_default();
                let (glass, smoke, water) = (bname.contains("glass") || bname.contains("shard"), bname.contains("smk") || bname.contains("smoke"), bname.contains("wtr") || bname.contains("water"));
                // fx98b: never draw an untextured (white) card; fire / flare / muzzle / explosion bitmaps glow (additive, warm; GUESSED blend)
                if fx98_on() && tex.get(em.bmp).cloned().flatten().is_none() { continue; }
                let glow = fx98_on() && !smoke && ["fire", "flare", "muzz", "exp_", "spark"].iter().any(|x| bname.contains(x));
                let life = em.f[5].max(0.05);
                let size = em.f[0].max(0.005);
                let grav = if em.f[18] < 0.0 && !smoke { -9.81 } else { 0.0 }; // GUESSED: f[18] < 0 marks falling emitters
                let drag = if smoke { 2.5 } else if water { 3.0 } else { 4.0 };
                let p0 = to_scene(em.pos);
                for (k, ts) in spawns(&em.rate, rk).into_iter().enumerate() {
                    if ts > t_end { break; } // fx98
                    let age = tf - ts;
                    if age < 0.0 || age >= life { continue; }
                    let (a, b, c) = (h01(ei as u32, k as u32, 1), h01(ei as u32, k as u32, 2), h01(ei as u32, k as u32, 3));
                    let z = 2.0 * a - 1.0;
                    let ph = b * std::f32::consts::TAU;
                    let r = (1.0 - z * z).max(0.0).sqrt();
                    let dir = (Vec3::new(r * ph.cos(), z, r * ph.sin()) + Vec3::Y * 0.35).normalize_or(Vec3::Y);
                    let spd = em.speed.abs().min(20.0) * (0.35 + 0.65 * c);
                    let travel = (1.0 - (-drag * age).exp()) / drag;
                    let mut p = p0 + fq * dir * spd * travel + Vec3::Y * (0.5 * grav * age * age + if smoke { 0.15 * age } else { 0.0 });
                    if let Some(fl) = floor && p.y < fl { p.y = fl; }
                    let kk = age / life;
                    let fade = if kk > 0.6 { 1.0 - (kk - 0.6) / 0.4 } else { 1.0 };
                    let rot = h01(ei as u32, k as u32, 4) * 6.28 + age * (h01(ei as u32, k as u32, 5) - 0.5) * 12.0;
                    let (sz, col) = if glass { (size * (0.7 + 0.6 * a), [1.4, 1.45, 1.5, fade]) }
                        else if smoke { (size * 0.5 * (0.6 + 0.8 * kk), [0.75, 0.75, 0.78, 0.55 * fade * (kk * 10.0).min(1.0)]) }
                        else if water { (size * 0.45 * (0.7 + 0.5 * kk), [0.9, 0.85, 0.7, 0.7 * fade]) }
                        else if glow { (size * 0.5, [1.0, 0.82, 0.55, fade]) }
                        else { (size * 0.5, [1.0, 1.0, 1.0, fade]) };
                    cards.push(sr_render::ParticleCard { pos: place(p), size: sz, rotation: rot, colour: col, texture: tex.get(em.bmp).cloned().flatten(), uv: [0.0, 0.0, 1.0, 1.0], additive: glow, soft: false, lit: false, ..Default::default() });
                }
                if log_on() { logs.push(format!("em{ei} {bname} world {:.2?}", place(p0))); }
            }
            // mesh object (broken bottle stand-in) along its retail track while 'visible'
            if fx98_on() && mesh_on() {
                for o in &e.objs {
                    let vis = key_at(&o.vis, tf, |a, b, s| a + (b - a) * s).unwrap_or(1.0);
                    if vis <= 0.05 { continue; } // fx98b: track = opacity (GUESSED; ro11-01 windows hold 0.25 / 0.9, bottle 0.92), drawn while > 0.05
                    // fx98b: a piece whose retail track ENDS while still moving (> 1 m/s over the last key segment, e.g. tsse04-02 glass
                    // falling at ~10 m/s at 3 s) is gone after its last key instead of hanging in mid-air; resting pieces (the tssp02-01
                    // bottle on the floor) stay (GUESSED rule: retail effect lifetime not decoded)
                    if let [.., (ta, pa), (tb, pb)] = o.pos.as_slice() && tf > *tb && *tb > *ta && (*pb - *pa).length() / (*tb - *ta) > 1.0 { continue; }
                    let (Some(pp), Some(pr)) = (key_at(&o.pos, tf, |a, b, s| a.lerp(b, s)), key_at(&o.rot, tf, |a, b, s| a.slerp(b, s))) else { continue };
                    let mx = |r: Quat| Quat::from_xyzw(r.x, -r.y, -r.z, r.w); // engine = X mirror (GUESSED for the rotation, as bottle97)
                    let rw = match at98 { Some(m) => (Quat::from_mat3(&glam::Mat3::from_mat4(m)).normalize() * mx(fq * pr)).normalize(), None => mx(q * qf * fq * pr) }; // fx98b: attached = tag rotation
                    let key98 = format!("fx98:{stem98}:{:x}", o.def);
                    match ST.with(|s| s.borrow().lights98.get(&key98).copied()) { // fx98c: light helpers
                        Some((1, h)) => {
                            let gt = ST.with(|s| s.borrow().tex.get("#glare98").cloned()).unwrap_or_else(|| {
                                let v = crate::sr2_assets::ensure_gpu(renderer, "glare_glow_white.tga", &[stem.as_str()]).map(|_| crate::sr2_assets::key("glare_glow_white.tga"));
                                ST.with(|s| s.borrow_mut().tex.insert("#glare98".into(), v.clone())); v });
                            if gt.is_some() { cards.push(sr_render::ParticleCard { pos: place(to_scene(pp)), size: h, rotation: 0.0, colour: [1.0, 0.95, 0.85, 0.5 * vis.min(1.0)], texture: gt, uv: [0.0, 0.0, 1.0, 1.0], additive: true, soft: false, lit: false, ..Default::default() }); }
                            continue;
                        }
                        Some(_) => continue, // light cone: not drawn (GUESSED; no additive volume path)
                        None => {}
                    }
                    objs98.push((Mat4::from_rotation_translation(rw, place(to_scene(pp))), key98, slot));
                }
            } else if let Some(o) = e.objs.first() && mesh_on() {
                let vis = key_at(&o.vis, tf, |a, b, s| a + (b - a) * s).unwrap_or(0.0);
                if vis > 0.5 && let (Some(pp), Some(pr)) = (key_at(&o.pos, tf, |a, b, s| a.lerp(b, s)), key_at(&o.rot, tf, |a, b, s| a.slerp(b, s))) {
                    let rs = q * qf * fq * pr; // scene rotation -> slate frame
                    let rw = Quat::from_xyzw(rs.x, -rs.y, -rs.z, rs.w); // engine = X mirror (GUESSED for the rotation)
                    obj = Some((Mat4::from_rotation_translation(rw, map(to_scene(pp))), slot));
                }
            }
        }
        let n = cards.len();
        ST.with(|s| {
            let mut s = s.borrow_mut();
            s.cards = cards;
            s.stamp = Some(std::time::Instant::now());
            s.obj = obj;
            let n98 = objs98.len();
            s.objs98 = objs98;
            if n98 > 0 && log_on() { log::info!("fx98: t {t:.2} {n98} effect mesh objects, first {:?}", s.objs98.first().map(|o| (o.0.w_axis.truncate(), o.1.clone()))); }
            s.log_t += 1.0;
            if (n > 0 || obj.is_some()) && (s.log_t >= 20.0 || log_on()) {
                s.log_t = 0.0;
                log::info!("bottle97: t {t:.2} shot {} {n} cards, broken bottle {:?} {logs:?}", shot + 1, obj.map(|o| o.0.w_axis.truncate()));
            }
        });
    }

    /// push() hook: the broken-bottle stand-in instance.
    pub(super) fn push97<'a>(&'a self, out: &mut Vec<sr_render::EntityInstance<'a>>) {
        if !on() || !mesh_on() { return; }
        if fx98_on() { // fx98: every live effect mesh object
            if ST.with(|s| s.borrow().stamp.is_none_or(|t| t.elapsed().as_secs_f32() > 0.3)) { return; }
            let objs = ST.with(|s| s.borrow().objs98.clone());
            for (m, key, slot) in objs {
                let Some(b) = self.items96.get(&key) else { continue };
                let paint = if crate::sr2light60::on() { let mut p = sr_render::actor_paint60(slot, 1.0); if crate::sr2light60::on86() { p[2] = 2.0; } p } else { [1.0; 3] };
                if let Some(parts) = b.lods.first() { for p in parts { out.push(sr_render::EntityInstance { model: &p.model, transform: m, palette: Some(&self.id96[..p.slots.len().min(self.id96.len())]), paint }); } }
            }
            return;
        }
        let Some((m, slot)) = ST.with(|s| s.borrow().obj) else { return };
        if ST.with(|s| s.borrow().stamp.is_none_or(|t| t.elapsed().as_secs_f32() > 0.3)) { return; }
        let Some(b) = self.items96.get("bottle97:broken") else { return };
        let paint = if crate::sr2light60::on() { let mut p = sr_render::actor_paint60(slot, 1.0); if crate::sr2light60::on86() { p[2] = 2.0; } p } else { [1.0; 3] };
        if let Some(parts) = b.lods.first() {
            for p in parts { out.push(sr_render::EntityInstance { model: &p.model, transform: m, palette: Some(&self.id96[..p.slots.len().min(self.id96.len())]), paint }); }
        }
    }
}

#[cfg(test)]
mod bottle97_tests {
    /// parse the retail effect files dumped by bottle96 (+ live archive) and print them
    #[test]
    fn bottle97_parse() {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s96/bottle96");
        for s in ["ctscn_tssp02-01", "glass_shoot", "melee_blood", "ctscn_ro11-01_glassbreak"] {
            let Ok(d) = std::fs::read(dir.join(format!("{s}.effect_pc"))) else { println!("bottle97 {s}: no dump"); continue };
            let e = super::parse_effect(&d);
            match e {
                Some(e) => {
                    println!("bottle97 {s}: bitmaps {:?} ems {} objs {}", e.bitmaps, e.ems.len(), e.objs.len());
                    for (i, m) in e.ems.iter().enumerate().take(10) { println!("  em{i} kind {:x} bmp {} size {:.3} life {:.2} pos {:.3?} rate {:?} speed {:.2} spread {:.2} f18 {:.3} spawns {}", m.kind, m.bmp, m.f[0], m.f[5], m.pos, m.rate, m.speed, m.spread, m.f[18], super::spawns(&m.rate, 1.0).len()); }
                    for o in &e.objs { println!("  obj pos {} first {:?} last {:?} rot {} vis {:?}", o.pos.len(), o.pos.first(), o.pos.last(), o.rot.len(), o.vis); }
                }
                None => println!("bottle97 {s}: parse FAILED"),
            }
        }
    }
    /// fx98: retail evidence dump - TSSP02-01 soundtrack stems (wav) + effect files of the scenes fx98 looks at.
    #[test]
    #[ignore]
    fn fx98_dump() {
        let out = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s98/fx98");
        let _ = std::fs::create_dir_all(&out);
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("fx98: no SR2 install"); return };
        for s in ["muzz_handgun", "wtr_splash_sm", "wtr_splash01", "glass_shoot", "ctscn_tsse04-02_glass", "ctscn_tsse04_02", "ctscn_ro11-01_glassbreak", "ctscn_br02-02_glass", "ctscn_tssp02-01"] {
            for ext in ["effect_pc", "g_effect_pc", "peg_pc", "g_peg_pc"] {
                if let Some(d) = inst.read(&format!("{s}.{ext}")) { let _ = std::fs::write(out.join(format!("{s}.{ext}")), &d); println!("fx98: {s}.{ext} {} bytes", d.len()); }
            }
            if let Some(d) = inst.read(&format!("{s}.effect_pc")) && let Some(e) = super::parse_effect(&d) { println!("fx98: {s}: bitmaps {:?} ems {} objs {}", e.bitmaps, e.ems.len(), e.objs.len()); }
        }
        for x in ["effects", "audio_banks", "foley", "sounds", "cutscene_voice"] { if let Ok(t) = inst.xtbl(x) { println!("fx98: xtbl {x} ok"); let _ = t; } }
        for v in &inst.vpps {
            for e in &v.entries {
                let l = e.name.to_ascii_lowercase();
                if l.contains("tssp02") || l.contains("bottle") || l.contains("glass") && (l.ends_with(".xsb") || l.ends_with(".xwb") || l.contains("foley")) || l.ends_with(".xsb") { println!("fx98: vpp {:?} member {}", v.path.as_ref().and_then(|p| p.file_name()), e.name); }
            }
        }
        let wav = out.join("tssp02_01_wav");
        match crate::sr2_audio::vox_test("TSSP02_SCENE01", Some(wav.to_str().unwrap())) { Ok(()) => println!("fx98: stems -> {}", wav.display()), Err(e) => println!("fx98: stems FAILED {e}") }
    }
}

