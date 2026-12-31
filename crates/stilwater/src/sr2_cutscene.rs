// SPDX-License-Identifier: Apache-2.0
//! sr2story55: SR2 cutscenes in SR2 mode (cutscenes.vpp_pc <name>.xtbl + common.vpp_pc
//! <name>.csc_pc camera + anims.vpp_pc <scene>_<ACTOR>_<shot>.anim_pc actor clips).
//! See docs/agent_notes/sr2story55.md.
//! Coordinates: xtbl / csc values are slate-local game space; engine = game with X mirrored
//! (as SR1 cutscene/def.rs `engine`). Camera forward = inverse(rot) * +Z (SR1 VERIFIED, GUESSED same in SR2).

use crate::cutscene::csc::{CameraTrack, Channel, Shot};
#[path = "sr2_prop96.rs"]
mod prop96; // cut96: retail cutscene held items (<Options><Item>)
#[path = "sr2_bottle97.rs"]
mod fx97; // bottle97: retail cutscene effects (<CSEffects><CSEffect>)
pub(crate) use fx97::cards97; // bottle97
use glam::{Mat4, Quat, Vec3};
use sr_anim::sr2_pose::Sr2Clip;
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, channel};

pub(crate) const FPS: f32 = 30.0;

/// One actor in one shot (xtbl Shots/Shot/Characters/Character).
#[derive(Clone, Debug, Default)]
pub(crate) struct ActorShot {
    pub pos: Vec3,
    pub orient_y: f32,
    /// clip member name (`tssp01_01_PC_1.anim_pc`)
    pub clip: Option<String>,
    pub start_frame: f32,
    pub hide: bool,
    pub present: bool,
    /// cut96: retail <Options><Item> = item held in this shot (TSSP02-01 JANE mic_no6_cut)
    pub item96: Option<String>,
    pub item96l: Option<String>, // gun99b: retail <Options><ItemLeft> (left-hand item: TSSE04-01 cellphone_PC, RO10-02/TSSP02-02 beretta)
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CsAudio {
    pub delay: f32,
    pub key: String,
    pub dur: f32,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CsShot {
    pub name: String,
    pub slate: String,
    pub frames: f32,
    pub actors: Vec<ActorShot>,
    pub audios: Vec<CsAudio>,
    /// cutboat82: retail Shots/Shot/Vehicles/Vehicle (same layout as a character entry), index = CsDef.vehicles
    pub vehicles: Vec<ActorShot>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CsChar {
    pub name: String,
    pub mesh: String,
    pub variant: String,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CsDef {
    pub name: String,
    pub chunks: Vec<String>,
    pub chars: Vec<CsChar>,
    pub shots: Vec<CsShot>,
    pub hides: Vec<String>,
    pub soundtrack: String,
    pub player_outfit: Option<String>,
    pub level_lights: Option<bool>,
    /// cutboat82: retail <Vehicles><Vehicle> (name, mesh = VehicleMesh, variant), e.g. TSSP01-02 BOAT = boat_yacht02 / Prison
    pub vehicles: Vec<CsChar>,
    /// cutcam82: retail <Navpoints><Navpoint> slate name (lowercase) -> Pos (scene coords of the slate navpoint;
    /// TSSP01-02 slate_TSSP01-02-CheckingOut = (0, -1.498, 0)). The csc camera is in scene coords, actor Pos are navpoint-relative.
    pub navs82: HashMap<String, Vec3>,
    /// cut83: <Navpoint><FiddleOrient> degrees per slate navpoint (TSSP02-01 slate_TNA -87.48): the navpoint frame is turned
    /// about +Y in the scene: scene = N + Ry(fiddle) * navpoint-local (actor Pos are navpoint-local, the csc camera is scene).
    pub fiddle83: HashMap<String, f32>,
    pub fx97: Vec<fx97::CsFx>, // bottle97: retail <Shot><CSEffects><CSEffect>
}

fn vec3s(s: &str) -> Vec3 {
    let f: Vec<f32> = s.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    if f.len() == 3 { Vec3::new(f[0], f[1], f[2]) } else { Vec3::ZERO }
}

/// `D:\...\tssp01_01_PC_1.animx` -> `tssp01_01_PC_1.anim_pc`
fn clip_member(f: &str) -> String {
    let n = f.rsplit(['\\', '/']).next().unwrap_or(f);
    let stem = n.rsplit_once('.').map_or(n, |(a, _)| a);
    format!("{stem}.anim_pc")
}

/// Parse the cutscene `.xtbl` (editor save v182).
pub(crate) fn parse_def(xml: &[u8]) -> anyhow::Result<CsDef> {
    let root = sr_formats::sr2_tables::parse_xml(xml).map_err(|e| anyhow::anyhow!("xtbl: {e}"))?;
    let cs = root.at("Table/Cutscene").or_else(|| root.at("Cutscene")).ok_or_else(|| anyhow::anyhow!("no <Cutscene>"))?;
    let mut d = CsDef { name: cs.get("Name").unwrap_or("").to_string(), soundtrack: cs.get("Soundtrack").unwrap_or("").to_string(), ..Default::default() };
    if let Some(c) = cs.child("Chunks") {
        for e in &c.children { if e.name.to_ascii_lowercase().starts_with("chunk") && !e.text().is_empty() { d.chunks.push(e.text().to_string()); } }
    }
    if let Some(c) = cs.child("Characters") {
        for e in c.children_named("Character") {
            d.chars.push(CsChar { name: e.get("Name").unwrap_or("").to_string(), mesh: e.get("CharMesh").unwrap_or("").to_string(), variant: e.get("Variant").unwrap_or("").to_string() });
        }
    }
    // cutboat82: scene vehicles (TSSP01-02: the yacht the player + Carlos ride; was ignored -> invisible boat)
    if let Some(c) = cs.child("Vehicles") {
        for e in c.children_named("Vehicle") {
            d.vehicles.push(CsChar { name: e.get("Name").unwrap_or("").to_string(), mesh: e.get("VehicleMesh").unwrap_or("").to_string(), variant: e.get("Variant").unwrap_or("").to_string() });
        }
    }
    if let Some(sh) = cs.child("Shots") {
        for s in sh.children_named("Shot") {
            let mut shot = CsShot { name: s.get("Name").unwrap_or("").into(), slate: s.get("SlateName").unwrap_or("").into(), frames: s.f32("DefinedShotLength").unwrap_or(0.0), actors: vec![ActorShot::default(); d.chars.len()], audios: Vec::new(), vehicles: vec![ActorShot::default(); d.vehicles.len()] };
            if let Some(cc) = s.child("Characters") {
                for c in cc.children_named("Character") {
                    let Some(i) = d.chars.iter().position(|x| x.name.eq_ignore_ascii_case(c.get("Name").unwrap_or(""))) else { continue };
                    let a = &mut shot.actors[i];
                    a.present = true;
                    a.pos = c.get("Pos").map_or(Vec3::ZERO, vec3s);
                    a.orient_y = c.f32("OrientY").unwrap_or(0.0);
                    a.hide = c.bool("Options/HideChar").unwrap_or(false);
                    a.item96 = c.str("Options/Item").map(|v| v.trim().to_string()).filter(|v| !v.is_empty()); // cut96
                    a.item96l = c.str("Options/ItemLeft").map(|v| v.trim().to_string()).filter(|v| !v.is_empty()); // gun99b
                    if let Some(an) = c.at("Animations/Animation") {
                        a.clip = an.str("Filename").map(clip_member);
                        a.start_frame = an.f32("StartFrame").unwrap_or(0.0);
                    }
                }
            }
            // cutboat82: per-shot vehicle entries (Pos, OrientY, Options/HideChar, Animations/Animation)
            if let Some(vv) = s.child("Vehicles") {
                for c in vv.children_named("Vehicle") {
                    let Some(i) = d.vehicles.iter().position(|x| x.name.eq_ignore_ascii_case(c.get("Name").unwrap_or(""))) else { continue };
                    let a = &mut shot.vehicles[i];
                    a.present = true;
                    a.pos = c.get("Pos").map_or(Vec3::ZERO, vec3s);
                    a.orient_y = c.f32("OrientY").unwrap_or(0.0);
                    a.hide = c.bool("Options/HideChar").unwrap_or(false);
                    if let Some(an) = c.at("Animations/Animation") {
                        a.clip = an.str("Filename").map(clip_member);
                        a.start_frame = an.f32("StartFrame").unwrap_or(0.0);
                    }
                }
            }
            if let Some(au) = s.child("Audios") {
                for a in au.children_named("Audio") {
                    if let Some(k) = a.str("Subtitle") { shot.audios.push(CsAudio { delay: a.f32("DelayBefore").unwrap_or(0.0), key: k.into(), dur: a.f32("SubtitleDuration").unwrap_or(60.0) }); }
                }
            }
            if let Some(op) = s.child("Options") {
                for o in op.children_named("Option") {
                    match o.get("Name").unwrap_or("") {
                        "Level Object Hide" => if let Some(v) = o.str("String") && !d.hides.iter().any(|h| h == v) { d.hides.push(v.into()) },
                        "Player Outfit" => if let Some(v) = o.str("String") { d.player_outfit = Some(v.into()) },
                        "Level Lights" => d.level_lights = o.bool("Enabled"),
                        _ => {}
                    }
                }
            }
            fx97::parse97(s, d.shots.len(), &mut d.fx97); // bottle97
            d.shots.push(shot);
        }
    }
    if let Some(nv) = cs.child("Navpoints") { // cutcam82
        for n in nv.children_named("Navpoint") {
            let v = Vec3::new(n.f32("Pos/X").unwrap_or(0.0), n.f32("Pos/Y").unwrap_or(0.0), n.f32("Pos/Z").unwrap_or(0.0));
            if let Some(nm) = n.get("Name") && v.is_finite() { d.navs82.insert(nm.to_ascii_lowercase(), v); }
            if let Some(nm) = n.get("Name") && let Some(f) = n.f32("FiddleOrient") && f.is_finite() && f.abs() > 1e-3 { d.fiddle83.insert(nm.to_ascii_lowercase(), f); } // cut83
        }
    }
    anyhow::ensure!(!d.shots.is_empty(), "cutscene {} has no shots", d.name);
    Ok(d)
}

/// cutcam82: STILWATER_CUTCAM82 (default ON, =0 = old): the csc camera keys are in the cutscene's scene coords, the slate
/// navpoint sits at <Navpoints><Navpoint><Pos> N in that space and the chunk slate record is the navpoint's world spot, so the
/// camera goes to slate + (cam - N) (actors/vehicles stay slate + Pos: their Pos is already navpoint-relative). VERIFIED
/// retail TSSP01-02: N = (0,-1.498,0), actors Pos.y +1.498; without it the camera sat 1.5 m under the actors' heads (feet shots)
/// and under the sea in shots 1/7. N = 0 (TSSP01-01, most scenes) = no change.
pub(crate) fn cutcam82_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CUTCAM82").map_or(true, |v| v.trim() != "0"))
}

/// intro86e: STILWATER_INTRO86 (default ON, =0 old): retail new-game order NEW GAME > SR2 -> TSSP-INTRO2 (prison hospital
/// 'You'll never guess who's awake' / 'You're shitting me') -> player creation -> tss01 (TSSP01-01).
/// fix86g: STILWATER_FIX86G (default ON, =0 old clamped frame-dt clock).
pub(crate) fn fix86g_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_FIX86G").is_ok_and(|v| v.trim() == "0"))
}

pub(crate) fn intro86_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_INTRO86").map_or(true, |v| v.trim() != "0"))
}

/// intro86e: the cutscene's light set xtbl: retail `<Cutscene><SceneLightset>` (a path, e.g. TSSP-INTRO2 ->
/// `...\\cutscene_light_sets\\TSSP-Intro-02-lightset.xtbl`, VERIFIED) when set and present, else `<NAME>-Lightset.xtbl`
/// (old name rule; TSSP-INTRO2 then had 0 lights).
pub(crate) fn read_lightset86(inst: &sr_formats::sr2_tables::Sr2Install, up: &str, xtbl: &[u8]) -> Option<Vec<u8>> {
    if intro86_on() {
        let s = String::from_utf8_lossy(xtbl);
        if let Some(p) = s.split("<SceneLightset>").nth(1).and_then(|r| r.split("</SceneLightset>").next()) {
            let f = p.trim().rsplit(['\\', '/']).next().unwrap_or("").trim();
            if !f.is_empty() && let Some(d) = inst.read(f) { return Some(d); }
        }
    }
    inst.read(&format!("{up}-Lightset.xtbl"))
}

/// LE `.csc_pc` v4 camera (SR1 csc.rs layout, little-endian, key count = plain u32; VERIFIED on tssp01-01).
pub(crate) fn parse_csc_le(data: &[u8]) -> anyhow::Result<CameraTrack> {
    let u32_ = |at: usize| data.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or_else(|| anyhow::anyhow!("csc truncated at {at:#x}"));
    let f32_ = |at: usize| u32_(at).map(f32::from_bits);
    let i16_ = |at: usize| data.get(at..at + 2).map(|b| i16::from_le_bytes([b[0], b[1]])).ok_or_else(|| anyhow::anyhow!("csc truncated at {at:#x}"));
    anyhow::ensure!(data.len() >= 8 && u16::from_le_bytes([data[0], data[1]]) == 4, "csc_pc: not version 4");
    let n = u16::from_le_bytes([data[2], data[3]]) as usize;
    anyhow::ensure!(n > 0 && n < 512, "csc_pc: {n} shots");
    let mut cur = 8 + u32_(4)? as usize;
    let mut raw = Vec::new();
    let mut bounds = Vec::new();
    for s in 0..n {
        let mut ch = [(0usize, 0usize, 0usize); 8];
        for c in ch.iter_mut() {
            *c = (u32_(cur)? as usize, u32_(cur + 4)? as usize, u32_(cur + 8)? as usize);
            anyhow::ensure!(c.0 < 100_000, "csc_pc key count");
            cur += 12;
        }
        if s + 1 < n { bounds.push((f32_(cur)?, f32_(cur + 4)?)); cur += 8; }
        raw.push(ch);
    }
    let mut shots = Vec::new();
    for (i, ch) in raw.iter().enumerate() {
        let start = if i == 0 { 0.0 } else { bounds[i - 1].0 };
        let fs = |o: usize, k: usize| (0..k).map(|j| f32_(o + 4 * j)).collect::<anyhow::Result<Vec<f32>>>();
        let mut end = if i < bounds.len() { bounds[i].0 } else if i > 0 { bounds[i - 1].1 } else { 0.0 };
        // intro86e: a single-shot csc (retail TSSP-INTRO2: 1 shot, 70.4 s) has no shot bounds -> end was 0 (duration 0,
        // '0.00 s camera'). The shot then lasts to its last position/rotation key (VERIFIED keys 0..70.40 s).
        if n == 1 && intro86_on() { end = end.max(fs(ch[0].2, ch[0].0).ok().and_then(|v| v.last().copied()).unwrap_or(0.0)).max(fs(ch[1].2, ch[1].0).ok().and_then(|v| v.last().copied()).unwrap_or(0.0)); }
        let (pc, pv, pt) = ch[0];
        let (rc, rv, rt) = ch[1];
        let (fc, fv, ft) = ch[2];
        let pvals = fs(pv, pc * 3)?;
        let pos = Channel { times: fs(pt, pc)?, values: pvals.chunks_exact(3).map(|v| Vec3::new(v[0], v[1], v[2])).collect() };
        let mut rvals = Vec::new();
        for k in 0..rc {
            let q = |j: usize| i16_(rv + k * 8 + j * 2).map(|v| v as f32 / 16384.0);
            rvals.push(Quat::from_xyzw(q(0)?, q(1)?, q(2)?, q(3)?).normalize());
        }
        let rot = Channel { times: fs(rt, rc)?, values: rvals };
        let fov = Channel { times: fs(ft, fc)?, values: fs(fv, fc)? };
        anyhow::ensure!(!pos.values.is_empty(), "csc_pc shot {i}: no position keys");
        shots.push(Shot { start, end: end.max(start), pos, rot, fov });
    }
    let duration = shots.last().map_or(0.0, |s| s.end);
    Ok(CameraTrack { shots, duration })
}

/// SR2 `.le_strings` table (wear52 layout) -> hash -> text.
pub(crate) fn load_le_strings(d: &[u8], out: &mut HashMap<u32, String>) {
    let u32le = |o: usize| d.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if u32le(0) != Some(0xa84c_7f73) { return; }
    let nb = d.get(6..8).map_or(0, |b| u16::from_le_bytes([b[0], b[1]])) as usize;
    for b in 0..nb {
        let (Some(n), Some(off)) = (u32le(12 + 8 * b), u32le(16 + 8 * b)) else { break };
        for k in 0..n as usize {
            let Some(o) = u32le(off as usize + 4 * k).map(|o| o as usize) else { break };
            let Some(h) = d.get(o..o + 4).map(|x| u32::from_be_bytes([x[0], x[1], x[2], x[3]])) else { continue };
            let mut u = Vec::new();
            let mut e = o + 4;
            while let Some(c) = d.get(e..e + 2).map(|x| u16::from_be_bytes([x[0], x[1]])) { if c == 0 { break; } u.push(c); e += 2; }
            out.insert(h, String::from_utf16_lossy(&u));
        }
    }
}

/// Slate records in a `.chunk_pc` (VERIFIED on sr2_intsrmisprison.chunk_pc @1580716 'slate_prison_hospital'):
/// [pos 3 f32][3x3 f32 orientation rows][u32 name length incl. NUL][name], game space
/// (prison hospital = 1632.178 32.033 -1066.601, identity). Returns name (lowercase) -> (pos, yaw).
pub(crate) fn chunk_slates(d: &[u8], out: &mut HashMap<String, (Vec3, f32)>) {
    let lo = d.to_ascii_lowercase();
    let mut i = 0;
    while let Some(k) = lo[i..].windows(6).position(|w| w == b"slate_") {
        let at = i + k;
        i = at + 6;
        if at < 52 { continue; }
        let end = d[at..].iter().position(|&c| c == 0).map_or(at, |e| at + e);
        let len = u32::from_le_bytes(d[at - 4..at].try_into().unwrap()) as usize;
        let names96 = crate::sr2_odd96::slate_names(d, at, end, len); // odd96: one record may carry several NUL-separated names (sr2_chunk136 slate_courthouse)
        if names96.is_none() && (len != end - at + 1 || len > 64) { continue; }
        let f = |o: usize| f32::from_le_bytes(d[o..o + 4].try_into().unwrap());
        let b = at - 4 - 48;
        let pos = Vec3::new(f(b), f(b + 4), f(b + 8));
        let m: Vec<f32> = (0..9).map(|j| f(b + 12 + 4 * j)).collect();
        let det = m[0] * (m[4] * m[8] - m[5] * m[7]) - m[1] * (m[3] * m[8] - m[5] * m[6]) + m[2] * (m[3] * m[7] - m[4] * m[6]);
        if !pos.is_finite() || pos.abs().max_element() > 1e5 || (det - 1.0).abs() > 0.05 { continue; }
        // GUESSED: yaw from the third row (forward); identity in every record seen so far
        let yaw = m[6].atan2(m[8]);
        let name = String::from_utf8_lossy(&d[at..end]).to_ascii_lowercase();
        if let Some(ns) = names96 { for n in ns { out.entry(n).or_insert((pos, yaw)); } continue; } // odd96
        out.entry(name).or_insert((pos, yaw));
    }
}

/// Instance origins of a `.chunk_pc` (same walk as sr2_chunk::decode up to the 96-byte instance table).
pub(crate) fn chunk_instance_positions(d: &[u8]) -> Vec<Vec3> {
    let w = |o: usize| d.get(o..o + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()) as usize);
    let f = |o: usize| d.get(o..o + 4).map_or(f32::NAN, |b| f32::from_le_bytes(b.try_into().unwrap()));
    let mut pos = 256;
    let n = w(pos);
    pos += 4 + n * 4;
    for _ in 0..n { match d.get(pos..).and_then(|r| r.iter().position(|&c| c == 0)) { Some(e) => pos += e + 1, None => return Vec::new() } }
    pos = (pos + 15) & !15;
    let (models, ni) = (w(pos), w(pos + 4));
    pos += 32 + models * 24;
    pos = (pos + 15) & !15;
    if pos + ni * 96 > d.len() { return Vec::new(); }
    (0..ni).map(|k| { let o = pos + k * 96; Vec3::new(f(o), f(o + 4), f(o + 8)) }).collect()
}

/// sr2story55: level objects by name in a `.chunk_pc` (VERIFIED on sr2_intsrmisprison): 80-byte records
/// [u32 index][u32 0][u32 -1][u32 -1][bbox min 3 f32][f32][bbox max 3 f32][f32][u32 0][u32 vcrc(name)]...;
/// the drawn instance is index + 1 (its origin lies in the bbox: hospital_bed_A04 118 -> 119, accordion_divider_A03
/// 1529 -> 1530). Returns (name, instance) for every name found whose instance origin is inside the bbox (+0.25 m).
pub(crate) fn chunk_hide_instances(d: &[u8], names: &[String]) -> Vec<(String, usize)> {
    let inst = chunk_instance_positions(d);
    let u = |o: usize| u32::from_le_bytes(d[o..o + 4].try_into().unwrap());
    let f = |o: usize| f32::from_le_bytes(d[o..o + 4].try_into().unwrap());
    let mut out = Vec::new();
    for n in names {
        let h = sr_formats::sr2_charmesh::sr2_name_crc(n).to_le_bytes();
        let mut i = 0;
        while let Some(k) = d[i..].windows(4).position(|x| x == h) {
            let at = i + k;
            i = at + 1;
            if at < 52 || at % 4 != 0 { continue; }
            let o = at - 52;
            // sr2mission57: header words 2/3 are not always 0/-1 (Hos_KartA03 in sr2_intsrmisprison02: [91][0x104][0x5a][-1], drawn 92
            // inside its bbox); the bbox test below decides. STILWATER_SR2MISSION57=0 = old strict header test.
            let strict = !crate::sr2_mission::on57();
            if u(o + 12) != u32::MAX || (strict && (u(o + 4) != 0 || u(o + 8) != u32::MAX)) { continue; }
            let (lo, hi) = (Vec3::new(f(o + 16), f(o + 20), f(o + 24)) - 0.25, Vec3::new(f(o + 32), f(o + 36), f(o + 40)) + 0.25);
            let idx = u(o) as usize + 1;
            match inst.get(idx) {
                Some(p) if p.cmpge(lo).all() && p.cmple(hi).all() => out.push((n.clone(), idx)),
                p => log::warn!("sr2story55: hide {n}: instance {idx} at {p:?} not in bbox {lo:?}..{hi:?}"),
            }
        }
    }
    out
}

/// Slate world placement (game space) from the chunk slate records; STILWATER_SR2_CS_SLATE='x y z yaw_deg' overrides.
fn slate_in(slates: &HashMap<String, (Vec3, f32)>, name: &str) -> (Vec3, f32) {
    if let Some(f) = std::env::var("STILWATER_SR2_CS_SLATE").ok().map(|v| v.split_whitespace().filter_map(|x| x.parse::<f32>().ok()).collect::<Vec<_>>()) && f.len() >= 3 {
        return (Vec3::new(f[0], f[1], f[2]), f.get(3).copied().unwrap_or(0.0).to_radians());
    }
    slates.get(&name.to_ascii_lowercase()).copied().unwrap_or((Vec3::ZERO, 0.0))
}

fn engine(v: Vec3) -> Vec3 { Vec3::new(-v.x, v.y, v.z) }

/// curtain63: STILWATER_CURTAIN63=0 = old (prop actors culled by their bind-pose box). Default ON.
/// story66: STILWATER_CSROOT66 (default ON, =0 = old): SR2 clips are in place (pelvis stays at x/z 0) and carry the move in the
/// clip HEADER root motion (sr2_anim root_motion_translation / rotation). Cutscene actors now get it, linear over the clip
/// (GUESSED: no per-key root curve). VERIFIED story66_probe: TSSP01-01 shot 2 CINF (nurse) T (-0.81 0 4.75) = she walks
/// 4.8 m away; before she walked on the spot by the bed (USER s66 item 2 'nurse stuck'). Shot 1 CINF T (0.45 0 -0.05)
/// = shot 2 start pos - shot 1 start pos (0.47, -0.02) -> T is game-space metres at the actor's orientation.
fn csroot66_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CSROOT66").map_or(true, |v| v.trim() != "0"))
}

fn curtain63_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CURTAIN63").map_or(true, |v| v.trim() != "0"))
}

/// sr2mission57: light-set lights of the last cutscene frame (engine slate origin, lights).
static LAST_LIGHTS57: std::sync::Mutex<Option<(Vec3, [sr_render::PointLight; sr_render::PointLight::MAX])>> = std::sync::Mutex::new(None);
pub(crate) fn last_lights57() -> Option<(Vec3, [sr_render::PointLight; sr_render::PointLight::MAX])> { LAST_LIGHTS57.lock().ok().and_then(|g| *g) }

/// Light-set light (`<NAME>-Lightset.xtbl`), slate-local game space.
#[derive(Clone, Debug)]
pub(crate) struct CsLight {
    pub name: String,
    pub slate: String,
    pub pos: Vec3,
    pub color: Vec3,
    pub mult: f32,
    pub atten: (f32, f32),
    pub level: bool,
    pub character: bool,
}

pub(crate) fn parse_lightset(xml: &[u8]) -> Vec<CsLight> {
    let mut out = Vec::new();
    let Ok(root) = sr_formats::sr2_tables::parse_xml(xml) else { return out };
    root.walk(&mut |e, _| {
        if !e.name.eq_ignore_ascii_case("Light") || e.child("Position").is_none() { return; }
        let at = e.get("Attenuation").map_or(Vec3::ZERO, |a| { let f: Vec<f32> = a.split_whitespace().filter_map(|x| x.parse().ok()).collect(); Vec3::new(f.first().copied().unwrap_or(0.0), f.get(1).copied().unwrap_or(3.0), 0.0) });
        out.push(CsLight { name: e.get("Name").unwrap_or("").into(), slate: e.get("Slate_Name").unwrap_or("").into(), pos: e.get("Position").map_or(Vec3::ZERO, vec3s), color: e.get("Color").map_or(Vec3::ONE, vec3s), mult: e.f32("Multiplier").unwrap_or(1.0), atten: (at.x, at.y), level: e.i32("LightLevel").unwrap_or(1) != 0, character: e.i32("LightCharacter").unwrap_or(1) != 0 });
    });
    out
}

enum Msg {
    Def(Box<CsDef>, Box<CameraTrack>, HashMap<u32, String>, Vec<CsLight>, HashMap<String, (Vec3, f32)>),
    Rig(Vec<Box<sr_anim::Rig>>, HashMap<String, Sr2Clip>),
    Body(usize, Option<Box<crate::sr2_peds::CpuBody>>),
    Failed(String),
    Hidden(HashMap<String, std::collections::HashSet<usize>>),
    Lips60(usize, Box<crate::sr2_lips60::FaceRig>), // sr2lips60
    LipClips60(HashMap<String, Vec<sr_anim::sr2_anim::Sr2Morph>>), // sr2lips60
    Veh82(usize, Option<Box<crate::drive::CarData>>), // cutboat82: scene vehicle mesh (flow62 load62, retail Variant)
    VehClips82(HashMap<String, sr_anim::sr2_anim::Sr2Anim>), // cutboat82: vehicle clips (1 root track)
    Pts83(usize, Vec<(String, Vec3)>), // cut83: scene vehicle car_pc points (engine car space; splash_back / splash_front for the wake)
    Item96(String, Option<Box<crate::sr2_peds::CpuBody>>), // cut96: held item mesh (lower-case item name)
}

struct Actor {
    body: Option<crate::sr2_peds::GpuBody>,
    pals: Vec<Vec<Mat4>>,
    transform: Mat4,
    visible: bool,
    /// pelvis world position (diag)
    pelvis: Option<Vec3>,
    pending: bool,
    lips60: Option<Box<crate::sr2_lips60::FaceRig>>, // sr2lips60
    item96: Option<(String, Mat4)>, // cut96: held item (lower-case name) + its world matrix this frame
    item96l: Option<(String, Mat4)>, // gun99b: left-hand item
}

/// sr2story55: a playing SR2 cutscene (loader thread + clock + camera + actors + subtitles).
pub(crate) struct Sr2Cutscene {
    pub name: String,
    rx: Receiver<Msg>,
    def: Option<Box<CsDef>>,
    cam: Option<Box<CameraTrack>>,
    strings: HashMap<u32, String>,
    rigs: Vec<Box<sr_anim::Rig>>,
    lights: Vec<CsLight>,
    slates: HashMap<String, (Vec3, f32)>,
    hidden: Option<HashMap<String, std::collections::HashSet<usize>>>,
    clips: HashMap<String, Sr2Clip>,
    actors: Vec<Actor>,
    pub t: f32,
    pub playing: bool,
    pub done: bool,
    pub error: Option<String>,
    last_shot: Option<usize>,
    load_t: f32,
    vox57: Option<crate::sr2_audio::Sr2CsVoice>, // sr2audio57: SR2 cutscene dialogue
    morphs60: HashMap<String, Vec<sr_anim::sr2_anim::Sr2Morph>>, // sr2lips60: clip -> retail face morph tracks
    veh82: Vec<Veh82>, // cutboat82
    vclips82: HashMap<String, sr_anim::sr2_anim::Sr2Anim>, // cutboat82
    last_shot82: Option<usize>, // cutboat82
    clk86: Option<(f32, std::time::Instant, std::time::Instant, std::time::Instant, f32)>, // fix86g: (t anchor, wall anchor, last frame, play start, t at play start)
    items96: HashMap<String, crate::sr2_peds::GpuBody>, // cut96
    id96: Vec<Mat4>, // cut96: identity palette for the item parts (the world matrix is the instance transform)
}

impl Sr2Cutscene {
    pub(crate) fn start(name: &str) -> Self {
        let (tx, rx) = channel();
        let nm = name.to_string();
        let _ = std::thread::Builder::new().name("sr2story55".into()).spawn(move || {
            let t0 = std::time::Instant::now();
            let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { let _ = tx.send(Msg::Failed("no SR2 install".into())); return };
            let up = nm.to_ascii_uppercase();
            let lo = nm.to_ascii_lowercase();
            let Some(x) = inst.read(&format!("{up}.xtbl")).or_else(|| inst.read(&format!("{nm}.xtbl"))) else { let _ = tx.send(Msg::Failed(format!("{up}.xtbl not found"))); return };
            let def = match parse_def(&x) { Ok(d) => d, Err(e) => { let _ = tx.send(Msg::Failed(format!("{e:#}"))); return } };
            let cam = match inst.read(&format!("{lo}.csc_pc")).ok_or_else(|| anyhow::anyhow!("{lo}.csc_pc not found")).and_then(|d| parse_csc_le(&d)) { Ok(c) => c, Err(e) => { let _ = tx.send(Msg::Failed(format!("{e:#}"))); return } };
            let mut strings = HashMap::new();
            for f in ["voice_script_US.le_strings", "Voice_Script_US.le_strings"] { if let Some(d) = inst.read(f) { load_le_strings(&d, &mut strings); break; } }
            log::info!("sr2story55: cutscene {}: {} shots ({:.2} s camera, {} csc shots), chars {:?}, chunks {:?}, hides {:?}, {} subtitle strings", def.name, def.shots.len(), cam.duration, cam.shots.len(), def.chars.iter().map(|c| format!("{}={}/{}", c.name, c.mesh, c.variant)).collect::<Vec<_>>(), def.chunks, def.hides, strings.len());
            let chars = def.chars.clone();
            let Some(rig) = crate::sr2_peds::load_rig2() else { let _ = tx.send(Msg::Failed("no SR2 rig".into())); return };
            // per-actor rig: <CharMesh>_cha.xtbl <Rig><Filename> (props such as anim_cs_hospitalCurtain have their own)
            let rigs: Vec<sr_anim::Rig> = chars.iter().map(|c| {
                if c.mesh.is_empty() { return rig.clone(); }
                let rf = inst.xtbl(&format!("{}_cha", c.mesh)).ok().and_then(|x| x.records().first().and_then(|r| r.str("Rig/Filename").map(|s| s.to_string())));
                let stem = rf.as_deref().map(crate::sr2_wear::stem).unwrap_or_default();
                let stem = stem.trim_end_matches(".rigx").to_string();
                if stem.is_empty() || stem.eq_ignore_ascii_case("sr2_main_rig") { return rig.clone(); }
                match inst.read(&format!("{stem}.rig_pc")).map(|d| sr_anim::sr2_anim::parse_sr2_rig(&d)) {
                    Some(Ok(r)) => { log::info!("sr2story55: actor {} rig {stem} ({} bones)", c.name, r.bones.len()); r }
                    _ => { log::warn!("sr2story55: actor {} rig {stem}.rig_pc missing/bad, main rig", c.name); rig.clone() }
                }
            }).collect();
            let mut clips = HashMap::new();
            let mut morphs60: HashMap<String, Vec<sr_anim::sr2_anim::Sr2Morph>> = HashMap::new(); // sr2lips60
            let (mut bad, mut n) = (0, 0);
            for (i, r) in rigs.iter().enumerate() {
                let mut want: Vec<String> = def.shots.iter().filter_map(|s| s.actors.get(i).and_then(|a| a.clip.clone())).collect();
                want.sort();
                want.dedup();
                for c in &want {
                    n += 1;
                    let data = inst.read(c);
                    // sr2lips60: keep the clip's retail morph (face) tracks
                    if crate::sr2_lips60::on() && let Some(d) = data.as_ref() && let Ok(a) = sr_anim::sr2_anim::Sr2Anim::parse(d) && !a.morphs.is_empty() { morphs60.insert(c.to_ascii_lowercase(), a.morphs); }
                    match data.map(|d| Sr2Clip::parse(c, &d, r)) {
                        Some(Ok(k)) => { clips.insert(c.to_ascii_lowercase(), k); }
                        _ => bad += 1,
                    }
                }
            }
            log::info!("sr2story55: {} / {n} clips loaded ({bad} missing/failed) {:.1} s", clips.len(), t0.elapsed().as_secs_f32());
            let lights = read_lightset86(&inst, &up, &x).map(|d| parse_lightset(&d)).unwrap_or_default(); // intro86e: + retail <SceneLightset> name
            log::info!("sr2story55: light set {} lights ({} level, {} character)", lights.len(), lights.iter().filter(|l| l.level).count(), lights.iter().filter(|l| l.character).count());
            let mut slates = HashMap::new();
            let mut hidden: HashMap<String, std::collections::HashSet<usize>> = HashMap::new();
            for c in &def.chunks {
                if let Some(d) = inst.read(&format!("{c}.chunk_pc")) {
                    chunk_slates(&d, &mut slates);
                    let h = chunk_hide_instances(&d, &def.hides);
                    if !h.is_empty() { log::info!("sr2story55: {c}: hidden level objects {h:?}"); hidden.entry(c.clone()).or_default().extend(h.iter().map(|x| x.1)); }
                }
            }
            if std::env::var("STILWATER_SR2_CS_HIDES").is_ok_and(|v| v == "0") { hidden.clear(); }
            let _ = tx.send(Msg::Hidden(hidden));
            log::info!("sr2story55: slates {:?}", slates.iter().map(|(k, (p, y))| format!("{k} {:.3} {:.3} {:.3} yaw {:.1}", p.x, p.y, p.z, y.to_degrees())).collect::<Vec<_>>());
            let outfit64 = def.player_outfit.clone(); // fix64: OUTFIT64
            let vehs82 = def.vehicles.clone(); // cutboat82
            let items96: Vec<String> = if prop96::on() { let mut v: Vec<String> = def.shots.iter().flat_map(|s| s.actors.iter().flat_map(|a| a.item96.iter().chain(a.item96l.iter().filter(|_| prop96::on99())).map(|x| x.to_ascii_lowercase()))).collect(); v.sort(); /* gun99b: + ItemLeft */ v.dedup(); v } else { Vec::new() }; // cut96
            let vclips82: Vec<String> = { let mut v: Vec<String> = def.shots.iter().flat_map(|s| s.vehicles.iter().filter_map(|a| a.clip.clone())).collect(); v.sort(); v.dedup(); v }; // cutboat82
            if tx.send(Msg::Def(Box::new(def), Box::new(cam), strings, lights, slates)).is_err() { return; }
            let rig2 = rig.clone();
            let props63: Vec<bool> = rigs.iter().map(|r| r.find("Pelvis").or_else(|| r.find("pelvis")).is_none()).collect(); // curtain63
            if tx.send(Msg::Rig(rigs.into_iter().map(Box::new).collect(), clips)).is_err() { return; }
            log::info!("sr2lips60: {} clips with face morph tracks", morphs60.len()); // sr2lips60
            if !morphs60.is_empty() && tx.send(Msg::LipClips60(morphs60)).is_err() { return; } // sr2lips60
            for (i, c) in chars.iter().enumerate() {
                let b = if c.name == "#PLAYER#" {
                    crate::sr2_player::build_body(&crate::sr2_player::cutscene_look64(outfit64.as_deref())) // fix64: OUTFIT64 (retail 'Player Outfit')
                } else {
                    crate::sr2_peds::load_named_body(&rig2, &c.mesh, &c.variant, 0x5354_4f52 ^ i as u64)
                };
                // curtain63: prop actors (own rig, no Pelvis) with bb-standard materials: retail multiplies the diffuse by the
                // material colour consts_b[0..3] (as the world chunk path does, sr2_chunk material_draws) - the curtain is
                // blue-grey like the level accordion dividers, not raw offwhite.tga.
                let mut b = b;
                if curtain63_on() && props63.get(i).copied().unwrap_or(false) && let Some(b) = b.as_mut() {
                    for p in b.lods.iter_mut().flatten() {
                        for d in p.draws.iter_mut() {
                            if let Some(m) = d.sr2.as_mut() && m.shader_name.starts_with("bb-standard") && m.colour[..3].iter().all(|v| v.is_finite() && *v >= 0.0 && *v <= 2.0) && m.colour[..3] != [1.0; 3] {
                                // light86e: the colour as a linear multiplier (no ^2.2): navy (0.17 0.20 0.39)^2.2 stayed near black under the
                                // retail Char_Curtain_Fill01 pink (0.94 0.62 0.52 x2); linear gives the lilac curtain of the retail footage (GUESSED decode)
                                let t = if crate::sr2light60::on86() { [m.colour[0], m.colour[1], m.colour[2]] } else { [m.colour[0].powf(2.2), m.colour[1].powf(2.2), m.colour[2].powf(2.2)] };
                                m.tint = [m.tint[0] * t[0], m.tint[1] * t[1], m.tint[2] * t[2]];
                                d.tint = m.tint;
                            }
                        }
                    }
                    log::info!("curtain63: actor {} material colours applied", c.name);
                }
                log::info!("sr2story55: actor {} ({}/{}) body {}", c.name, c.mesh, c.variant, b.as_ref().map_or("MISSING".to_string(), |b| format!("{} ({} parts)", b.name, b.lods.first().map_or(0, |l| l.len()))));
                // sr2lips60: face rig from the character's retail morph bank(s)
                if crate::sr2_lips60::on() && let Some(b) = b.as_ref() && let Some(f) = crate::sr2_lips60::prepare(&inst, b, &crate::sr2_lips60::bank_names(b, &c.mesh), crate::sr2_peds::mirror51()) && tx.send(Msg::Lips60(i, Box::new(f))).is_err() { return; }
                if tx.send(Msg::Body(i, b.map(Box::new))).is_err() { return; }
            }
            if cutboat82_on() && !vehs82.is_empty() { // cutboat82: scene vehicles + their clips
                let mut vc = HashMap::new();
                for c in &vclips82 { match inst.read(c).map(|d| sr_anim::sr2_anim::Sr2Anim::parse(&d)) { Some(Ok(a)) => { vc.insert(c.to_ascii_lowercase(), a); } _ => log::warn!("cutboat82: vehicle clip {c} missing/bad") } }
                log::info!("cutboat82: {} vehicle clips loaded of {}", vc.len(), vclips82.len());
                if tx.send(Msg::VehClips82(vc)).is_err() { return; }
                for (i, v) in vehs82.iter().enumerate() {
                    crate::sr2_look81::set_variant(&v.mesh, Some(&v.variant)); // retail cutscene Variant (TSSP01-02 BOAT: Prison)
                    let r = crate::sr2_flow62::load62(&v.mesh.to_ascii_lowercase());
                    match &r { Ok(_) => log::info!("cutboat82: vehicle {} = {} ({}) loaded", v.name, v.mesh, v.variant), Err(e) => log::warn!("cutboat82: vehicle {} = {}: {e:#}", v.name, v.mesh) }
                    if let Ok(x) = &r && tx.send(Msg::Pts83(i, x.1.clone())).is_err() { return; } // cut83
                    if tx.send(Msg::Veh82(i, r.ok().map(|x| Box::new(x.0)))).is_err() { return; }
                }
            }
            for it in &items96 { let b = prop96::load_item(&inst, it); log::info!("cut96: {} item {it} {}", nm, if b.is_some() { "loaded" } else { "MISSING" }); if tx.send(Msg::Item96(it.clone(), b.map(Box::new))).is_err() { return; } } // cut96
            log::info!("sr2story55: cutscene loaded in {:.1} s", t0.elapsed().as_secs_f32());
        });
        Self { name: name.into(), rx, def: None, cam: None, strings: HashMap::new(), rigs: Vec::new(), lights: Vec::new(), slates: HashMap::new(), hidden: None, clips: HashMap::new(), actors: Vec::new(), t: 0.0, playing: false, done: false, error: None, last_shot: None, load_t: 0.0, vox57: None, morphs60: HashMap::new(), veh82: Vec::new(), vclips82: HashMap::new(), last_shot82: None, clk86: None, items96: HashMap::new(), id96: vec![Mat4::IDENTITY; 8] }
    }

    /// Level objects the scene hides: chunk -> instance indices (once known).
    pub(crate) fn hidden_instances(&self) -> HashMap<String, std::collections::HashSet<usize>> { self.hidden.clone().unwrap_or_default() }
    pub(crate) fn hides_ready(&self) -> bool { self.hidden.is_some() }

    /// Chunks the scene needs (interior + exterior), once the def is in.
    pub(crate) fn chunks(&self) -> Vec<String> { self.def.as_ref().map(|d| d.chunks.clone()).unwrap_or_default() }

    /// Scene slate world position (engine space), once known.
    pub(crate) fn focus(&self) -> Option<Vec3> {
        let d = self.def.as_ref()?;
        Some(engine(slate_in(&self.slates, &d.shots.first()?.slate).0))
    }

    fn shot_start(&self, i: usize) -> f32 {
        if let Some(c) = &self.cam && let Some(s) = c.shots.get(i) { return s.start; }
        self.def.as_ref().map_or(0.0, |d| d.shots.iter().take(i).map(|s| s.frames / FPS).sum())
    }

    fn shot_at(&self, t: f32) -> usize {
        if let Some(c) = &self.cam && let Some(i) = c.shot_at(t) { return i; }
        let d = self.def.as_ref().map_or(0, |d| d.shots.len());
        (0..d).rev().find(|&i| self.shot_start(i) <= t).unwrap_or(0)
    }

    pub(crate) fn duration(&self) -> f32 {
        self.cam.as_ref().map(|c| c.duration).filter(|d| *d > 0.0).unwrap_or_else(|| self.def.as_ref().map_or(0.0, |d| d.shots.iter().map(|s| s.frames / FPS).sum()))
    }

    fn receive(&mut self, renderer: &mut sr_render::Renderer) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Def(d, c, s, l, sl) => {
                    self.slates = sl;
                    self.lights = l;
                    self.actors = (0..d.chars.len()).map(|_| Actor { body: None, pals: Vec::new(), transform: Mat4::IDENTITY, visible: false, pelvis: None, pending: true, lips60: None, item96: None, item96l: None /* gun99b */ }).collect();
                    self.veh82 = if cutboat82_on() { (0..d.vehicles.len()).map(|_| Veh82 { model: None, pending: true, transform: Mat4::IDENTITY, visible: false, placed: false, pts83: Vec::new() }).collect() } else { Vec::new() }; // cutboat82
                    self.def = Some(d);
                    self.cam = Some(c);
                    self.strings = s;
                }
                Msg::Rig(r, c) => { self.rigs = r; self.clips = c; }
                Msg::Body(i, b) => {
                    if let Some(a) = self.actors.get_mut(i) {
                        a.pending = false;
                        if let Some(b) = b && let Some(g) = crate::sr2_peds::upload_body(renderer, *b) {
                            a.pals = g.lods[0].iter().map(|p| vec![Mat4::IDENTITY; p.slots.len()]).collect();
                            a.body = Some(g);
                        }
                    }
                }
                Msg::Hidden(h) => { self.hidden = Some(h); }
                Msg::Lips60(i, f) => { if let Some(a) = self.actors.get_mut(i) { a.lips60 = Some(f); } } // sr2lips60
                Msg::LipClips60(m) => { self.morphs60 = m; } // sr2lips60
                Msg::VehClips82(m) => { self.vclips82 = m; } // cutboat82
                Msg::Pts83(i, p) => { if let Some(v) = self.veh82.get_mut(i) { v.pts83 = p; } } // cut83
                Msg::Item96(n, b) => { if let Some(b) = b && let Some(g) = crate::sr2_peds::upload_body(renderer, *b) { self.items96.insert(n, g); } } // cut96
                Msg::Veh82(i, b) => { // cutboat82
                    if let Some(v) = self.veh82.get_mut(i) {
                        v.pending = false;
                        if let Some(mut b) = b { v.model = crate::drive::upload(renderer, &mut b); log::info!("cutboat82: vehicle {i} uploaded {}", v.model.is_some()); }
                    }
                }
                Msg::Failed(e) => { log::error!("sr2story55: cutscene {}: {e}", self.name); self.error = Some(e); self.done = true; }
            }
        }
    }

    /// fix86g: advance the clock with the wall clock (the soundtrack plays on the wall clock, so this is the audio clock).
    /// Retail SR2 cutscenes are paced by the streamed soundtrack (GUESSED from the engine design: audio stems + subtitle
    /// delays are authored in real seconds); a slow frame makes the picture skip ahead, it never slows the cutscene down.
    /// Re-anchors (old clamped step) after a gap > 1 s (pause / blocking load) or when someone else moved `t` (skip, CS_HOLD).
    fn clock86(&mut self, dt: f32) {
        let now = std::time::Instant::now();
        let p = self.t;
        match self.clk86 {
            Some((t0, a, last, p0, pt)) if (now - last).as_secs_f32() < 1.0 && (self.t - (t0 + (last - a).as_secs_f32())).abs() < 0.05 => {
                self.t = t0 + (now - a).as_secs_f32();
                self.clk86 = Some((t0, a, now, p0, pt));
            }
            c => {
                if let Some((_, _, last, _, _)) = c { log::info!("fix86g: cutscene {} clock re-anchor at {:.2} (frame gap {:.2} s)", self.name, self.t, (now - last).as_secs_f32()); }
                self.t += dt.clamp(0.0, 1.0 / 15.0);
                let (p0, pt) = c.map_or((now, self.t), |c| (c.3, c.4));
                self.clk86 = Some((self.t, now, now, p0, pt));
            }
        }
        self.clock86_log(p);
    }

    /// fix86g: cutscene clock projected to this instant (wall clock mode, anchored and not moved by someone else), else `t`.
    fn t_now86(&self) -> f32 {
        if !fix86g_on() || !self.playing || self.done { return self.t; }
        match self.clk86 {
            Some((t0, a, last, _, _)) if (std::time::Instant::now() - last).as_secs_f32() < 1.0 && (self.t - (t0 + (last - a).as_secs_f32())).abs() < 0.05 => (t0 + a.elapsed().as_secs_f32()).min(self.duration()),
            _ => self.t,
        }
    }

    /// fix86g: diagnostic, every 10 s of cutscene time: cutscene clock vs wall clock since PLAY (both clock modes).
    fn clock86_log(&mut self, prev: f32) {
        let now = std::time::Instant::now();
        let c = *self.clk86.get_or_insert((self.t, now, now, now, self.t));
        if !fix86g_on() { self.clk86 = Some((c.0, c.1, now, c.3, c.4)); }
        if (self.t / 10.0).floor() != (prev / 10.0).floor() || self.t >= self.duration() {
            let wall = (now - c.3).as_secs_f32();
            log::info!("fix86g: cutscene {} t {:.2} wall since play {:.2} (cs - wall {:+.2} s, clock {})", self.name, self.t - c.4, wall, self.t - c.4 - wall, if fix86g_on() { "wall/audio" } else { "old clamped dt" });
        }
    }

    /// story64 CSKIP64: skip the playing cutscene (Space; GUESSED key, retail SR2 lets the player skip cutscenes).
    /// Jumps the clock to the end, so the next update ends it the normal way (lights reset, voice stops, mission
    /// teleport after the cutscene). STILWATER_CSKIP64=0 = old (no skip).
    pub(crate) fn skip64(&mut self) -> bool {
        if std::env::var("STILWATER_CSKIP64").is_ok_and(|v| v.trim() == "0") || !self.playing || self.done { return false; }
        log::info!("story64: cutscene {} SKIPPED at {:.2} / {:.2} s", self.name, self.t, self.duration());
        self.t = self.duration();
        true
    }

    /// Per frame: load, advance the clock, pose actors. `ready_world` = the scene chunks are resident.
    pub(crate) fn update(&mut self, renderer: &mut sr_render::Renderer, ready_world: bool, dt: f32) {
        self.receive(renderer);
        let t_hook = self.t_now86(); // fix86g: the soundtrack is compared with the clock NOW, not last frame's t (a slow frame looked like drift)
        crate::sr2_audio::cs_hook(&mut self.vox57, self.def.as_ref().map(|d| d.soundtrack.as_str()), t_hook, self.playing, self.done); // sr2audio57
        if self.done { return; }
        if self.playing && let Some(ms) = std::env::var("STILWATER_FIX86G_QA_SLOW").ok().and_then(|v| v.trim().parse::<u64>().ok()) { std::thread::sleep(std::time::Duration::from_millis(ms)); } // fix86g QA only: simulate a slow frame rate in the cutscene
        let loaded = self.def.is_some() && !self.rigs.is_empty() && !self.actors.is_empty() && self.actors.iter().all(|a| !a.pending) && self.veh82.iter().all(|v| !v.pending); // cutboat82: + scene vehicles
        if !self.playing {
            self.load_t += dt;
            let wait: f32 = std::env::var("STILWATER_SR2_CS_WAIT").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0.0); // QA: hold before play
            if loaded && ready_world && self.hidden.is_some() && self.load_t >= wait {
                self.playing = true;
                self.t = std::env::var("STILWATER_SR2_CS_T0").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0.0);
                log::info!("sr2story55: cutscene {} PLAY ({:.2} s, load {:.1} s, {} actors with bodies)", self.name, self.duration(), self.load_t, self.actors.iter().filter(|a| a.body.is_some()).count());
            } else {
                return;
            }
        } else if fix86g_on() {
            self.clock86(dt); // fix86g: cutscene clock = wall/audio clock (was dt.clamp(0, 1/15) -> slow-motion + audio restarts at low fps)
        } else {
            let p = self.t;
            self.t += dt.clamp(0.0, 1.0 / 15.0);
            self.clock86_log(p);
        }
        // ride75 QA: STILWATER_SR2_CS_HOLD=<s> freezes the cutscene clock at that time (shots of one moment, e.g. the
        // tssp01-01 guards' shot for BODY73, independent of when the QA screenshots start). Unset = normal.
        if let Some(h) = std::env::var("STILWATER_SR2_CS_HOLD").ok().and_then(|v| v.trim().parse::<f32>().ok()) {
            if (self.t - h).abs() > 0.5 { log::info!("ride75 CS_HOLD: cutscene {} held at {h:.2} s (shot {})", self.name, self.shot_at(h)); }
            self.t = h;
        }
        if self.t >= self.duration() {
            self.done = true;
            renderer.lighting.local_lights = [sr_render::PointLight::default(); sr_render::PointLight::MAX];
            crate::sr2light60::end86(renderer); // light86e: give back the game TOD (level ambient / sun) + grade clock
            log::info!("sr2story55: cutscene {} END at {:.2} s", self.name, self.t);
            return;
        }
        self.pose();
        self.fx97_frame(renderer); // bottle97: cutscene effects
        self.pose82(); // cutboat82
        self.lips60_frame(renderer); // sr2lips60
        // light set: level lights (GUESSED mapping: radius = attenuation end, intensity = multiplier; STILWATER_SR2_CS_LIGHTS=0 off)
        let mut ll = [sr_render::PointLight::default(); sr_render::PointLight::MAX];
        if std::env::var("STILWATER_SR2_CS_LIGHTS").map_or(true, |v| v != "0") {
            let k: f32 = std::env::var("STILWATER_SR2_CS_LIGHTK").ok().and_then(|v| v.parse().ok()).unwrap_or(1.0);
            for (o, l) in ll.iter_mut().zip(self.lights.iter().filter(|l| l.level || l.character)) {
                let (origin, yaw) = slate_in(&self.slates, &l.slate);
                *o = sr_render::PointLight { position: engine(origin + Quat::from_rotation_y(yaw) * l.pos), color: l.color, radius: l.atten.1.max(0.5), intensity: l.mult * k };
            }
        }
        renderer.lighting.local_lights = ll;
        if crate::sr2light60::on() && std::env::var("STILWATER_SR2_CS_LIGHTS").map_or(true, |v| v != "0") { let sh = self.shot_at(self.t); let ss = self.def.as_ref().and_then(|d| d.shots.get(sh)).map_or(String::new(), |s| s.slate.clone()); let sl = &self.slates; crate::sr2light60::cutscene_frame(renderer, &self.name, sh, &ss, &self.lights, &|n| slate_in(sl, n)); } // sr2light60: retail level/character groups, per-shot LightsEnabled, exclusions, char ambient
        // sr2mission57: remember the scene lights for the mission after the cutscene (ward lighting)
        if crate::sr2_mission::on57() && let Some(l) = self.lights.first() {
            let (origin, _) = slate_in(&self.slates, &l.slate);
            if let Ok(mut g) = LAST_LIGHTS57.lock() { *g = Some((engine(origin), ll)); }
        }
    }

    fn pose(&mut self) {
        let Some(d) = self.def.as_deref() else { return };
        let shot = self.shot_at(self.t);
        let start = self.shot_start(shot);
        let Some(s) = d.shots.get(shot) else { return };
        let (origin, yaw) = slate_in(&self.slates, &s.slate);
        let mirror = crate::sr2_peds::mirror51();
        for (i, a) in self.actors.iter_mut().enumerate() {
            let Some(rig) = self.rigs.get(i).map(|r| &**r) else { continue };
            let pelvis = rig.find("Pelvis").or_else(|| rig.find("pelvis")).or(Some(0));
            let sh = &s.actors[i];
            a.visible = sh.present && !sh.hide && a.body.is_some()
                && !std::env::var("STILWATER_SR2_CS_HIDE").is_ok_and(|v| v.split(',').any(|x| x.trim().eq_ignore_ascii_case(&d.chars[i].name))); // QA: hide actors by name
            a.item96 = None; // cut96
            a.item96l = None; // gun99b
            if !a.visible { continue; }
            let Some(body) = a.body.as_ref() else { continue };
            let lt = self.t - start + sh.start_frame / FPS;
            let mut root66 = (Vec3::ZERO, 0.0f32); // story66: clip header root motion (game space offset, yaw) at this time
            let g = match sh.clip.as_ref().and_then(|c| self.clips.get(&c.to_ascii_lowercase())) {
                Some(k) => {
                    if csroot66_on() && k.duration() > 0.0 {
                        let p = (lt / k.duration()).clamp(0.0, 1.0);
                        root66 = (k.anim.root_motion_translation * p, k.anim.root_motion_rotation.to_euler(glam::EulerRot::YXZ).0 * p);
                        if let Some(r) = crate::look71::root_curve71(&k.anim, lt.clamp(0.0, k.duration())) { root66.0 = r; } // look71: per-key root curve (no glide)
                    }
                    k.sample(rig, lt.clamp(0.0, k.duration()))
                }
                None => sr_anim::sr2_pose::global_from_local(rig, &rig.bones.iter().map(|b| (Quat::IDENTITY, b.local_offset)).collect::<Vec<_>>()),
            };
            let mut skin = if mirror { sr_anim::sr2_pose::skin_matrices_mirror_x(rig, &g) } else { sr_anim::sr2_pose::skin_matrices(rig, &g) };
            // curtain63: props on their own rig (no Pelvis, e.g. anim_cs_hospitalCurtain) move far from their bind pose
            // (the curtain root turns 135 deg and slides 1.7 m), but the renderer frustum-culls skinned models by the
            // bind-pose box at the instance transform -> the curtain vanished in most shots. Fold the root bone's skin
            // matrix into the instance transform (same pixels, culling box now follows the root).
            let mut root63 = Mat4::IDENTITY;
            if curtain63_on() && rig.find("Pelvis").or_else(|| rig.find("pelvis")).is_none() && rig.bones.first().is_some_and(|b| b.parent.is_none())
                && let Some(r) = skin.first().copied() && r.determinant().abs() > 1e-6 {
                let inv = r.inverse();
                for m in skin.iter_mut() { *m = inv * *m; }
                root63 = r;
            }
            // intro86e: long single-shot scenes (TSSP-INTRO2, 71 s) keep the actors' walk in the clip's pelvis translation
            // (metres from the xtbl Pos) -> the renderer culled them by the bind box at the instance origin (empty rooms,
            // only the one-bone nightstick visible). Fold the pelvis displacement into the instance transform (same pixels).
            let mut root86 = Mat4::IDENTITY;
            if intro86_on() && root63 == Mat4::IDENTITY && let Some(p) = rig.find("Pelvis").or_else(|| rig.find("pelvis")) && let Some(m) = skin.get(p).copied() {
                let b = -rig.bones[p].inv_bind_translation;
                let bm = if mirror { Vec3::new(-b.x, b.y, b.z) } else { b };
                let dd = m.transform_point3(bm) - bm;
                if dd.is_finite() && dd.length() > 0.5 {
                    let ti = Mat4::from_translation(-dd);
                    for m in skin.iter_mut() { *m = ti * *m; }
                    root86 = Mat4::from_translation(dd);
                }
            }
            for (pal, p) in a.pals.iter_mut().zip(&body.lods[0]) {
                for (m, &b) in pal.iter_mut().zip(&p.slots) { *m = skin.get(b as usize).copied().unwrap_or(Mat4::IDENTITY); }
            }
            // GUESSED: OrientY degrees about +Y (all 0 in tssp01-01); slate yaw rotates the local frame.
            let rot = Quat::from_rotation_y(-(yaw + sh.orient_y.to_radians() + root66.1)); // story66: + root yaw
            let base = Mat4::from_rotation_translation(rot, engine(origin + Quat::from_rotation_y(yaw) * sh.pos + Quat::from_rotation_y(yaw + sh.orient_y.to_radians()) * root66.0)); // story66: + root motion
            a.transform = base * root63 * root86; // curtain63 // intro86e
            fx97::note98(i, rig, &g, mirror, &base, self.t); // fx98
            prop96::gun99_log(&d.chars[i].name, self.t, rig, &g, &base); // gun99: evidence (STILWATER_GUN99_LOG=1)
            if prop96::on() && let Some(it) = sh.item96.as_ref() && let Some(pal) = prop96::hand96(rig, &g, mirror) { a.item96 = Some((it.to_ascii_lowercase(), base * pal)); } // cut96: held item at the r-hand tag
            if prop96::on99() && let Some(it) = sh.item96l.as_ref() && let Some(pal) = prop96::hand96l(rig, &g, mirror) { a.item96l = Some((it.to_ascii_lowercase(), base * pal)); } // gun99b: left-hand item at the l-hand tag
            if root63 != Mat4::IDENTITY && self.last_shot != Some(shot) {
                let w = |i: usize| g.get(i).map(|m| { let l = m.w_axis.truncate(); base.transform_point3(Vec3::new(-l.x, l.y, l.z)) });
                log::info!("curtain63: shot {} {} root {:?} col A01 {:?} E01 {:?} A07 {:?}", shot + 1, d.chars[i].name, w(0), w(1), w(5), w(31));
            }
            a.pelvis = pelvis.and_then(|p| g.get(p)).map(|m| { let l = m.w_axis.truncate(); base.transform_point3(Vec3::new(-l.x, l.y, l.z)) });
            crate::look71::foot_log71(&d.chars[i].name, self.t, rig, &g, &base); // look71: QA foot slide (STILWATER_LOOK71_FOOT=1)
        }
        if self.last_shot != Some(shot) {
            self.last_shot = Some(shot);
            let cam = self.camera();
            let vis: Vec<String> = self.actors.iter().enumerate().filter(|(_, a)| a.visible).map(|(i, a)| {
                let aim = match (cam, a.pelvis) { (Some((p, f, _, _)), Some(q)) => format!("{:.2}", f.dot((q - p).normalize_or_zero())), _ => "-".into() };
                let c = &d.shots[shot].actors[i];
                format!("{} clip {} pelvis {:?} aim {aim}", d.chars[i].name, c.clip.as_deref().unwrap_or("-"), a.pelvis.map(|p| (p * 100.0).round() / 100.0))
            }).collect();
            log::info!("sr2story55: shot {} '{}' t {:.2} cam {:?} visible {:?}", shot + 1, d.shots[shot].name, self.t, cam.map(|(p, f, fov, _)| ((p * 100.0).round() / 100.0, (f * 100.0).round() / 100.0, fov.round())), vis);
        }
    }

    // sr2lips60: retail clip morph curves -> actor face targets (upload only when the weights change)
    fn lips60_frame(&mut self, renderer: &sr_render::Renderer) {
        if self.morphs60.is_empty() { return; }
        let Some(d) = self.def.as_deref() else { return };
        let shot = self.shot_at(self.t);
        let start = self.shot_start(shot);
        let Some(s) = d.shots.get(shot) else { return };
        let dbg = std::env::var("STILWATER_SR2LIPS60_DEBUG").is_ok();
        for (i, a) in self.actors.iter_mut().enumerate() {
            let (Some(f), Some(body)) = (a.lips60.as_mut(), a.body.as_ref()) else { continue };
            if !a.visible { continue; }
            let sh = &s.actors[i];
            let lt = self.t - start + sh.start_frame / FPS;
            let key = sh.clip.as_ref().map(|c| c.to_ascii_lowercase());
            let w = match (key.as_ref().and_then(|k| self.morphs60.get(k)), key.as_ref().and_then(|k| self.clips.get(k))) {
                (Some(m), Some(k)) => {
                    let tps = if k.duration() > 0.0 { k.anim.ticks as f32 / k.duration() } else { 60.0 };
                    crate::sr2_lips60::weights_at(m, lt.clamp(0.0, k.duration()) * tps)
                }
                _ => Vec::new(),
            };
            if dbg { log::info!("sr2lips60 dbg t {:.2} {} clip {:?} active {} top {:?}", self.t, d.chars[i].name, key, w.len(), { let mut v = w.clone(); v.sort_by(|a, b| b.1.total_cmp(&a.1)); v.truncate(4); v.iter().map(|(h, x)| format!("{h:08x}:{x:.2}")).collect::<Vec<_>>() }); }
            f.set(w);
            let models: Vec<&sr_render::GpuModel> = body.lods[0].iter().map(|p| &p.model).collect();
            f.upload(renderer, &models);
        }
    }

    /// Camera (engine pos, forward, csc fov degrees, up) at the current time.
    pub(crate) fn camera(&self) -> Option<(Vec3, Vec3, f32, Vec3)> {
        let c = self.cam.as_deref()?;
        let d = self.def.as_deref()?;
        let smp = c.sample(self.t)?;
        let (origin, yaw) = slate_in(&self.slates, &d.shots.get(smp.shot).map_or("", |s| s.slate.as_str()));
        let q = Quat::from_rotation_y(yaw);
        let inv = std::env::var("STILWATER_SR2_CS_ROT").map_or(true, |v| v != "fwd");
        let r = if inv { smp.rot.inverse() } else { smp.rot };
        let f = engine(q * (r * Vec3::Z)).normalize_or(Vec3::NEG_Z);
        let up = engine(q * (r * Vec3::Y)).normalize_or(Vec3::Y);
        let slate = d.shots.get(smp.shot).map_or("", |s| s.slate.as_str()).to_ascii_lowercase();
        let nav = if cutcam82_on() { d.navs82.get(&slate).copied().unwrap_or(Vec3::ZERO) } else { Vec3::ZERO }; // cutcam82: scene -> navpoint-relative
        // cut83: turned slate navpoint (FiddleOrient): scene -> navpoint-local also un-rotates (position + view direction)
        let fid = if fiddle83_on() { d.fiddle83.get(&slate).copied().unwrap_or(0.0) } else { 0.0 };
        if fid != 0.0 {
            let qf = Quat::from_rotation_y(-fid.to_radians());
            let f = engine(q * (qf * (r * Vec3::Z))).normalize_or(Vec3::NEG_Z);
            let up = engine(q * (qf * (r * Vec3::Y))).normalize_or(Vec3::Y);
            return Some((engine(origin + q * (qf * (smp.pos - nav))), f, smp.fov.to_degrees().clamp(5.0, 120.0), up));
        }
        Some((engine(origin + q * (smp.pos - nav)), f, smp.fov.to_degrees().clamp(5.0, 120.0), up))
    }

    /// Put the cutscene camera into `cam` (FOV = horizontal, as SR1 scene25).
    pub(crate) fn apply_camera(&self, cam: &mut sr_render::FlyCamera) {
        if !self.playing { return; }
        if let Some((p, f, fov, up)) = self.camera() {
            cam.pos = p;
            cam.look_at(p + f);
            cam.fov_y_deg = crate::cutscene::Cutscene::fov_fit(fov);
            sr_render::set_view_up(Some(up));
        }
    }

    /// Current subtitle line.
    pub(crate) fn subtitle(&self) -> Option<String> {
        let d = self.def.as_deref()?;
        let shot = self.shot_at(self.t);
        let st = self.shot_start(shot);
        for a in &d.shots.get(shot)?.audios {
            let t0 = st + a.delay / FPS;
            if self.t >= t0 && self.t < t0 + a.dur / FPS {
                return Some(self.strings.get(&sr_formats::sr2_charmesh::sr2_name_crc(&a.key)).cloned().unwrap_or_else(|| format!("[{}]", a.key)));
            }
        }
        None
    }

    pub(crate) fn push<'a>(&'a self, out: &mut Vec<sr_render::EntityInstance<'a>>) {
        if !self.playing { return; }
        self.push82(out); // cutboat82
        self.push97(out); // bottle97: broken bottle stand-in
        for (slot, a) in self.actors.iter().enumerate() {
            if !a.visible { continue; }
            let Some(body) = a.body.as_ref() else { continue };
            let paint = if crate::sr2light60::on() { if crate::sr2light60::on86() { { let mut p = sr_render::actor_paint60(slot, 1.0); p[2] = 2.0; p } } else { sr_render::actor_paint60(slot, 1.0) } } else { [1.0; 3] }; // light86e: props too // sr2light60: actor slot for CharacterExclusions
            for (p, pal) in body.lods[0].iter().zip(&a.pals) {
                out.push(sr_render::EntityInstance { model: &p.model, transform: a.transform, palette: Some(pal), paint });
            }
            for (it, m) in a.item96l.iter() { if let Some(ib) = self.items96.get(it) && let Some(pals) = ib.lods.first() { for p in pals { out.push(sr_render::EntityInstance { model: &p.model, transform: *m, palette: Some(&self.id96[..p.slots.len().min(self.id96.len())]), paint }); } } } // gun99b: left-hand item
            if let Some((it, m)) = a.item96.as_ref() && let Some(ib) = self.items96.get(it) && let Some(pals) = ib.lods.first() { // cut96: held item
                for p in pals { out.push(sr_render::EntityInstance { model: &p.model, transform: *m, palette: Some(&self.id96[..p.slots.len().min(self.id96.len())]), paint }); }
            }
        }
    }

    /// Letterbox bars + subtitle (or a loading line).
    pub(crate) fn draw_ui(&self, out: &mut Vec<sr_ui::UiQuad>, font: &sr_ui::FontAtlas, w: f32, h: f32) {
        let bar = h * crate::cutscene::runtime::LETTERBOX;
        out.push(sr_ui::UiQuad::solid(0.0, 0.0, w, bar, [0.0, 0.0, 0.0, 1.0]));
        out.push(sr_ui::UiQuad::solid(0.0, h - bar, w, bar, [0.0, 0.0, 0.0, 1.0]));
        let line = if self.playing { self.subtitle() } else { Some(format!("Loading cutscene {} ...", self.name)) };
        if let Some(l) = line {
            let px = (h * 0.028).max(14.0);
            if cut83_on() { // cut83: wrap to 64% of the width (same share as the retail-HUD path), lines stacked upwards from the bar
                let k = px / font.font.height().max(1) as f32;
                let ls: Vec<String> = wrap83(&l, w * 0.64, |t| font.font.measure(t) * k).lines().map(str::to_string).collect();
                let n = ls.len() as f32;
                for (i, t) in ls.iter().enumerate() { sr_ui::text(out, font, t, w * 0.5, h - bar + bar * 0.25 - px * 1.15 * (n - 1.0 - i as f32), px, [1.0, 1.0, 1.0, 1.0], sr_ui::Align::Center); }
            } else {
            sr_ui::text(out, font, &l, w * 0.5, h - bar + bar * 0.25, px, [1.0, 1.0, 1.0, 1.0], sr_ui::Align::Center);
            }
        }
    }
}

/// cut83: STILWATER_CUT83=0 = old (subtitle lines not wrapped: long lines ran off both screen edges).
pub(crate) fn cut83_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| { let on = std::env::var("STILWATER_CUT83").map(|v| v != "0").unwrap_or(true); log::info!("cut83: STILWATER_CUT83 {}", if on { "ON" } else { "OFF" }); on })
}

/// cut83: STILWATER_CUT83_FIDDLE=0 = old camera for scenes whose slate navpoint is turned (FiddleOrient; TSSP02-01 bar shots
/// looked away from the actors).
pub(crate) fn fiddle83_on() -> bool { cut83_on() && std::env::var("STILWATER_CUT83_FIDDLE").map_or(true, |v| v.trim() != "0") }

/// cut83: STILWATER_CUT83_WAKE=0 = no wake / spray behind cutscene boats (needs CUT83 + SEA79).
fn wake83_on() -> bool { cut83_on() && std::env::var("STILWATER_CUT83_WAKE").map_or(true, |v| v.trim() != "0") }

/// cut83: subtitle wrap width in the 1280x720 vint doc space. Retail hud_msg.lua: Hud_msg_subtitle_text = { scale = 0.7,
/// wrap_width = 0 } "Needs to match subtitles.cpp" = the engine inserts the line breaks itself (VERIFIED from the lua); the
/// engine's width is not in the data (GUESSED 820 = 64% of the doc width, a bit wider than the HD help wrap 635).
/// STILWATER_CUT83_SUBW=<doc px> overrides.
pub(crate) fn subw83() -> f32 {
    static W: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *W.get_or_init(|| std::env::var("STILWATER_CUT83_SUBW").ok().and_then(|v| v.parse().ok()).filter(|w: &f32| *w > 50.0).unwrap_or(820.0))
}

/// cut83: greedy word wrap of `s` so no line is wider than `max_w`, measured by `measure` (existing '\n' kept).
pub(crate) fn wrap83(s: &str, max_w: f32, measure: impl Fn(&str) -> f32) -> String {
    let mut out: Vec<String> = Vec::new();
    for para in s.split('\n') {
        let mut cur = String::new();
        for word in para.split_whitespace() {
            let cand = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
            if !cur.is_empty() && measure(&cand) > max_w { out.push(std::mem::take(&mut cur)); cur = word.to_string(); } else { cur = cand; }
        }
        out.push(cur);
    }
    out.join("\n")
}

/// cut83: retail subtitle text (font thin_overlay at text_scale 0.7, doc space) wrapped to [`subw83`].
pub(crate) fn wrap_sub83(ui: &mut crate::sr2_vint::Ui, s: &str) -> String {
    if !cut83_on() { return s.to_string(); }
    let Some(f) = ui.font("thin_overlay") else { return s.to_string() };
    let w = wrap83(s, subw83(), |t| f.font.measure(t) * 0.7);
    thread_local! { static LAST83: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) }; }
    if w.contains('\n') && LAST83.with(|l| { let mut l = l.borrow_mut(); if *l == w { false } else { *l = w.clone(); true } }) { log::info!("cut83: subtitle wrapped to {} lines (width {:.0}): {:?}", w.lines().count(), subw83(), w); }
    w
}

/// cutboat82: STILWATER_CUTBOAT82=0 = old (cutscene <Vehicles> ignored: TSSP01-02 yacht invisible, riders sit on air).
pub(crate) fn cutboat82_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CUTBOAT82").map_or(true, |v| v.trim() != "0"))
}

/// cutboat82: one cutscene vehicle (retail <Vehicles> entry) drawn with the flow62 mission-vehicle mesh.
struct Veh82 {
    model: Option<crate::drive::CarModels>,
    pending: bool,
    transform: Mat4,
    visible: bool,
    /// placed at least once (absent from a later shot -> stays where it was, GUESSED; STILWATER_CUTBOAT82_KEEP=0 hides it)
    placed: bool,
    /// cut83: car_pc points (engine car space) for the sea79 wake / bow spray
    pts83: Vec<(String, Vec3)>,
}

/// cutboat82: vehicle clip root track at `lt` s -> (rotation, offset), slate-local game space. VERIFIED TSSP01-02 BOAT_1:
/// 1 track (bone 0), positions = path from the xtbl Pos (displacement == the riders' header root motion), rotation keys
/// conjugated like every SR2 track (sr_anim Track::rotation_at): conj -> nose along the travel direction.
fn track82(a: &sr_anim::sr2_anim::Sr2Anim, lt: f32) -> (Quat, Vec3) {
    let Some((_, t)) = a.tracks.first() else { return (Quat::IDENTITY, Vec3::ZERO) };
    let tick = lt.max(0.0) * sr_anim::anim::TICKS_PER_SECOND;
    fn at(times: &[u16], n: usize, tick: f32) -> Option<(usize, usize, f32)> {
        let n = n.min(times.len());
        if n == 0 { return None; }
        let j = times[..n].partition_point(|&x| (x as f32) <= tick);
        if j == 0 { return Some((0, 0, 0.0)); }
        if j >= n { return Some((n - 1, n - 1, 0.0)); }
        let (a, b) = (times[j - 1] as f32, times[j] as f32);
        Some((j - 1, j, if b > a { (tick - a) / (b - a) } else { 0.0 }))
    }
    let raw = std::env::var("STILWATER_CUTBOAT82_ROT").is_ok_and(|v| v.trim() == "raw"); // A/B knob
    let q = at(&t.rot_times, t.rotations.len(), tick).map_or(Quat::IDENTITY, |(i, j, f)| {
        let c = |q: Quat| if raw { q.normalize() } else { q.conjugate().normalize() };
        c(t.rotations[i]).slerp(c(t.rotations[j]), f).normalize()
    });
    let p = at(&t.pos_times, t.positions.len(), tick).map_or(Vec3::ZERO, |(i, j, f)| t.positions[i].lerp(t.positions[j], f));
    (q, p)
}

impl Sr2Cutscene {
    /// cutboat82: place the scene vehicles for the current shot (xtbl Pos/OrientY + clip root track, slate frame).
    fn pose82(&mut self) {
        if self.veh82.is_empty() { return; }
        let Some(d) = self.def.as_deref() else { return };
        let shot = self.shot_at(self.t);
        let start = self.shot_start(shot);
        let Some(s) = d.shots.get(shot) else { return };
        let (origin, yaw) = slate_in(&self.slates, &s.slate);
        let keep = std::env::var("STILWATER_CUTBOAT82_KEEP").map_or(true, |v| v.trim() != "0");
        let log_now = self.last_shot82 != Some(shot);
        for (i, v) in self.veh82.iter_mut().enumerate() {
            let Some(sh) = s.vehicles.get(i) else { continue };
            if !sh.present {
                v.visible = keep && v.placed && v.model.is_some();
                if log_now { log::info!("cutboat82: shot {} {} absent -> {}", shot + 1, d.vehicles[i].name, if v.visible { "kept at last pose" } else { "hidden" }); }
                continue;
            }
            v.visible = !sh.hide && v.model.is_some();
            let lt = self.t - start + sh.start_frame / FPS;
            let (q, off) = sh.clip.as_ref().and_then(|c| self.vclips82.get(&c.to_ascii_lowercase())).map_or((Quat::IDENTITY, Vec3::ZERO), |a| track82(a, lt.clamp(0.0, a.duration())));
            let ry = Quat::from_rotation_y(yaw + sh.orient_y.to_radians());
            let gpos = origin + Quat::from_rotation_y(yaw) * sh.pos + ry * off;
            let grot = ry * q;
            // game -> engine (X mirrored): position (-x, y, z), rotation conjugated by diag(-1,1,1) = (x, -y, -z, w); the
            // flow62 mesh is already mirrored (as xform62: yaw -> -yaw).
            v.transform = Mat4::from_rotation_translation(Quat::from_xyzw(grot.x, -grot.y, -grot.z, grot.w).normalize(), engine(gpos));
            v.placed = true;
            if log_now { log::info!("cutboat82: shot {} {} clip {:?} lt {:.2} game pos {:.2?} yaw {:.1} engine {:.2?} visible {}", shot + 1, d.vehicles[i].name, sh.clip, lt, gpos, grot.to_euler(glam::EulerRot::YXZ).0.to_degrees(), engine(gpos), v.visible); }
        }
        self.last_shot82 = Some(shot);
    }

    /// cutboat82 QA only: STILWATER_CUTBOAT82_CAM="dist,height,yaw_deg" orbits the camera around the first visible scene
    /// vehicle (yaw relative to its nose, 0 = looking at the bow from ahead) to check hull vs riders independent of the csc camera.
    pub(crate) fn qa_cam82(&self, cam: &mut sr_render::FlyCamera) {
        if !self.playing { return; }
        let Ok(v) = std::env::var("STILWATER_CUTBOAT82_CAM") else { return };
        let f: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        let (dist, h, yd) = (f.first().copied().unwrap_or(20.0), f.get(1).copied().unwrap_or(6.0), f.get(2).copied().unwrap_or(30.0));
        let Some(b) = self.veh82.iter().find(|v| v.visible) else { return };
        let c = b.transform.transform_point3(Vec3::new(0.0, 1.5, 0.0));
        let dir = b.transform.transform_vector3(Quat::from_rotation_y(yd.to_radians()) * Vec3::Z).with_y(0.0).normalize_or(Vec3::Z);
        let p = c + dir * dist + Vec3::Y * h;
        cam.pos = p;
        cam.look_at(c);
        sr_render::set_view_up(None);
    }

    /// cutboat82: draw the scene vehicles (body + any wheel/rotor parts at rest).
    fn push82<'a>(&'a self, out: &mut Vec<sr_render::EntityInstance<'a>>) {
        // cut83: sea79 wake + bow spray behind a moving scene boat (mission vehicles are not drawn during a cutscene, so their
        // last wake cards were frozen on screen -> cleared here). No extra hull bob/tilt: the retail vehicle clip already keys
        // the hull's y/pitch (TSSP01-02 BOAT_n), and the riders are placed separately (a procedural bob would slide them).
        if wake83_on() && crate::sr2_sea79::on() {
            crate::sr2_sea79::begin_draw();
            let shot = self.shot_at(self.t);
            for (i, v) in self.veh82.iter().enumerate() {
                if !v.visible || v.model.is_none() { continue; }
                let Some(c) = self.def.as_deref().and_then(|d| d.vehicles.get(i)) else { continue };
                if !c.mesh.to_ascii_lowercase().contains("boat") { continue; }
                let _ = crate::sr2_sea79::boat_draw(&format!("cs83_{}_{shot}", c.name), v.transform, &v.pts83, self.t, false); // per shot: no trail across a cut
            }
        }
        for (i, v) in self.veh82.iter().enumerate() {
            if !v.visible { continue; }
            let Some(m) = v.model.as_ref() else { continue };
            let kind = self.def.as_deref().and_then(|d| d.vehicles.get(i)).map_or(String::new(), |c| c.mesh.to_ascii_lowercase());
            let paint = if crate::sr2_flow62::boat79_on() { crate::sr2_cars::livery71_paint(&kind).unwrap_or([0.85; 3]) } else { [0.85; 3] };
            out.push(sr_render::EntityInstance { model: &m.body, transform: v.transform, palette: None, paint });
            for (_, rest, gm) in &m.wheels { out.push(sr_render::EntityInstance { model: gm, transform: v.transform * *rest, palette: None, paint }); }
        }
    }
}

#[cfg(test)]
mod tests {
    /// face99: RO10-02 actor slots per shot (retail xtbl), csc shot times, posed pelvis/head (game space) of every
    /// present actor at probe times, pairs closer than 0.7 m. Also dumps the xtbl to _engine_scratch/s99/face99/.
    #[test]
    #[ignore]
    fn face99_probe() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let sc = std::env::var("FACE99_SCENE").unwrap_or_else(|_| "RO10-02".into());
        let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../_engine_scratch/s99/face99");
        let _ = std::fs::create_dir_all(out);
        let x = inst.read(&format!("{sc}.xtbl")).unwrap();
        let _ = std::fs::write(format!("{out}/{sc}.xtbl"), &x);
        let def = super::parse_def(&x).unwrap();
        let cam = super::parse_csc_le(&inst.read(&format!("{}.csc_pc", sc.to_ascii_lowercase())).unwrap()).unwrap();
        let rig = crate::sr2_peds::load_rig2().unwrap();
        let mut slates = std::collections::HashMap::new();
        for ch in &def.chunks { if let Some(d) = inst.read(&format!("{ch}.chunk_pc")) { super::chunk_slates(&d, &mut slates); } }
        for (i, c) in def.chars.iter().enumerate() { println!("face99 char {i} {} mesh {} variant {}", c.name, c.mesh, c.variant); }
        let pel = rig.find("Pelvis").unwrap_or(0);
        let head = rig.find("Head").or_else(|| rig.find("head")).unwrap_or(0);
        let probes: Vec<f32> = std::env::var("FACE99_T").ok().map(|v| v.split(',').filter_map(|x| x.trim().parse().ok()).collect()).unwrap_or_else(|| vec![2.7, 34.0, 50.0]);
        for (si, sh) in def.shots.iter().enumerate() {
            let cs = cam.shots.get(si).map_or((-1.0, -1.0), |c| (c.start, c.end));
            println!("face99 shot {} {} slate {} frames {} csc {:.2}-{:.2}", si + 1, sh.name, sh.slate, sh.frames, cs.0, cs.1);
            for (ai, a) in sh.actors.iter().enumerate() {
                if !a.present { continue; }
                println!("face99   {} hide {} pos {:?} orient {:.1} clip {:?} sf {} item {:?}", def.chars[ai].name, a.hide, a.pos, a.orient_y, a.clip, a.start_frame, a.item96);
            }
            for &t in &probes {
                if !(t >= cs.0 && t < cs.1) { continue; }
                let (origin, yaw) = super::slate_in(&slates, &sh.slate);
                let mut ps = Vec::new();
                for (ai, a) in sh.actors.iter().enumerate() {
                    if !a.present || a.hide || !def.chars[ai].mesh.to_ascii_lowercase().starts_with("snpc") { continue; }
                    let lt = t - cs.0 + a.start_frame / super::FPS;
                    let Some(cl) = &a.clip else { println!("face99   t {t} {} NO CLIP", def.chars[ai].name); continue };
                    let Some(d) = inst.read(cl) else { println!("face99   t {t} {} clip {cl} MISSING", def.chars[ai].name); continue };
                    let Ok(k) = sr_anim::sr2_pose::Sr2Clip::parse(cl, &d, &rig) else { println!("face99   clip {cl} bad"); continue };
                    let g = k.sample(&rig, lt.clamp(0.0, k.duration()));
                    let w = |b: usize| { let l = g[b].w_axis.truncate(); origin + glam::Quat::from_rotation_y(yaw) * a.pos + glam::Quat::from_rotation_y(yaw + a.orient_y.to_radians()) * l };
                    println!("face99   t {t} {} lt {lt:.2}/{:.2} pelvis {:?} head {:?}", def.chars[ai].name, k.duration(), w(pel), w(head));
                    ps.push((def.chars[ai].name.clone(), w(head)));
                    // face99b: runtime placement (pose(): mirror51 -x, root66 header/root_curve71) + csc camera projection
                    let tt = lt.clamp(0.0, k.duration());
                    let p = if k.duration() > 0.0 { tt / k.duration() } else { 0.0 };
                    let mut rm = k.anim.root_motion_translation * p;
                    let ry = k.anim.root_motion_rotation.to_euler(glam::EulerRot::YXZ).0 * p;
                    if let Some(r) = crate::look71::root_curve71(&k.anim, tt) { rm = r; }
                    let rot = glam::Quat::from_rotation_y(-(yaw + a.orient_y.to_radians() + ry));
                    let base = glam::Mat4::from_rotation_translation(rot, origin + glam::Quat::from_rotation_y(yaw) * a.pos + glam::Quat::from_rotation_y(yaw + a.orient_y.to_radians()) * rm);
                    let wr = |b: usize| { let l = g[b].w_axis.truncate(); base.transform_point3(glam::Vec3::new(-l.x, l.y, l.z)) };
                    let (hw, pw) = (wr(head), wr(pel));
                    let sc = cam.sample(t).map(|smp| { let f = smp.rot.inverse() * glam::Vec3::Z; let r = smp.rot.inverse() * glam::Vec3::X; let u = smp.rot.inverse() * glam::Vec3::Y; let d = hw - smp.pos; let z = d.dot(f); (format!("{:.2?}", smp.pos), z, d.dot(r) / z / (smp.fov * 0.5).tan(), d.dot(u) / z / (smp.fov * 0.5).tan()) });
                    println!("face99b   t {t} {} RT {:.2?} Ryaw {:.1} rm {:.2?} pelvisW {:.2?} headW {:.2?} cam/depth/sx/sy {:?}", def.chars[ai].name, k.anim.root_motion_translation, ry.to_degrees(), rm, pw, hw, sc);
                }
                for i in 0..ps.len() { for j in i + 1..ps.len() { let dd = (ps[i].1 - ps[j].1).length(); if dd < 0.7 { println!("face99   CLOSE t {t} {} - {} head dist {dd:.2}", ps[i].0, ps[j].0); } } }
            }
        }
    }
    /// curtain63: TSSP01-01 hospital curtain prop: rig bind extents, clip pose extents, mesh weights.
    #[test]
    fn curtain63_probe() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let def = super::parse_def(&inst.read("TSSP01-01.xtbl").unwrap()).unwrap();
        let ci = def.chars.iter().position(|c| c.name == "CURTN").unwrap();
        let c = &def.chars[ci];
        println!("curtain63 char {} mesh {} variant {}", c.name, c.mesh, c.variant);
        let rf = inst.xtbl(&format!("{}_cha", c.mesh)).ok().and_then(|x| x.records().first().and_then(|r| r.str("Rig/Filename").map(|s| s.to_string()))).unwrap_or_default();
        let stem = crate::sr2_wear::stem(&rf).trim_end_matches(".rigx").to_string();
        let rig = sr_anim::sr2_anim::parse_sr2_rig(&inst.read(&format!("{stem}.rig_pc")).unwrap()).unwrap();
        let ext = |ps: &[glam::Vec3]| { let mut a = glam::Vec3::splat(f32::MAX); let mut b = glam::Vec3::splat(f32::MIN); for p in ps { a = a.min(*p); b = b.max(*p); } (a, b) };
        let bind = sr_anim::sr2_pose::global_from_local(&rig, &rig.bones.iter().map(|b| (glam::Quat::IDENTITY, b.local_offset)).collect::<Vec<_>>());
        let bp: Vec<glam::Vec3> = bind.iter().map(|m| m.w_axis.truncate()).collect();
        println!("curtain63 rig {stem} {} bones, bind extents {:?}", rig.bones.len(), ext(&bp));
        for (i, b) in rig.bones.iter().enumerate().take(40) { println!("curtain63 bone {i} {} parent {:?} local {:?} invbind {:?} global {:?}", b.name, b.parent, b.local_offset, b.inv_bind_translation, bp[i]); }
        for (si, sh) in def.shots.iter().enumerate() {
            let a = &sh.actors[ci];
            println!("curtain63 shot {} {} present {} hide {} clip {:?} start {} pos {:?}", si + 1, sh.name, a.present, a.hide, a.clip, a.start_frame, a.pos);
            if let Some(cl) = &a.clip && let Some(d) = inst.read(cl) {
                let raw = sr_anim::sr2_anim::Sr2Anim::parse(&d).unwrap();
                let k = sr_anim::sr2_pose::Sr2Clip::new(cl, &raw, &rig);
                let n_pos = raw.tracks.iter().filter(|(_, t)| !t.positions.is_empty()).count();
                println!("curtain63   clip dur {:.2} tracks {} mapped {} with pos {}", k.duration(), raw.tracks.len(), k.mapped, n_pos);
                for t in [0.0, k.duration() * 0.5, k.duration()] {
                    let g = k.sample(&rig, t);
                    let ps: Vec<glam::Vec3> = g.iter().map(|m| m.w_axis.truncate()).collect();
                    println!("curtain63   t {t:.2} extents {:?}", ext(&ps));
                }
            }
        }
        // level curtain (hidden while the scene plays) vs our posed actor, game space
        let mut slates = std::collections::HashMap::new();
        for ch in &def.chunks { if let Some(d) = inst.read(&format!("{ch}.chunk_pc")) { super::chunk_slates(&d, &mut slates); } }
        if let Some(d) = inst.read("sr2_intsrmisprison.chunk_pc") {
            let ip = super::chunk_instance_positions(&d);
            for n in ["accordion_divider_A03", "accordion_tracks_A03", "accordion_divider_A02", "accordion_divider_A01", "accordion_divider_A04"] {
                println!("curtain63 level {n}: box {:?} inst pos {:?}", crate::sr2_mission::chunk_object_box58(&d, n), super::chunk_hide_instances(&d, &[n.to_string()]).first().and_then(|x| ip.get(x.1)));
            }
        }
        if let Some(sh) = def.shots.get(1) {
            let a = &sh.actors[ci];
            let (origin, yaw) = super::slate_in(&slates, &sh.slate);
            println!("curtain63 slate {} origin {origin:?} yaw {:.1} orient {:.1}", sh.slate, yaw.to_degrees(), a.orient_y);
            if let Some(cl) = &a.clip && let Some(d) = inst.read(cl) {
                let k = sr_anim::sr2_pose::Sr2Clip::parse(cl, &d, &rig).unwrap();
                let g = k.sample(&rig, 0.0);
                for i in [0usize, 1, 5, 31, 35] {
                    let q = g[i].w_axis.truncate();
                    let w = origin + glam::Quat::from_rotation_y(yaw) * a.pos + glam::Quat::from_rotation_y(yaw + a.orient_y.to_radians()) * q;
                    println!("curtain63 posed bone {i} {} game {w:?}", rig.bones[i].name);
                }
            }
            for (j, ch) in def.chars.iter().enumerate() { let aj = &sh.actors[j]; println!("curtain63 actor {} pos game {:?}", ch.name, origin + glam::Quat::from_rotation_y(yaw) * aj.pos); }
        }
        let rig2 = crate::sr2_peds::load_rig2().unwrap();
        let b = crate::sr2_peds::load_named_body(&rig2, &c.mesh, &c.variant, 1).unwrap();
        for p in &b.lods[0] {
            let ps: Vec<glam::Vec3> = p.verts.iter().map(|v| glam::Vec3::from(v.position)).collect();
            let mut hist = std::collections::BTreeMap::new();
            for v in &p.verts { for k in 0..4 { if v.weights[k] > 0.0 { *hist.entry(v.joints[k]).or_insert(0) += 1; } } }
            println!("curtain63 part {} verts {} extents {:?} joints {:?} draws {}", p.name, p.verts.len(), ext(&ps), hist, p.draws.len());
            for d in &p.draws { println!("curtain63 draw first {} count {} tex {:?} tint {:?} shade {:?} cutoff {} sr2 {:?}", d.first, d.count, d.texture, d.tint, d.shade, d.alpha_cutoff, d.sr2.as_ref().map(|x| format!("{x:?}").chars().take(400).collect::<String>())); }
            // main joint vs bind: plain and X-mirrored
            let (mut dp, mut dm) = (0.0f32, 0.0f32);
            for v in &p.verts { let j = v.joints[0] as usize; let b = bp.get(j).copied().unwrap_or_default(); let q = glam::Vec3::from(v.position); dp += (q - b).length(); dm += (glam::Vec3::new(-q.x, q.y, q.z) - b).length(); }
            println!("curtain63 mean dist vertex->main joint bind: plain {:.3} mirrored {:.3} (mirror51 {})", dp / p.verts.len() as f32, dm / p.verts.len() as f32, crate::sr2_peds::mirror51());
            let area = |vs: &[glam::Vec3]| -> f32 { p.indices.chunks(3).filter(|t| t.len() == 3).map(|t| { let (a, b, c) = (vs[t[0] as usize], vs[t[1] as usize], vs[t[2] as usize]); (b - a).cross(c - a).length() * 0.5 }).sum() };
            let skin_with = |pal: &[glam::Mat4]| -> Vec<glam::Vec3> { p.verts.iter().map(|v| { let q = glam::Vec3::from(v.position); let mut o = glam::Vec3::ZERO; for k in 0..4 { if v.weights[k] > 0.0 { o += pal.get(v.joints[k] as usize).copied().unwrap_or(glam::Mat4::IDENTITY).transform_point3(q) * v.weights[k]; } } o }).collect() };
            println!("curtain63 bind area {:.2} m2", area(&ps));
            for cl in ["tssp01_01_CURTN_2.anim_pc", "tssp01_01_CURTN_3.anim_pc", "tssp01_01_CURTN_4.anim_pc"] {
                let Some(d) = inst.read(cl) else { continue };
                let k = sr_anim::sr2_pose::Sr2Clip::parse(cl, &d, &rig).unwrap();
                for t in [0.0, k.duration()] {
                    let g = k.sample(&rig, t);
                    for (mi, pal) in [(false, sr_anim::sr2_pose::skin_matrices(&rig, &g)), (true, sr_anim::sr2_pose::skin_matrices_mirror_x(&rig, &g))] {
                        let sk = skin_with(&pal);
                        println!("curtain63 posed {cl} t {t:.2} mirror {mi}: extents {:?} area {:.2}", ext(&sk), area(&sk));
                    }
                    if t == 0.0 { for (i, m) in g.iter().enumerate().take(6) { let (sc, r, tr) = m.to_scale_rotation_translation(); println!("curtain63   bone {i} pos {tr:?} rot {:?} scale {sc:?}", r.to_euler(glam::EulerRot::YXZ)); } }
                }
            }
        }
    }

    /// sr2story55: dump the retail files the cutscene / mission work needs to
    /// _engine_scratch/s55/sr2story55/x (small: lua, csc, strings, the TSSP01 clips).
    #[test]
    fn sr2story55_dump() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let out = std::path::PathBuf::from("../../../_engine_scratch/s55/sr2story55/x");
        std::fs::create_dir_all(&out).unwrap();
        // install listing (2 levels)
        let mut list = String::new();
        fn walk(d: &std::path::Path, depth: usize, list: &mut String) {
            let Ok(rd) = std::fs::read_dir(d) else { return };
            for e in rd.flatten() {
                let p = e.path();
                let len = e.metadata().map(|m| m.len()).unwrap_or(0);
                list.push_str(&format!("{}\t{}\n", p.display(), len));
                if p.is_dir() && depth < 3 { walk(&p, depth + 1, list); }
            }
        }
        walk(&inst.dir, 0, &mut list);
        std::fs::write(out.join("install_dir.txt"), &list).unwrap();
        let want = |n: &str| {
            let l = n.to_ascii_lowercase();
            l.ends_with(".lua") || l.ends_with(".le_strings") || l.starts_with("tssp01") || l.ends_with(".csc_pc") && l.starts_with("tss")
                || l.ends_with(".cts") || l == "tss01.cts" || l == "prison.cts" || l == "amb_prison.cts" || l == "player_respawns.cts" || l.starts_with("mission_start") || l.contains("sr2_cutscenes") || l.ends_with(".txt")
                || l.starts_with("sr2_intsrmisprison") && l.ends_with(".cts") || l == "sr2_city.cts" || l.ends_with(".vint_doc") && l.contains("cutscene")
        };
        let mut n = 0;
        for v in &inst.vpps {
            let vn = v.path.as_ref().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            for e in &v.entries {
                if !want(&e.name) || out.join(&e.name).exists() { continue; }
                if let Ok(d) = v.read(e) {
                    let name = if vn.starts_with("patch") || !out.join(&e.name).exists() { e.name.clone() } else { format!("{}.{vn}", e.name) };
                    std::fs::write(out.join(&name), d).unwrap();
                    n += 1;
                }
            }
        }
        println!("sr2story55 dump: {n} files, install {}", inst.dir.display());
    }

    /// sr2story55: world bounds of the cutscene chunks (where is the slate?).
    #[test]
    fn sr2story55_chunks() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { return };
        for stem in ["sr2_intsrmisprison", "sr2_intsrmisprison02", "sr2_chunk140", "sr2_chunk140_props"] {
            let (Some(c), Some(g)) = (inst.read(&format!("{stem}.chunk_pc")), inst.read(&format!("{stem}.g_chunk_pc"))) else { println!("{stem}: missing"); continue };
            match crate::sr2_chunk::decode(&c, &g, stem) {
                Ok(ch) => {
                    let mut lo = glam::Vec3::splat(1e9); let mut hi = -lo;
                    for p in &ch.mesh.positions { let v = glam::Vec3::from(*p); lo = lo.min(v); hi = hi.max(v); }
                    let f = |i: usize| f32::from_le_bytes(c[i..i + 4].try_into().unwrap());
                    println!("sr2story55 chunk {stem}: {} verts {} tris bounds {lo:?}..{hi:?} hdr212 {:?}", ch.mesh.positions.len(), ch.mesh.indices.len() / 3, (0..6).map(|k| f(212 + k * 4)).collect::<Vec<_>>());
                }
                Err(e) => println!("{stem}: {e:#}"),
            }
        }
    }
    /// sr2story55: find the cutscene slate / hidden level objects in the prison chunks.
    #[test]
    fn sr2story55_slate() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { return };
        let out = std::path::PathBuf::from("../../../_engine_scratch/s55/sr2story55/x");
        let needles = ["slate", "hospital_bed_A04", "Hos_KartA03", "CartA02", "accordion_tracks_A03", "Hos_Ops_MonitorA01"];
        for v in &inst.vpps {
            for e in &v.entries {
                let l = e.name.to_ascii_lowercase();
                if l.ends_with(".str2_pc") && (l.contains("tss") || l.contains("prison") || l.contains("cut")) {
                    if let Ok(b) = v.read(e) && let Ok(n) = sr_formats::sr2_vpp::Sr2Vpp::parse(&b) {
                        println!("sr2story55 slate: str2 {} = {:?}", e.name, n.entries.iter().map(|m| m.name.as_str()).collect::<Vec<_>>());
                        for m in &n.entries {
                            let Ok(d) = sr_formats::sr2_vpp::Sr2Vpp::read_from(&b, m) else { continue };
                            let lo = d.to_ascii_lowercase();
                            if let Some(k) = lo.windows(5).position(|w| w == b"slate") { println!("sr2story55 slate: {}/{} @{k} ctx '{}'", e.name, m.name, String::from_utf8_lossy(&d[k.saturating_sub(16)..(k + 64).min(d.len())]).replace(|c: char| !c.is_ascii_graphic(), ".")); }
                        }
                    }
                    continue;
                }
                if !(l.ends_with(".chunk_pc") || l.ends_with(".cts") || l.ends_with(".asm_pc")) { continue; }
                let Ok(d) = v.read(e) else { continue };
                let lo = d.to_ascii_lowercase();
                for n in needles {
                    let nl = n.to_ascii_lowercase();
                    let mut i = 0; let mut hits = 0;
                    while let Some(k) = lo[i..].windows(nl.len()).position(|w| w == nl.as_bytes()) {
                        let at = i + k; hits += 1;
                        if hits <= 3 { println!("sr2story55 slate: {} @{at} '{}' ctx '{}'", e.name, n, String::from_utf8_lossy(&d[at.saturating_sub(16)..(at + 48).min(d.len())]).replace(|c: char| !c.is_ascii_graphic(), ".")); }
                        i = at + 1;
                    }
                    if hits > 3 { println!("sr2story55 slate: {} '{}' {hits} hits", e.name, n); }
                }
                if l.starts_with("sr2_intsrmisprison") && l.ends_with(".chunk_pc") { std::fs::write(out.join(&e.name), &d).unwrap(); }
            }
        }
    }

    /// story66: TSSP01-01 per actor/shot clip header root motion vs pelvis track; dump sr2_chunk151 (courtyard door) for door66.
    #[test]
    #[ignore]
    fn story66_probe() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let out = std::path::PathBuf::from("../../_engine_scratch/s66/story66");
        let _ = std::fs::create_dir_all(&out);
        for c in ["sr2_chunk151.chunk_pc", "sr2_chunk150.chunk_pc", "sr2_chunk152.chunk_pc"] { if let Some(d) = inst.read(c) { let _ = std::fs::write(out.join(c), &d); println!("story66 wrote {c} {}", d.len()); } }
        let def = super::parse_def(&inst.read("TSSP01-01.xtbl").unwrap()).unwrap();
        let rig = crate::sr2_peds::load_rig2().unwrap();
        let mut slates = std::collections::HashMap::new();
        for ch in &def.chunks { if let Some(d) = inst.read(&format!("{ch}.chunk_pc")) { super::chunk_slates(&d, &mut slates); } }
        for (si, sh) in def.shots.iter().enumerate() {
            let (origin, yaw) = super::slate_in(&slates, &sh.slate);
            for (ci, ch) in def.chars.iter().enumerate() {
                let a = &sh.actors[ci];
                if !a.present || a.hide { continue; }
                let Some(cl) = &a.clip else { continue };
                let Some(d) = inst.read(cl) else { println!("story66 shot {} {} clip {cl} MISSING", si + 1, ch.name); continue };
                let Ok(raw) = sr_anim::sr2_anim::Sr2Anim::parse(&d) else { continue };
                let k = sr_anim::sr2_pose::Sr2Clip::new(cl, &raw, &rig);
                let pel = rig.find("Pelvis").or_else(|| rig.find("pelvis")).unwrap_or(0);
                let p0 = k.sample(&rig, 0.0)[pel].w_axis.truncate();
                let p1 = k.sample(&rig, k.duration())[pel].w_axis.truncate();
                let gpos = origin + glam::Quat::from_rotation_y(yaw) * a.pos;
                println!("story66 shot {} {} {} frames {:.0} start_frame {:.0} clip {cl} dur {:.2} T {:.2?} Ryaw {:.1} pelvis0 {:.2?} pelvis1 {:.2?} pos {:.2?} orient {:.1}", si + 1, sh.name, ch.name, sh.frames, a.start_frame, k.duration(), raw.root_motion_translation, raw.root_motion_rotation.to_euler(glam::EulerRot::YXZ).0.to_degrees(), p0, p1, gpos, a.orient_y);
            }
        }
    }

    /// story66: sr2_chunk151 instances near the tss01 courtyard gate (wp11 1600.07 24.97 -1023.15) = $MMcourtyard_door candidates.
    #[test]
    #[ignore]
    fn story66_gate() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let (Some(cpu), Some(gpu)) = (inst.read("sr2_chunk151.chunk_pc"), inst.read("sr2_chunk151.g_chunk_pc")) else { println!("story66 gate: no chunk151"); return };
        for ch in ["sr2_chunk151", "sr2_chunk150", "sr2_chunk152", "sr2_intsrmisprison", "sr2_intsrmisprison02", "sr2_chunk140", "sr2_chunk141", "sr2_chunk139"] {
            let (Some(cpu), Some(gpu)) = (inst.read(&format!("{ch}.chunk_pc")), inst.read(&format!("{ch}.g_chunk_pc"))) else { println!("story66 gate2: no {ch}"); continue };
            let ip = super::chunk_instance_positions(&cpu);
            let mut hit = 0;
            for i in 0..ip.len() {
                let only: std::collections::HashSet<usize> = [i].into_iter().collect();
                let Ok(c) = crate::sr2_chunk::decode_only(&cpu, &gpu, ch, &only) else { continue };
                let (mut a, mut b) = (glam::Vec3::splat(f32::MAX), glam::Vec3::splat(f32::MIN));
                for q in &c.mesh.positions { a = a.min(glam::Vec3::from(*q)); b = b.max(glam::Vec3::from(*q)); }
                for sx in [1.0f32, -1.0] {
                    let g = glam::Vec3::new(1600.3 * sx, 26.5, -1025.0);
                    if g.cmpge(a - 0.3).all() && g.cmple(b + 0.3).all() && (b - a).max_element() < 40.0 {
                        hit += 1;
                        println!("story66 gate2: {ch} inst {i} origin {:.2} tris {} aabb {a:.2}..{b:.2} (x sign {sx})", ip[i], c.mesh.indices.len() / 3);
                    }
                }
            }
            println!("story66 gate2: {ch} {} instances, {hit} hits", ip.len());
        }
        let ip = super::chunk_instance_positions(&cpu);
        let gate = glam::Vec3::new(1600.3, 25.0, -1025.0);
        println!("story66 gate: {} instances", ip.len());
        for (i, p) in ip.iter().enumerate() {
            if (p.with_y(0.0) - gate.with_y(0.0)).length() > 9.0 || (p.y - gate.y).abs() > 8.0 { continue; }
            let only: std::collections::HashSet<usize> = [i].into_iter().collect();
            match crate::sr2_chunk::decode_only(&cpu, &gpu, "sr2_chunk151", &only) {
                Ok(c) => {
                    let (mut a, mut b) = (glam::Vec3::splat(f32::MAX), glam::Vec3::splat(f32::MIN));
                    for q in &c.mesh.positions { a = a.min(glam::Vec3::from(*q)); b = b.max(glam::Vec3::from(*q)); }
                    println!("story66 gate: inst {i} origin {p:.2} tris {} aabb {a:.2}..{b:.2} colltris {}", c.mesh.indices.len() / 3, c.collision_triangles.len());
                }
                Err(e) => println!("story66 gate: inst {i} origin {p:.2} decode err {e:#}"),
            }
        }
    }

    /// cutboat82: TSSP01-02 vehicle (BOAT) clips: header root motion + tracks, vs the PC clip; boat_yacht02 points.
    #[test]
    #[ignore]
    fn cutboat82_probe() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let mut slates = std::collections::HashMap::new();
        for ch in ["sr2_chunk138", "sr2_chunk126", "sr2_chunk139"] { if let Some(d) = inst.read(&format!("{ch}.chunk_pc")) { super::chunk_slates(&d, &mut slates); } }
        println!("cutboat82 slates {:?}", slates.iter().filter(|(k, _)| k.to_ascii_lowercase().contains("tssp01")).collect::<Vec<_>>());
        for n in 1..=13 {
            for who in ["BOAT", "PC", "CARL"] {
                let cl = format!("tssp01_02_{who}_{n}.anim_pc");
                let Some(d) = inst.read(&cl) else { println!("cutboat82 {cl} MISSING"); continue };
                match sr_anim::sr2_anim::Sr2Anim::parse(&d) {
                    Ok(a) => {
                        println!("cutboat82 {cl} len {} flags {:#x} ticks {} dur {:.2} nb {} rigbones {} RT {:.3?} Ryaw {:.1} tracks {} curves {} footer {}", d.len(), a.flags, a.ticks, a.duration(), a.record_count, a.rig_bone_count, a.root_motion_translation, a.root_motion_rotation.to_euler(glam::EulerRot::YXZ).0.to_degrees(), a.tracks.len(), a.curves.len(), a.footer_decoded);
                        if who == "BOAT" {
                            for (b, t) in a.tracks.iter().take(6) {
                                println!("cutboat82   bone {b} rot {} keys first {:.3?} last {:.3?} pos {} keys first {:.3?} last {:.3?} ptimes {:?}", t.rotations.len(), t.rotations.first(), t.rotations.last(), t.positions.len(), t.positions.first(), t.positions.last(), t.pos_times.iter().take(6).collect::<Vec<_>>());
                            }
                            if let Some(t) = &a.footer_track { println!("cutboat82   footer rot {} first {:.3?} last {:.3?} pos {} first {:.3?} last {:.3?}", t.rotations.len(), t.rotations.first(), t.rotations.last(), t.positions.len(), t.positions.first(), t.positions.last()); }
                        }
                    }
                    Err(e) => println!("cutboat82 {cl} parse err {e}"),
                }
            }
        }
        for nm in ["boat_yacht02_cha.xtbl", "boat_yacht02.rig_pc", "boat_yacht02_cs.rig_pc", "vehicle.rig_pc"] { println!("cutboat82 file {nm} {:?}", inst.read(nm).map(|d| d.len())); }
        match sr_formats::sr2_vehicle::load_sr2_vehicle_from(&inst, "boat_yacht02") {
            Ok(v) => {
                println!("cutboat82 yacht {} parts, points:", v.parts.len());
                for p in &v.points { println!("cutboat82   point {} {:.2?}", p.name, p.pos); }
                for (i, p) in v.parts.iter().enumerate().take(12) { println!("cutboat82   part {i} {} kind {} parent {}", p.name, p.kind, p.parent); }
            }
            Err(e) => println!("cutboat82 yacht err {e}"),
        }
        println!("cutboat82 livery Prison {:?}", crate::sr2_cars::livery71v("boat_yacht02", Some("Prison")).is_some());
    }
}

/// cutcam82: offline probes (camera vs actor heights, xtbl slate navpoint offsets).
#[cfg(test)]
mod cutcam82_tests {
    use glam::{Quat, Vec3};
    /// Per shot (mid + start): csc camera (slate-local game space), forward, fov; each actor pos, clip pelvis/head
    /// at that time, horizontal distance and the height of the camera centre ray at the actor relative to its root.
    #[test]
    #[ignore]
    fn cutcam82_probe() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let rig = crate::sr2_peds::load_rig2().unwrap();
        let head = rig.find("Head").or_else(|| rig.find("head"));
        let pel = rig.find("Pelvis").or_else(|| rig.find("pelvis")).unwrap_or(0);
        for cs in ["TSSP01-01", "TSSP01-02"] {
            let def = super::parse_def(&inst.read(&format!("{cs}.xtbl")).unwrap()).unwrap();
            let cam = super::parse_csc_le(&inst.read(&format!("{}.csc_pc", cs.to_ascii_lowercase())).unwrap()).unwrap();
            for (si, sh) in def.shots.iter().enumerate() {
                let Some(cs_) = cam.shots.get(si) else { continue };
                for (tag, t) in [("start", cs_.start + 0.05), ("mid", 0.5 * (cs_.start + cs_.end))] {
                    let Some(smp) = cam.sample(t) else { continue };
                    let f = smp.rot.inverse() * Vec3::Z;
                    let up = smp.rot.inverse() * Vec3::Y;
                    println!("cutcam82 {cs} shot {} {tag} t {t:.2} cam {:.2?} fwd {:.2?} up {:.2?} fov {:.0}", si + 1, smp.pos, f, up, smp.fov.to_degrees());
                    for (ci, ch) in def.chars.iter().enumerate() {
                        let a = &sh.actors[ci];
                        if !a.present || a.hide { continue; }
                        let lt = t - cs_.start + a.start_frame / super::FPS;
                        let (mut pl, mut hl, mut rm) = (Vec3::NAN, Vec3::NAN, Vec3::ZERO);
                        if let Some(cl) = &a.clip && let Some(d) = inst.read(cl) && let Ok(k) = sr_anim::sr2_pose::Sr2Clip::parse(cl, &d, &rig) {
                            let tt = lt.clamp(0.0, k.duration());
                            let g = k.sample(&rig, tt);
                            pl = g[pel].w_axis.truncate();
                            if let Some(h) = head { hl = g[h].w_axis.truncate(); }
                            rm = crate::look71::root_curve71(&k.anim, tt).unwrap_or(k.anim.root_motion_translation * (tt / k.duration().max(1e-3)));
                        }
                        let root = a.pos + Quat::from_rotation_y(a.orient_y.to_radians()) * rm;
                        let d = (root - smp.pos).with_y(0.0);
                        let hd = d.length();
                        let fh = f.with_y(0.0).length().max(1e-3);
                        let ray_y = smp.pos.y + f.y * (d.dot(f.with_y(0.0)) / fh) / fh; // ray height at the actor's horizontal along-distance
                        println!("cutcam82   {} pos {:.2?} root {:.2?} pelvis_l {:.2?} head_l {:.2?} hdist {hd:.2} cam_y-root {:.2} ray_y-root {:.2} head_y-root {:.2}", ch.name, a.pos, root, pl, hl, smp.pos.y - root.y, ray_y - root.y, hl.y);
                    }
                }
            }
        }
        // every SR2 cutscene xtbl: slate navpoint pos vs actor Pos Y
        for v in &inst.vpps {
            for e in &v.entries {
                let l = e.name.to_ascii_lowercase();
                if !l.ends_with(".xtbl") || l.contains("lightset") { continue; }
                let Ok(d) = v.read(e) else { continue };
                let s = String::from_utf8_lossy(&d);
                if !s.contains("<Cutscene>") || !s.contains("<Navpoint>") { continue; }
                let navs: Vec<String> = s.split("<Navpoint>").skip(1).map(|b| {
                    let g = |t: &str| b.split(&format!("<{t}>")).nth(1).and_then(|x| x.split('<').next()).unwrap_or("").trim().to_string();
                    format!("{} ({},{},{})", g("Name"), g("X"), g("Y"), g("Z"))
                }).collect();
                let ys: std::collections::BTreeSet<String> = s.split("<Pos>").skip(1).filter_map(|b| b.split("</Pos>").next()).filter(|p| !p.contains('<')).filter_map(|p| p.split_whitespace().nth(1).map(|x| x.to_string())).collect();
                let veh = s.contains("<VehicleMesh>");
                println!("cutcam82 xtbl {} navs {:?} actor_ys {:?} vehicles {veh}", e.name, navs, ys.iter().take(6).collect::<Vec<_>>());
            }
        }
    }
}

#[cfg(test)]
mod cut83_tests {
    use glam::{Quat, Vec3};
    /// cut83: audit of the s82 camera basis (camera = slate + (cam - N)) + <Vehicles> on tss01 and the early story scenes:
    /// per shot mid: centre-ray height minus head height at each visible actor (with N = cutcam82, and without), vehicles.
    #[test]
    fn cut83_probe() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let rig = crate::sr2_peds::load_rig2().unwrap();
        let head = rig.find("Head").or_else(|| rig.find("head"));
        let names = std::env::var("CUT83_SCENES").unwrap_or("TSSP01-01,TSSP01-02,TSSP02-01,TSSP02-02,TSSP03-01,TSSP03-02,TSSP04-01,TSSP04-02".into());
        for cs in names.split(',') {
            let Some(x) = inst.read(&format!("{cs}.xtbl")).or_else(|| inst.read(&format!("{}.xtbl", cs.to_ascii_lowercase()))) else { println!("cut83 {cs}: NO XTBL"); continue };
            let def = super::parse_def(&x).unwrap();
            let Some(cam) = inst.read(&format!("{}.csc_pc", cs.to_ascii_lowercase())).and_then(|d| super::parse_csc_le(&d).ok()) else { println!("cut83 {cs}: NO CSC"); continue };
            println!("cut83 {cs}: {} shots {:.1} s chars {:?} vehicles {:?} navs {:?} fiddle {:?} chunks {:?}", def.shots.len(), cam.duration, def.chars.iter().map(|c| format!("{}={}", c.name, c.mesh)).collect::<Vec<_>>(), def.vehicles.iter().map(|v| format!("{}={}/{}", v.name, v.mesh, v.variant)).collect::<Vec<_>>(), def.navs82, def.fiddle83, def.chunks);
            let mut good = [0usize; 2]; let mut tot = 0usize;
            for (si, sh) in def.shots.iter().enumerate() {
                let Some(cs_) = cam.shots.get(si) else { continue };
                let nav = def.navs82.get(&sh.slate.to_ascii_lowercase()).copied().unwrap_or(Vec3::ZERO);
                let qf = Quat::from_rotation_y(-def.fiddle83.get(&sh.slate.to_ascii_lowercase()).copied().unwrap_or(0.0).to_radians());
                let t = 0.5 * (cs_.start + cs_.end);
                let Some(smp) = cam.sample(t) else { continue };
                let f0 = smp.rot.inverse() * Vec3::Z;
                let vs: Vec<String> = sh.vehicles.iter().enumerate().filter(|(_, v)| v.present).map(|(i, v)| format!("{} pos {:.2?} hide {} clip {}", def.vehicles[i].name, v.pos, v.hide, v.clip.as_deref().unwrap_or("-"))).collect();
                let mut line = format!("cut83 {cs} shot {} '{}' slate {} t {t:.1} cam {:.2?} fwd {:.2?} fov {:.0} veh {:?} |", si + 1, sh.name, sh.slate, smp.pos, f0, smp.fov.to_degrees(), vs);
                for (ci, ch) in def.chars.iter().enumerate() {
                    let a = &sh.actors[ci];
                    if !a.present || a.hide { continue; }
                    let lt = t - cs_.start + a.start_frame / super::FPS;
                    let (mut hl, mut rm) = (Vec3::new(0.0, 1.7, 0.0), Vec3::ZERO);
                    if let Some(cl) = &a.clip && let Some(d) = inst.read(cl) && let Ok(k) = sr_anim::sr2_pose::Sr2Clip::parse(cl, &d, &rig) {
                        let tt = lt.clamp(0.0, k.duration());
                        let g = k.sample(&rig, tt);
                        if let Some(h) = head { hl = g[h].w_axis.truncate(); }
                        rm = crate::look71::root_curve71(&k.anim, tt).unwrap_or(k.anim.root_motion_translation * (tt / k.duration().max(1e-3)));
                    }
                    let q = Quat::from_rotation_y(a.orient_y.to_radians());
                    let headp = a.pos + q * rm + q * hl;
                    let mut r = Vec::new();
                    for (k, n) in [nav, Vec3::ZERO].iter().enumerate() {
                        let (cp, f) = if k == 0 { (qf * (smp.pos - *n), qf * f0) } else { (smp.pos, f0) }; // k 0 = cut83 camera (N + fiddle)
                        let d = headp - cp;
                        let along = d.dot(f);
                        let miss = (d - f * along).length();
                        let ang = (d.normalize_or_zero().dot(f)).clamp(-1.0, 1.0).acos().to_degrees();
                        if along > 0.0 && ang < smp.fov.to_degrees() * 0.5 { good[k] += 1; }
                        r.push(format!("{}miss {miss:.2} ang {ang:.0} dy {:.2}", if k == 0 { "N:" } else { "0:" }, cp.y - headp.y));
                    }
                    tot += 1;
                    line += &format!(" {} head {:.2?} {}", ch.name, headp, r.join(" "));
                }
                println!("{line}");
            }
            println!("cut83 {cs} SUMMARY heads inside half-fov: with N+fiddle {}/{tot}, without N {}/{tot}", good[0], good[1]);
        }
    }

    /// cut83: raw <Navpoints> blocks (orientation fields?) of scenes with a non-zero slate navpoint.
    #[test]
    fn cut83_navs() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { return };
        let mut n = 0;
        for v in &inst.vpps {
            for e in &v.entries {
                let l = e.name.to_ascii_lowercase();
                if !l.ends_with(".xtbl") || l.contains("lightset") { continue; }
                let Ok(d) = v.read(e) else { continue };
                let s = String::from_utf8_lossy(&d);
                if !s.contains("<Cutscene>") { continue; }
                let Some(b) = s.split("<Navpoints>").nth(1).and_then(|b| b.split("</Navpoints>").next()) else { continue };
                let compact: String = b.split_whitespace().collect::<Vec<_>>().join(" ");
                let nonzero = compact.contains("<Pos>") && !compact.split("<Pos>").skip(1).all(|p| p.split("</Pos>").next().unwrap_or("").split(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-')).filter_map(|x| x.parse::<f32>().ok()).all(|x| x.abs() < 1e-3));
                if nonzero || l.starts_with("tssp") { n += 1; if n < 80 { println!("cut83nav {} {}", e.name, &compact[..compact.len().min(900)]); } }
            }
        }
        println!("cut83nav total {n}");
    }

    /// intro86e: TSSP-INTRO2 probe: dump the retail xtbl/lightset, list every cutscene file with 'intro' in its name, print the
    /// parsed def (shots, chars, slates, navs, audios + subtitle text) and the csc camera every 5 s.
    #[test]
    fn intro86_probe() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let out = std::path::PathBuf::from("../../../_engine_scratch/s86/intro86e");
        std::fs::create_dir_all(&out).unwrap();
        for v in &inst.vpps {
            let vn = v.path.as_ref().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            for e in &v.entries {
                let l = e.name.to_ascii_lowercase();
                if l.contains("intro") && !l.ends_with(".anim_pc") { println!("intro86 file {vn} {} {}", e.name, e.size); }
                if l.starts_with("tssp-intro2") && (l.ends_with(".xtbl") || l.ends_with(".csc_pc")) || l == "tssp-intro-02-lightset.xtbl" {
                    if let Ok(d) = v.read(e) { std::fs::write(out.join(&e.name), d).unwrap(); }
                }
                if l.starts_with("tssp-intro2") && l.ends_with(".anim_pc") { println!("intro86 clip {vn} {}", e.name); }
            }
        }
        // audio: every idx_map wave name with INTRO / TSSP_INTRO in any bank (the intro soundtrack is not CUT_TSSP_INTRO_SCENE02_*)
        if let Ok(v) = crate::sr2_audio::Sr2Voice::open() {
            for (b, m) in &v.idx.banks { let mut n: Vec<(&String, &usize)> = m.iter().filter(|(k, _)| k.to_ascii_uppercase().contains("INTRO")).collect(); n.sort(); for (k, i) in n { println!("intro86 audio idx {b} {k} {i}"); } }
            println!("intro86 audio banks {:?}", v.idx.banks.iter().map(|(b, m)| format!("{b}:{}", m.len())).collect::<Vec<_>>());
        }
        println!("intro86 lightset via SceneLightset: {:?}", inst.read("TSSP-INTRO2.xtbl").and_then(|x| super::read_lightset86(&inst, "TSSP-INTRO2", &x)).map(|d| super::parse_lightset(&d).len()));
        let mut strings = std::collections::HashMap::new();
        if let Some(d) = inst.read("voice_script_US.le_strings") { super::load_le_strings(&d, &mut strings); }
        for cs in ["TSSP-INTRO2", "tssp-intro2"] {
            let Some(x) = inst.read(&format!("{cs}.xtbl")) else { println!("intro86 {cs}.xtbl: none"); continue };
            let def = super::parse_def(&x).unwrap();
            println!("intro86 def {} soundtrack {} chunks {:?} chars {:?} hides {:?} outfit {:?} navs {:?} fiddle {:?} vehicles {}", def.name, def.soundtrack, def.chunks, def.chars.iter().map(|c| format!("{}={}/{}", c.name, c.mesh, c.variant)).collect::<Vec<_>>(), def.hides, def.player_outfit, def.navs82, def.fiddle83, def.vehicles.len());
            for (i, sh) in def.shots.iter().enumerate() {
                println!("intro86 shot {} '{}' slate {} frames {} ({:.2} s)", i + 1, sh.name, sh.slate, sh.frames, sh.frames / super::FPS);
                for (ci, a) in sh.actors.iter().enumerate() { if a.present { println!("intro86   actor {} pos {:?} orient {} hide {} clip {:?} start {}", def.chars[ci].name, a.pos, a.orient_y, a.hide, a.clip, a.start_frame); } }
                for a in &sh.audios { println!("intro86   audio t {:.2} dur {:.2} {} = {:?}", a.delay / super::FPS, a.dur / super::FPS, a.key, strings.get(&sr_formats::sr2_charmesh::sr2_name_crc(&a.key))); }
            }
            let mut slates = std::collections::HashMap::new();
            for c in &def.chunks { if let Some(d) = inst.read(&format!("{c}.chunk_pc")) { super::chunk_slates(&d, &mut slates); } }
            println!("intro86 slates {:?}", slates);
            if let Some(cam) = inst.read(&format!("{}.csc_pc", cs.to_ascii_lowercase())).and_then(|d| super::parse_csc_le(&d).ok()) {
                println!("intro86 csc {} shots dur {:.2}", cam.shots.len(), cam.duration);
                let mut t = 0.0;
                while t <= cam.duration + 0.01 { if let Some(s) = cam.sample(t) { println!("intro86 cam t {t:.1} pos {:.2?} fwd {:.2?} fov {:.0}", s.pos, s.rot.inverse() * glam::Vec3::Z, s.fov.to_degrees()); } t += 5.0; }
            }
            break;
        }
    }

    #[test]
    fn cut83_wrap() {
        let m = |s: &str| s.len() as f32 * 10.0;
        let w = super::wrap83("one two three four five six", 100.0, m);
        println!("cut83 wrap {w:?}");
        assert!(w.lines().all(|l| m(l) <= 100.0));
        assert_eq!(super::wrap83("short", 100.0, m), "short");
    }
}
