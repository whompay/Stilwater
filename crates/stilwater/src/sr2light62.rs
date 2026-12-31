// SPDX-License-Identifier: Apache-2.0
//! light62: retail SR2 interior level lights for the tss01 prison (STILWATER_LIGHT62).
//!
//! EVIDENCE (docs/agent_notes/light61.md + light62.md): sr2_intsrmisprison.chunk_pc carries a level-light table
//! (@1134880 in the retail file): [u32 n][u32 0] then n x 148-byte records (dw0 flags, 0x20000 = spot; dw2..4 colour;
//! dw8 intensity count; dw9/dw11/dw32/dw33 = -1; dw12..14 direction; dw15..17 position (game space); dw27/28 cone
//! inner/outer FULL angles rad; dw29/30 attenuation start/end m; dw31 10..45 GUESSED visibility distance), then n
//! NUL-terminated names, align 16 (absolute), then sum(counts) f32 intensities in record order (count > 1 = flicker
//! table: record 77 has 102 values). Same family as the SR1 rec136 table (night38).
//! GUESSED: flicker table played at 10 Hz in a loop; the 48 slots go to the lights nearest the eye (retail keeps
//! per-object light lists); the ward ambient = TSSP01-01-Lightset Ambient_Grid slate_prison_hospital (Level
//! 0.261 0.472 0.584, Char 0.492 0.529 0.600) everywhere inside the prison bbox; the directional fill is dropped
//! inside (interior).
use glam::Vec3;
use sr_render::{LightTag60, PointLight, SpotCone};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// STILWATER_LIGHT62: default ON (=0 old WARDLIGHT57 stand-in, TOD of the menu/save, no level lights).
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_LIGHT62").map_or(true, |v| v.trim() != "0"))
}

fn env_f32(n: &str, d: f32) -> f32 { std::env::var(n).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(d) }

#[derive(Clone, Debug)]
pub struct Lamp62 {
    pub name: String,
    pub pos: Vec3,
    pub dir: Vec3,
    pub color: Vec3,
    pub spot: bool,
    pub cos_inner: f32,
    pub cos_outer: f32,
    pub start: f32,
    pub end: f32,
    pub flags: u32,
    pub int: Vec<f32>,
}

/// Chunks whose level lights light the mission (sr2_intsrmisprison02 has none).
const CHUNKS: [&str; 1] = ["sr2_intsrmisprison"];
/// Prison bbox (chunk header, game space) -> engine x negated. GUESSED margin 2 m.
const BOX_MIN: Vec3 = Vec3::new(-1688.0, 17.0, -1106.5);
const BOX_MAX: Vec3 = Vec3::new(-1609.5, 54.0, -1026.0);
const LEVEL_AMB: Vec3 = Vec3::new(0.261, 0.472, 0.584);
const CHAR_AMB: [f32; 3] = [0.492, 0.529, 0.600];

fn u32at(d: &[u8], o: usize) -> Option<u32> { d.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())) }
fn f32at(d: &[u8], o: usize) -> Option<f32> { u32at(d, o).map(f32::from_bits) }

fn rec_ok(d: &[u8], o: usize) -> bool {
    let w = |i: usize| u32at(d, o + i * 4).unwrap_or(0);
    let f = |i: usize| f32at(d, o + i * 4).unwrap_or(f32::NAN);
    if w(9) != u32::MAX || w(11) != u32::MAX || w(32) != u32::MAX || w(33) != u32::MAX { return false; }
    let cnt = w(8);
    if cnt == 0 || cnt > 4096 { return false; }
    let dl = Vec3::new(f(12), f(13), f(14)).length();
    if !(0.9..1.1).contains(&dl) { return false; }
    let p = Vec3::new(f(15), f(16), f(17));
    if !p.is_finite() || p.abs().max_element() > 1.0e5 { return false; }
    let e = f(30);
    e.is_finite() && e > 0.0 && e < 500.0 && (2..5).all(|i| f(i).is_finite())
}

/// Parse the level-light table of a SR2 chunk_pc (empty when none).
pub fn parse(d: &[u8]) -> Vec<Lamp62> {
    let mut off = 0usize;
    while off + 8 + 148 <= d.len() {
        let n = u32at(d, off).unwrap_or(0) as usize;
        if (1..=2048).contains(&n) && u32at(d, off + 4) == Some(0) && off + 8 + n * 148 <= d.len() && (0..n).all(|k| rec_ok(d, off + 8 + k * 148)) {
            return decode(d, off, n);
        }
        off += 4;
    }
    Vec::new()
}

fn decode(d: &[u8], off: usize, n: usize) -> Vec<Lamp62> {
    // names, align 16 (absolute), intensities
    let mut o = off + 8 + n * 148;
    let mut names = Vec::with_capacity(n);
    for _ in 0..n {
        let e = d[o..].iter().position(|&b| b == 0).map_or(d.len(), |p| o + p);
        names.push(String::from_utf8_lossy(&d[o..e]).into_owned());
        o = (e + 1).min(d.len());
    }
    let mut io = (o + 15) & !15;
    let mut out = Vec::with_capacity(n);
    for (k, name) in names.into_iter().enumerate() {
        let r = off + 8 + k * 148;
        let w = |i: usize| u32at(d, r + i * 4).unwrap_or(0);
        let f = |i: usize| f32at(d, r + i * 4).unwrap_or(0.0);
        let cnt = w(8) as usize;
        let mut int: Vec<f32> = (0..cnt).map(|i| f32at(d, io + i * 4).unwrap_or(1.0)).map(|x| if x.is_finite() { x.clamp(0.0, 4.0) } else { 1.0 }).collect();
        io += cnt * 4;
        if int.is_empty() { int.push(1.0); }
        let flags = w(0);
        let (ci, co) = (f(27), f(28));
        let half = |a: f32| (a.clamp(0.0, std::f32::consts::TAU) * 0.5).min(std::f32::consts::FRAC_PI_2 - 1e-3);
        let (cin, cout) = (half(ci).cos(), half(co).cos());
        let end = f(30);
        let dir = Vec3::new(-f(12), f(13), f(14)).normalize_or_zero();
        out.push(Lamp62 {
            name,
            pos: Vec3::new(-f(15), f(16), f(17)),
            dir: if dir == Vec3::ZERO { Vec3::NEG_Y } else { dir },
            color: Vec3::new(f(2), f(3), f(4)).clamp(Vec3::ZERO, Vec3::splat(4.0)),
            spot: flags & 0x20000 != 0 && co > 1e-3,
            cos_inner: cin.max(cout + 1e-3),
            cos_outer: cout,
            start: f(29).clamp(0.0, (end - 0.01).max(0.0)),
            end,
            flags,
            int,
        });
    }
    out
}

static LAMPS: Mutex<Option<Vec<Lamp62>>> = Mutex::new(None);
static LOADING: AtomicBool = AtomicBool::new(false);

fn load() {
    if LOADING.swap(true, Ordering::Relaxed) { return; }
    std::thread::spawn(|| {
        let mut all = Vec::new();
        if let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() {
            for c in CHUNKS {
                match inst.read(&format!("{c}.chunk_pc")) {
                    Some(d) => { let v = parse(&d); log::info!("light62: {c}: {} level lights ({} spots, {} flicker)", v.len(), v.iter().filter(|l| l.spot).count(), v.iter().filter(|l| l.int.len() > 1).count()); all.extend(v); }
                    None => log::warn!("light62: {c}.chunk_pc not found"),
                }
            }
        } else { log::warn!("light62: no SR2 install"); }
        *LAMPS.lock().unwrap_or_else(|e| e.into_inner()) = Some(all);
    });
}

pub fn inside(p: Vec3) -> bool { p.cmpge(BOX_MIN).all() && p.cmple(BOX_MAX).all() }

/// Ambient/fill saved while the ward ambient is applied: (base ambient, base fill, applied ambient, applied fill).
static AMB: Mutex<Option<(Vec3, Vec3, Vec3, Vec3)>> = Mutex::new(None);
/// Player under a roof (sr2_map physics ray up, set each frame). The roof / catwalks lie inside the prison bbox.
static COVERED: AtomicBool = AtomicBool::new(true);
pub(crate) fn set_covered(c: bool) { COVERED.store(c, Ordering::Relaxed); }
/// Ward-ambient weight 0..1 + last mission time (fades over ~0.3 s at doorways, snaps on cutscene cuts).
static W: Mutex<(f32, f32, bool)> = Mutex::new((0.0, -1.0, false));

/// look66 LIGHT66 (default ON, =0 old): in gameplay the prison keeps the retail TOD ambient (time_of_day.xtbl, neutral)
/// instead of the TSSP01-01 cutscene slate (teal 0.261 0.472 0.584 = the user's "cyan / washed" ward, s66 item 3).
/// The slate is retail data of the cutscene light set only (Ambient_Grids in a *-Lightset.xtbl); cutscenes keep it.
pub fn light66() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_LIGHT66").map_or(true, |v| v.trim() != "0"))
}

/// look67 LIGHT67 (default ON, =0 old): SR2 post uses the retail Tone_Mapping Tint as is. Retail hdr_tint_desat.fxo_pc
/// (disasm job 7280 dump, look67.md): c = base + bloom + glow; c = S*c + (1-S)*L; c = C*c + (1-C)/2; c += BCS.x;
/// oC0 = c * Tint - the Tint is not renormalised. sr2look64 kept the hue but scaled its luma to 1 (GUESSED there),
/// which lifted every night pixel by 1/0.71 into the clip -> the pale cyan-white ward floor / bright teal yard.
pub fn light67() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_LIGHT67").map_or(true, |v| v.trim() != "0"))
}

fn ambient(r: &mut sr_render::Renderer, w: f32, cutscene: bool) {
    let mut s = AMB.lock().unwrap_or_else(|e| e.into_inner());
    let t = &mut r.lighting.tod;
    // someone resampled the TOD (set_hour57) -> current values are the new base
    if let Some((_, _, aa, af)) = *s && (t.ambient != aa || t.fill != af) { *s = None; }
    if w > 0.0 {
        let (ba, bf) = s.map_or((t.ambient, t.fill), |x| (x.0, x.1));
        let tgt = if light66() && !cutscene { ba * env_f32("STILWATER_LIGHT66_AMB", 1.0) } else { LEVEL_AMB * env_f32("STILWATER_LIGHT62_AMB", 1.0) }; // look66
        let a = ba.lerp(tgt, w);
        let fl = bf.lerp(bf * env_f32("STILWATER_LIGHT62_FILL", 0.0), w);
        t.ambient = a;
        t.fill = fl;
        if s.is_none() { log::info!("light62: ward ambient on (TOD ambient {ba:?}, fill {bf:?})"); }
        *s = Some((ba, bf, a, fl));
    } else if let Some((ba, bf, _, _)) = s.take() {
        t.ambient = ba;
        t.fill = bf;
        log::info!("light62: ward ambient off (TOD ambient {ba:?} back)");
    }
}

/// Per mission frame (sr2_mission WARDLIGHT57 block). `cutscene` = a cutscene owns the light array this frame
/// (only the spot cones / tags are reset so they cannot hit the cutscene's lights). True = handled.
pub(crate) fn frame(r: &mut sr_render::Renderer, feet: Vec3, cutscene: bool, t: f32) -> bool {
    if !on() { return false; }
    load();
    // ward ambient: player inside the prison and under a roof; during a cutscene: its light-set slate in the prison
    let want = if cutscene { crate::sr2_cutscene::last_lights57().is_some_and(|(c, _)| inside(c)) } else { inside(feet) && COVERED.load(Ordering::Relaxed) };
    let inn = {
        let mut g = W.lock().unwrap_or_else(|e| e.into_inner());
        let dt = if g.1 < 0.0 { 0.0 } else { (t - g.1).clamp(0.0, 0.25) };
        let target = if want { 1.0 } else { 0.0 };
        g.0 = if cutscene != g.2 || cutscene { target } else if g.0 < target { (g.0 + dt * 3.0).min(1.0) } else { (g.0 - dt * 3.0).max(0.0) };
        g.1 = t;
        g.2 = cutscene;
        g.0
    };
    ambient(r, inn, cutscene); // look66: + cutscene
    let inn = inn > 0.5;
    r.lighting.local_spots = [SpotCone::default(); PointLight::MAX];
    r.lighting.light_tags60 = [LightTag60::default(); PointLight::MAX];
    if cutscene { return true; }
    let g = LAMPS.lock().unwrap_or_else(|e| e.into_inner());
    let Some(lamps) = g.as_ref() else { return true };
    let eye = feet + Vec3::Y * 1.6;
    const MAX_D: f32 = 60.0;
    let x69 = crate::sr2_intlight69::LAMPS69.lock().unwrap_or_else(|e| e.into_inner()); // next69: + level lights of every streamed chunk (INTLIGHT69)
    let mut cand: Vec<(f32, &Lamp62)> = lamps.iter().chain(x69.as_ref().into_iter().flat_map(|m| m.values().flatten())).map(|l| ((l.pos - eye).length() - l.end, l)).filter(|c| c.0 < MAX_D).collect();
    let n = cand.len().min(PointLight::MAX);
    if n < cand.len() { cand.select_nth_unstable_by(n, |a, b| a.0.total_cmp(&b.0)); }
    let cut = if cand.len() > n { cand[n].0.min(MAX_D) } else { MAX_D };
    let k = env_f32("STILWATER_LIGHT62_K", 1.0);
    let hz = env_f32("STILWATER_LIGHT62_HZ", 10.0);
    let mut out = [PointLight::default(); PointLight::MAX];
    for (i, (d, l)) in cand.iter().take(n).enumerate() {
        let fade = ((cut - d) / 8.0).clamp(0.0, 1.0);
        let int = if l.int.len() > 1 { l.int[((t * hz) as usize) % l.int.len()] } else { l.int[0] };
        out[i] = PointLight { position: l.pos, color: l.color * int, radius: l.end, intensity: fade * k };
        r.lighting.local_spots[i] = if l.spot { SpotCone { direction: l.dir, cos_inner: l.cos_inner, cos_outer: l.cos_outer, start: l.start } } else { SpotCone { direction: Vec3::ZERO, cos_inner: 2.0, cos_outer: 1.0, start: l.start } }; // 2 = linear start..end (common.wgsl)
        r.lighting.light_tags60[i] = LightTag60 { position: l.pos, group: 3, excl: 0, start: -1.0 }; // level + characters -> retail char ambient on SR2 bodies
    }
    crate::sr2_carfx73::lights73(&mut out, &mut r.lighting.local_spots, &mut r.lighting.light_tags60, n, eye); // carfx73: light bar / fire light cast
    r.lighting.local_lights = out;
    r.lighting.char_ambient60 = if inn && !light66() { CHAR_AMB.map(|c| c * env_f32("STILWATER_LIGHT62_CAMB", 1.0)) } else { [0.0; 3] };
    static LOG: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if LOG.fetch_add(1, Ordering::Relaxed) % 600 == 0 {
        log::info!("light62: feet {feet:?} inside {inn} {} lamps, {} candidates, {n} uploaded ({} spots), cut {cut:.1} m", lamps.len(), cand.len(), cand.iter().take(n).filter(|c| c.1.spot).count());
    }
    true
}

/// QA tour (STILWATER_LIGHT62_TOUR="nav[@yaw_deg],..." tss01 navpoint names, '%' = '$'): after the cutscene, teleport the
/// player to the next navpoint every STILWATER_LIGHT62_TOUR_S seconds (default 8) for lit shots of the route.
pub(crate) fn tour62(navs: &std::collections::HashMap<String, (Vec3, f32)>, cutscene: bool, dt: f32) -> Option<(Vec3, f32)> {
    static TOUR: Mutex<(f32, usize)> = Mutex::new((0.0, 0));
    let list = std::env::var("STILWATER_LIGHT62_TOUR").ok().filter(|v| !v.trim().is_empty())?;
    if cutscene { return None; }
    let step = env_f32("STILWATER_LIGHT62_TOUR_S", 8.0);
    let items: Vec<&str> = list.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
    let mut s = TOUR.lock().unwrap_or_else(|e| e.into_inner());
    s.0 += dt;
    if s.1 >= items.len() || s.0 < step { return None; }
    s.0 = 0.0;
    let it = items[s.1].replace('%', "$");
    s.1 += 1;
    let (name, yaw) = match it.split_once('@') { Some((n, y)) => (n.to_string(), y.parse::<f32>().ok().map(f32::to_radians)), None => (it.clone(), None) };
    let Some(&(p, y0)) = navs.get(&name.to_ascii_lowercase()) else { log::warn!("light62 tour: no nav {name}"); return None };
    log::info!("light62 tour: #{} {name} game {p:?}", s.1);
    Some((p, yaw.unwrap_or(y0)))
}

#[cfg(test)]
mod tests {
    /// light62: parse the retail prison chunk (needs the SR2 install).
    #[test]
    #[ignore]
    fn light62_parse() {
        let inst = sr_formats::sr2_tables::Sr2Install::find_default().expect("SR2 install");
        for c in ["sr2_intsrmisprison", "sr2_intsrmisprison02", "sr2_intsrmisprisonriot"] {
            let d = inst.read(&format!("{c}.chunk_pc")).expect("chunk");
            let v = super::parse(&d);
            println!("light62 {c}: {} lights, {} spots, flicker {:?}", v.len(), v.iter().filter(|l| l.spot).count(), v.iter().filter(|l| l.int.len() > 1).map(|l| (&l.name, l.int.len())).collect::<Vec<_>>());
            for l in v.iter().take(4) { println!("  {} pos {:?} dir {:?} col {:?} spot {} cos {:.3}/{:.3} att {:.2}..{:.2} int {:?}", l.name, l.pos, l.dir, l.color, l.spot, l.cos_inner, l.cos_outer, l.start, l.end, &l.int[..l.int.len().min(4)]); }
        }
    }
}
