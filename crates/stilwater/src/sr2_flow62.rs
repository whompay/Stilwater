// SPDX-License-Identifier: Apache-2.0
//! flow62: tss01 past the roof in game: cts mission vehicles (boat HIGH_SEAS_VEHICLE, helicopters, police cars) are
//! drawn with their retail SR2 meshes at the script's vehicle state (sr2_mission Veh: start nav / path / teleport),
//! riders sit at the vehicle's seat points, the player rides the boat (sr2_map: no walking while riding).
//! STILWATER_FLOW62=0 = flow61 behaviour (vehicles invisible, player stands at the docks).

use crate::sr2_mission::{Io, Veh};
use glam::{Mat4, Quat, Vec3};
use sr_render::{EntityInstance, Renderer};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};

/// flow62: STILWATER_FLOW62=0 off.
pub(crate) fn on62() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FLOW62").map_or(true, |v| v.trim() != "0")) // story65: default ON (s64 job 7403 G: docks checkpoint -> Defend the boat -> MISSION COMPLETE; =0 old)
}

type Loaded62 = (String, anyhow::Result<(crate::drive::CarData, Vec<(String, Vec3)>, Vec<(Vec3, bool)>)>); // coord77: + rotor (axis, main) per wheel model

struct Model62 {
    m: crate::drive::CarModels,
    /// seat points (engine car space): driver first
    seats: Vec<(String, Vec3)>,
    /// coord77 ROTOR77: per wheel model (= heli rotor group): spin axis (car space), main rotor
    rotors: Vec<(Vec3, bool)>,
}

/// flow62: GPU models of the mission's vehicle kinds (loaded off the main thread on first show).
pub(crate) struct Vehs62 {
    tx: Sender<Loaded62>,
    rx: Receiver<Loaded62>,
    asked: HashSet<String>,
    models: HashMap<String, Model62>,
    /// coord77 ROTOR77: per vehicle name: (last pos, last yaw, smoothed pitch, smoothed roll, last time s)
    tilt77: std::cell::RefCell<HashMap<String, (Vec3, f32, f32, f32, f32)>>,
}

impl Default for Vehs62 {
    fn default() -> Self { let (tx, rx) = channel(); Self { tx, rx, asked: HashSet::new(), models: HashMap::new(), tilt77: Default::default() } }
}

/// coord77: STILWATER_ROTOR77=0 = old (mission helis one rigid mesh: rotors static, no pitch / bank).
pub(crate) fn rotor77_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ROTOR77").map_or(true, |v| v.trim() != "0"))
}
/// boat79: STILWATER_BOAT79=1: boats / helis drawn by flow62 (rigid SR2 mesh) take the wheeled-car material rules
/// (sr2_cars::real_model): carpaint Base_Paint_Color per material (black trim, colour groups), white base under the paint,
/// Decal_Map_1 on uv1 (was: used as the uv0 diffuse), Decal_Map_2 overlay on uv2 (DECAL73), lens / cardiffuse tints,
/// retail body paint colour as instance paint (was 0.85 grey). =0 old. DEFAULT ON (user-path run 9824 c_user + A/B 9823/9824 shots LOOKED).
pub(crate) fn boat79_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BOAT79").map_or(true, |v| v.trim() != "0"))
}

/// boat79: one SR2 material of the vehicle's car_pc: draw rule + livery material name + carpaint decal slots (Decal_Map_1/2).
struct Pre79 { d: crate::sr2_assets::Sr2Draw, ln: Option<String>, slots: [Option<String>; 2] }

fn pre79(name: &str, liv: Option<&crate::sr2_cars::Livery71>) -> Vec<Pre79> {
    use sr_formats::sr2_material::{Sr2TexSlot, parse_car_pc_materials};
    let Some(data) = crate::sr2_assets::mesh_file(&format!("{name}.car_pc")) else { return Vec::new() };
    let Ok(c) = parse_car_pc_materials(&data) else { return Vec::new() };
    c.block.materials.iter().map(|m| {
        let d = crate::sr2_assets::draw_for(m, &c.textures);
        let slot = |i: usize| match m.slots.get(i) { Some(Some(Sr2TexSlot::Index(t))) => c.textures.get(*t as usize).cloned(), _ => None }
            .filter(|n| { let l = n.to_ascii_lowercase(); !(l.starts_with("dcl_blank") || l.starts_with("missing") || l == "misc-white.tga") });
        let slots = if d.paint { [slot(0), slot(1)] } else { [None, None] };
        Pre79 { ln: liv.and_then(|l| l.names.get(&m.name_crc).cloned()), slots, d }
    }).collect()
}

/// boat79: engine materials of one rigid vehicle (mirror of sr2_cars::real_model's rules; textures decoded as they are met).
#[derive(Default)]
struct Mats79 {
    mats: Vec<crate::sr2_cars::Sr2CarMat>,
    tints: Vec<Option<[f32; 3]>>,
    mat_of: Vec<(u16, u16)>,
    /// (material, its Decal_Map_2 overlay material)
    ov: Vec<(u16, u16)>,
    tex: Vec<crate::entities::Rgba>,
    tried: HashMap<String, bool>,
}

impl Mats79 {
    fn have(&mut self, k: &str, name: &str) -> bool {
        let l = k.to_ascii_lowercase();
        if let Some(&h) = self.tried.get(&l) { return h; }
        let r = crate::sr2_assets::rgba(&l, &[name]);
        let ok = r.is_some();
        if let Some((w, h, rgba)) = r { self.tex.push(crate::entities::Rgba { name: l.clone(), w, h, rgba }); }
        self.tried.insert(l, ok);
        ok
    }
    fn push(&mut self, m: crate::sr2_cars::Sr2CarMat, tint: Option<[f32; 3]>) -> u16 {
        self.mats.push(m);
        self.tints.push(tint);
        (self.mats.len() - 1) as u16
    }
    /// engine material of SR2 material `sm` (None = not drawn: shadow volume / helper)
    fn get(&mut self, name: &str, sm: u16, pre: &[Pre79], liv: Option<&crate::sr2_cars::Livery71>) -> Option<u16> {
        use crate::sr2_cars::Sr2CarMat;
        if let Some(m) = self.mat_of.iter().find(|m| m.0 == sm) { return (m.1 != u16::MAX).then_some(m.1); }
        let (grey, white) = (format!("sr2grey_{name}"), format!("sr2white_{name}"));
        let Some(p) = pre.get(sm as usize) else {
            let mi = self.push(Sr2CarMat { diffuse: Some(grey), ..Default::default() }, None);
            self.mat_of.push((sm, mi));
            return Some(mi);
        };
        let d = &p.d;
        if d.skip { self.mat_of.push((sm, u16::MAX)); return None; }
        let mut m = Sr2CarMat { diffuse: d.diffuse.clone(), normal: d.normal.clone(), spec: d.spec.clone(), paint: d.paint, glass: d.glass, consts: d.car_consts.clone(), decal: None };
        let mut tint = None;
        let mut dec2 = None;
        let lin = |c: &[f32]| [c[0].max(0.0).powf(2.2), c[1].max(0.0).powf(2.2), c[2].max(0.0).powf(2.2)];
        if d.paint {
            // sr2-carpaint1 has no diffuse map: slot 0 = Decal_Map_1 (uv1), slot 1 = Decal_Map_2 (uv2) (car73 VS bytecode VERIFIED);
            // colour = Base_Paint_Color (consts) on white. Retail default livery (<veh>.xtbl, livery71) wins over the slots.
            m.diffuse = Some(white.clone());
            let lv = liv.and_then(|l| p.ln.as_ref().map(|ln| (l, ln)));
            let (d1, d2) = match lv.and_then(|(l, ln)| l.decals.get(ln)) { Some(x) => (x[0].clone(), x[1].clone()), None => (p.slots[0].clone(), p.slots[1].clone()) };
            if let Some(c) = lv.and_then(|(l, ln)| l.colors.get(ln)) { m.consts.retain(|(h, _)| *h != 0x3e34_4564); m.consts.push((0x3e34_4564, [c[0], c[1], c[2], 1.0])); }
            // Decal_Map_1 sampled with CLAMPED uv1 (sr-render 'clamp79:' prefix): uv1 spans -3..5 on the heli body, wrap repeated the logos ('POLICEPO')
            if let Some(k) = d1.map(|n| crate::sr2_assets::key(&n)) && self.have(&k, name) {
                let a = format!("clamp79:{}", k.to_ascii_lowercase());
                if !self.tex.iter().any(|t| t.name == a) && let Some(t) = self.tex.iter().find(|t| t.name == k.to_ascii_lowercase()) {
                    let t = crate::entities::Rgba { name: a.clone(), w: t.w, h: t.h, rgba: t.rgba.clone() };
                    self.tex.push(t);
                }
                m.decal = Some(a);
            }
            if crate::sr2_cars::decal73_on() && let Some(k) = d2.map(|n| crate::sr2_assets::key(&n)) && self.have(&k, name) { dec2 = Some(k); }
        } else if !d.glass && d.tint.iter().any(|c| (c - 1.0).abs() > 0.01) {
            tint = Some(d.tint); // lens / sr2-carsimple1 / sr2-cardiffuse1 colour (linear, as the car path)
            if m.diffuse.is_none() { m.diffuse = Some(white.clone()); }
        } else if !d.glass && d.shader_name.starts_with("bb-simple") && (0..3).any(|i| (d.colour[i] - 1.0).abs() > 0.01) {
            // GUESSED: bb-simple3 consts_b[0..3] = colour multiplier (yacht deck: one texture, 0.93 grey vs teak 0.73 0.66 0.52)
            tint = Some(lin(&d.colour[..3]));
        }
        for t in [&mut m.diffuse, &mut m.normal, &mut m.spec] {
            if let Some(k) = t.clone() && k != white && k != grey && !self.have(&k, name) { *t = None; }
        }
        if m.glass && d.diffuse.is_none() { m.diffuse = None; }
        if m.diffuse.is_none() && !m.glass { m.diffuse = Some(if tint.is_some() { white.clone() } else { grey.clone() }); }
        let mi = self.push(m, tint);
        self.mat_of.push((sm, mi));
        if let Some(k) = dec2 {
            let om = self.push(Sr2CarMat { diffuse: Some(k), ..Default::default() }, None);
            self.ov.push((mi, om));
        }
        Some(mi)
    }
}

/// decal86c: STILWATER_DECAL86 (DEFAULT ON, =0 old): boat/heli decal geometry (retail separate decal meshes such as yacht02
/// mat #23 bb-simple3 'dcl_boat_prison.tga', and the boat79 Decal_map_2 overlay copies) is drawn coplanar with the hull it sits on
/// with no depth bias -> z-fighting = the 'flickering text on the boat' (user c86_2). Fix: those vertices are lifted DECAL86_EPS
/// (GUESSED 6 mm, retail D3D depth-bias values unknown) along their normal, = a geometric polygon offset; decals also draw after the base.
pub(crate) fn decal86_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_DECAL86").map_or(true, |v| v.trim() != "0"))
}
fn eps86() -> f32 {
    static V: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_DECAL86_EPS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0.006))
}
/// decal86c: source-space position lifted along its (source-space) normal when DECAL86 is on.
fn off86(p: [f32; 3], n: [f32; 3]) -> [f32; 3] {
    if !decal86_on() { return p; }
    let n = glam::Vec3::from(n).normalize_or_zero() * eps86();
    [p[0] + n.x, p[1] + n.y, p[2] + n.z]
}
/// decal86c: a retail separate decal mesh (non-paint, non-glass material whose colour map is a dcl_* decal texture).
fn decal86_mesh(pre: &[Pre79], sm: u16) -> bool {
    pre.get(sm as usize).is_some_and(|p| !p.d.paint && !p.d.glass && !p.d.skip && p.d.diffuse.as_deref().is_some_and(|k| { let l = k.to_ascii_lowercase(); l.contains(":dcl_") || l.starts_with("dcl_") }))
}
/// decal86c: submesh [a, b) of a decal mesh with its own lifted vertices (the hull keeps its shared ones).
fn push86(g: &mut sr_vehicle::Geometry, lod: &sr_formats::sr2_vehicle::Sr2Lod, a: usize, b: usize, mi: u16, pos: &dyn Fn([f32; 3]) -> [f32; 3]) {
    let first = g.indices.len() as u32;
    for t in lod.indices[a.min(lod.indices.len())..b.min(lod.indices.len())].chunks_exact(3) {
        let base = g.positions.len() as u32;
        for &i in t {
            let v = &lod.vertices[i as usize];
            g.positions.push(pos(off86(v.pos, v.normal)));
            g.normals.push([-v.normal[0], v.normal[1], v.normal[2]]);
            g.uvs.push(v.uv);
            g.uvs1.push(v.uv1);
        }
        g.indices.extend_from_slice(&[base, base + 2, base + 1]); // mirrored x flips the winding
    }
    let n = g.indices.len() as u32 - first;
    if n > 0 { g.draws.push((first, n, mi)); }
}
/// decal86c probe (STILWATER_DECAL86_LOG=1, log only): for each decal-mesh / overlay submesh, signed distance (along the decal
/// normal) from its triangle centroids to the nearest parallel non-decal triangle plane under it.
fn probe86(name: &str, lod: &sr_formats::sr2_vehicle::Sr2Lod, pre: &[Pre79]) {
    if !std::env::var("STILWATER_DECAL86_LOG").is_ok_and(|v| v.trim() == "1") { return; }
    use glam::Vec3;
    let tri = |t: &[u32]| { let p = |k: usize| Vec3::from(lod.vertices[t[k] as usize].pos); (p(0), p(1), p(2)) };
    let mut hull: Vec<(Vec3, Vec3, Vec3, Vec3)> = Vec::new();
    for sm in &lod.submeshes {
        if decal86_mesh(pre, sm.material) || pre.get(sm.material as usize).is_some_and(|p| p.d.skip || p.d.glass) { continue; }
        let (a, b) = (sm.first_index as usize, (sm.first_index + sm.index_count) as usize);
        for t in lod.indices[a.min(lod.indices.len())..b.min(lod.indices.len())].chunks_exact(3) {
            let (p0, p1, p2) = tri(t);
            let n = (p1 - p0).cross(p2 - p0).normalize_or_zero();
            if n != Vec3::ZERO { hull.push((p0, p1, p2, n)); }
        }
    }
    let inside = |q: Vec3, h: &(Vec3, Vec3, Vec3, Vec3)| {
        let (a, b, c, n) = *h;
        let s = |u: Vec3, v: Vec3| (v - u).cross(q - u).dot(n);
        let (x, y, z) = (s(a, b), s(b, c), s(c, a));
        (x >= -1e-4 && y >= -1e-4 && z >= -1e-4) || (x <= 1e-4 && y <= 1e-4 && z <= 1e-4)
    };
    for sm in &lod.submeshes {
        let dm = decal86_mesh(pre, sm.material);
        if !dm { continue; }
        let (a, b) = (sm.first_index as usize, (sm.first_index + sm.index_count) as usize);
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        let mut ds: Vec<f32> = Vec::new();
        let mut none = 0;
        for t in lod.indices[a.min(lod.indices.len())..b.min(lod.indices.len())].chunks_exact(3) {
            let (p0, p1, p2) = tri(t);
            lo = lo.min(p0).min(p1).min(p2); hi = hi.max(p0).max(p1).max(p2);
            let c = (p0 + p1 + p2) / 3.0;
            let vn = (Vec3::from(lod.vertices[t[0] as usize].normal) + Vec3::from(lod.vertices[t[1] as usize].normal) + Vec3::from(lod.vertices[t[2] as usize].normal)).normalize_or_zero();
            let mut best: Option<f32> = None;
            for h in &hull {
                if h.3.dot(vn).abs() < 0.9 { continue; }
                let d = (c - h.0).dot(h.3);
                let q = c - h.3 * d;
                if d.abs() > 0.3 || !inside(q, h) { continue; }
                let sd = (c - q).dot(vn);
                if best.is_none_or(|b: f32| sd.abs() < b.abs()) { best = Some(sd); }
            }
            match best { Some(d) => ds.push(d), None => none += 1 }
        }
        ds.sort_by(|a, b| a.total_cmp(b));
        let pct = |f: f32| ds.get(((ds.len() as f32 - 1.0) * f) as usize).copied().unwrap_or(f32::NAN);
        let co = ds.iter().filter(|d| d.abs() < 0.0005).count();
        log::info!("decal86 probe {name}: decal mesh mat {} ({:?}) tris {} bbox {lo:?}..{hi:?} hull-under {} (none {none}) dist min {:.4} p10 {:.4} med {:.4} p90 {:.4} max {:.4} coplanar(<0.5mm) {co}",
            sm.material, pre.get(sm.material as usize).and_then(|p| p.d.diffuse.clone()), sm.index_count / 3, ds.len(), pct(0.0), pct(0.1), pct(0.5), pct(0.9), pct(1.0));
    }
}

/// boat79: DECAL73 overlay: the triangles of submesh [a, b) again with uv = uv2, CLIPPED to the decal square uv2 0..1 (= retail clamp
/// addressing with a transparent decal border; the car path's whole triangles wrapped: heli 'CEPOLICE!' / 'POLICEPO', job 9824).
pub(crate) fn overlay79(g: &mut sr_vehicle::Geometry, lod: &sr_formats::sr2_vehicle::Sr2Lod, a: usize, b: usize, om: u16, pos: &dyn Fn([f32; 3]) -> [f32; 3]) {
    type V = ([f32; 3], [f32; 3], [f32; 2]);
    let lerp = |p: &V, q: &V, t: f32| -> V {
        let l3 = |x: [f32; 3], y: [f32; 3]| [x[0] + (y[0] - x[0]) * t, x[1] + (y[1] - x[1]) * t, x[2] + (y[2] - x[2]) * t];
        (l3(p.0, q.0), l3(p.1, q.1), [p.2[0] + (q.2[0] - p.2[0]) * t, p.2[1] + (q.2[1] - p.2[1]) * t])
    };
    let first = g.indices.len() as u32;
    for t in lod.indices[a.min(lod.indices.len())..b.min(lod.indices.len())].chunks_exact(3) {
        let mut poly: Vec<V> = t.iter().map(|&i| { let v = &lod.vertices[i as usize]; (v.pos, v.normal, v.uv2) }).collect();
        // Sutherland-Hodgman against u >= 0, u <= 1, v >= 0, v <= 1
        for (axis, keep_ge, edge) in [(0usize, true, 0.0f32), (0, false, 1.0), (1, true, 0.0), (1, false, 1.0)] {
            if poly.is_empty() { break; }
            let d = |v: &V| if keep_ge { v.2[axis] - edge } else { edge - v.2[axis] };
            let mut out = Vec::with_capacity(poly.len() + 2);
            for k in 0..poly.len() {
                let (p, q) = (&poly[k], &poly[(k + 1) % poly.len()]);
                let (dp, dq) = (d(p), d(q));
                if dp >= 0.0 { out.push(*p); }
                if (dp >= 0.0) != (dq >= 0.0) { out.push(lerp(p, q, dp / (dp - dq))); }
            }
            poly = out;
        }
        if poly.len() < 3 { continue; }
        let base = g.positions.len() as u32;
        for v in &poly {
            let n = glam::Vec3::new(-v.1[0], v.1[1], v.1[2]).normalize_or_zero();
            g.positions.push(pos(off86(v.0, v.1))); // decal86c: lifted off the hull (was coplanar -> z-fight)
            g.normals.push(n.into());
            g.uvs.push(v.2);
            g.uvs1.push(v.2);
        }
        for k in 1..poly.len() as u32 - 1 { g.indices.extend_from_slice(&[base, base + k + 1, base + k]); } // mirrored x flips the winding
    }
    let n = g.indices.len() as u32 - first;
    if n > 0 { g.draws.push((first, n, om)); }
}

/// boat79 QA: STILWATER_BOAT79_CAM="secs:token,r,h,deg/s,start deg;secs:token,..." = orbit camera round the first shown mission
/// vehicle whose name or kind contains token (from `secs` after the first drawn mission vehicle). Unset = nothing.
static CAM79: std::sync::Mutex<Option<(Vec3, Vec3)>> = std::sync::Mutex::new(None);
pub(crate) fn qa_cam79() -> Option<(Vec3, Vec3)> { *CAM79.lock().ok()? }
fn cam79_update(io: &Io) {
    let Ok(spec) = std::env::var("STILWATER_BOAT79_CAM") else { return };
    static T0: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    let t = now77() - *T0.get_or_init(now77);
    let mut pick = None;
    for e in spec.split(';') {
        let Some((s, rest)) = e.split_once(':') else { continue };
        if s.trim().parse::<f32>().is_ok_and(|s| s <= t) { pick = Some(rest.to_string()); }
    }
    let out = pick.and_then(|rest| {
        let f: Vec<&str> = rest.split(',').collect();
        let tok = f.first()?.trim().to_ascii_lowercase();
        let n = |i: usize, d: f32| f.get(i).and_then(|x| x.trim().parse::<f32>().ok()).unwrap_or(d);
        let (r, h, w, a0) = (n(1, 14.0), n(2, 5.0), n(3, 20.0), n(4, 0.0));
        let mut vs: Vec<(&String, &Veh)> = io.vehicles.iter().filter(|(k, v)| v.shown && !v.destroyed && (k.to_ascii_lowercase().contains(&tok) || v.kind.to_ascii_lowercase().contains(&tok))).collect();
        vs.sort_by(|a, b| a.0.cmp(b.0));
        let v = vs.first()?.1;
        let xf = xform62(v);
        let a = (a0 + w * t).to_radians();
        Some((xf.transform_point3(Vec3::new(r * a.sin(), h, r * a.cos())), xf.transform_point3(Vec3::Y * 1.0)))
    });
    if let Ok(mut g) = CAM79.lock() { *g = out; }
}

fn now77() -> f32 { static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new(); T0.get_or_init(std::time::Instant::now).elapsed().as_secs_f32() }

/// engine transform of a game-space vehicle (GUESSED: cts yaw like npcs, engine mirrors X -> -yaw)
pub(crate) fn xform62(v: &Veh) -> Mat4 {
    let m = Mat4::from_rotation_translation(Quat::from_rotation_y(-v.yaw), Vec3::new(-v.pos.x, v.pos.y, v.pos.z));
    // boatmov79: boat hull heave / pitch / roll (sr2_boatmov79 motion) -> draw, riders' seats, camera share one pose
    if v.mov79 != Vec3::ZERO && (crate::sr2_boatmov79::on() || v.destroyed) { m * Mat4::from_translation(Vec3::Y * v.mov79.x) * Mat4::from_rotation_x(v.mov79.y) * Mat4::from_rotation_z(v.mov79.z) } else { m } // wreck80: wreck pitch / roll (destroyed)
}

impl Vehs62 {
    /// per frame (main thread): start loads for newly shown kinds, upload finished ones.
    pub(crate) fn frame(&mut self, renderer: &mut Renderer, io: &Io) {
        if !on62() { return; }
        for v in io.vehicles.values() {
            if !v.shown || v.kind.is_empty() { continue; }
            let k = v.kind.to_ascii_lowercase();
            if !self.asked.insert(k.clone()) { continue; }
            let tx = self.tx.clone();
            log::info!("flow62: loading vehicle kind {k}");
            std::thread::spawn(move || { let r = load62(&k); let _ = tx.send((k, r)); });
        }
        while let Ok((k, r)) = self.rx.try_recv() {
            match r {
                Ok((mut data, seats, rotors)) => match { let rotors: Vec<(Vec3, bool)> = if rotors.is_empty() { rotors } else { data.car.wheels.iter().map(|w| rotors.get(w.part).copied().unwrap_or((Vec3::Y, true))).collect() }; (crate::drive::upload(renderer, &mut data), rotors) } { (m, rotors) => match m { // coord77: rotors in car-wheel order (= heli47 remap)
                    Some(m) => { log::info!("flow62: vehicle {k} uploaded ({} wheel parts, {} rotors, seats {seats:?})", m.wheels.len(), rotors.len()); self.models.insert(k, Model62 { m, seats, rotors }); }
                    None => log::warn!("flow62: vehicle {k}: upload failed"),
                } },
                Err(e) => log::warn!("flow62: vehicle {k}: {e:#}"),
            }
        }
    }

    /// draw every shown, intact mission vehicle.
    pub(crate) fn push<'a>(&'a self, io: &Io, out: &mut Vec<EntityInstance<'a>>) {
        if !on62() { return; }
        cam79_update(io); // boat79 QA camera
        let t = now77();
        crate::sr2_sea79::begin_draw(); // sea79: wake cards rebuilt below
        for (vname, v) in io.vehicles.iter() {
            if !v.shown || (v.destroyed && !crate::sr2_wreck80::drawn(vname)) { continue; } // wreck80: destroyed wrecks stay drawn
            if crate::sr2_missionveh65::owns(&v.kind) { continue; } // veh65: drawn as a physics car
            let Some(m) = self.models.get(&v.kind.to_ascii_lowercase()) else { continue };
            let mut xf = xform62(v);
            if crate::sr2_sea79::on() && !v.destroyed && v.kind.to_ascii_lowercase().contains("boat") { let mine = io.player_veh.as_deref().is_some_and(|p| p.eq_ignore_ascii_case(vname)); xf = crate::sr2_sea79::boat_draw(vname, xf, &m.seats, t, !mine && !crate::sr2_boatmov79::on()); /* boatmov79: one hull motion source (xform62) */ } // sea79: swell + wake (not the player's own boat hull)
            let paint = [0.85, 0.85, 0.85]; // GUESSED: no retail mission paint lookup yet
            let paint = if boat79_on() { crate::sr2_cars::livery71_paint(&v.kind).unwrap_or(paint) } else { paint }; // boat79: retail body paint group
            let paint = if v.destroyed { crate::sr2_wreck80::paint80(vname, paint) } else { paint }; // wreck80: charred wreck
            let paint = if v.destroyed { paint } else { crate::sr2_smoke80::scorch81(vname, paint) }; // smoke81: scorched hull by damage stage
            if !m.rotors.is_empty() && !v.destroyed { // wreck80: wreck pose from sr2_wreck80 (mov79)
                // coord77 ROTOR77: helis pitch nose-down with forward speed and bank into turns (from the script motion,
                // smoothed). Max 14 deg pitch at 20 m/s, bank from yaw rate, ~0.5 s smoothing: GUESSED (retail flight model not decoded).
                let mut tl = self.tilt77.borrow_mut();
                let e = tl.entry(vname.clone()).or_insert((v.pos, v.yaw, 0.0, 0.0, t));
                let dt = (t - e.4).max(0.0);
                if dt > 1e-3 {
                    let vel = (v.pos - e.0) / dt;
                    let fwd = Vec3::new(v.yaw.sin(), 0.0, v.yaw.cos());
                    let fs = vel.dot(fwd).clamp(-20.0, 20.0);
                    let mut dy = v.yaw - e.1; while dy > std::f32::consts::PI { dy -= std::f32::consts::TAU; } while dy < -std::f32::consts::PI { dy += std::f32::consts::TAU; }
                    let yr = (dy / dt).clamp(-1.5, 1.5);
                    let k = 1.0 - (-dt / 0.5).exp();
                    e.2 += ((fs / 20.0) * 14f32.to_radians() - e.2) * k;
                    e.3 += ((yr / 1.5) * 20f32.to_radians() - e.3) * k;
                    e.0 = v.pos; e.1 = v.yaw; e.4 = t;
                }
                let lift = m.seats.iter().find(|s| s.0.eq_ignore_ascii_case("driver")).map_or(1.0, |s| s.1.y.max(0.5));
                xf = xf * Mat4::from_translation(Vec3::Y * lift) * Mat4::from_rotation_x(e.2) * Mat4::from_rotation_z(e.3) * Mat4::from_translation(-Vec3::Y * lift);
            }
            if !v.destroyed { crate::sr2_smoke80::veh80(vname, &v.kind, xf, &m.seats, io.player_veh.as_deref().is_some_and(|p| p.eq_ignore_ascii_case(vname))); } // smoke80: damage smoke / fire at the car_pc engine point (wreck80: not wrecks - burn80)
            crate::sr2_look81::drawn81(vname, xform62(v), xf); // look81
            out.push(EntityInstance { model: &m.m.body, transform: xf, palette: None, paint });
            for (wi, rest, gm) in &m.m.wheels {
                let spin = match m.rotors.get(*wi) { Some((axis, main)) => Mat4::from_axis_angle(*axis, t * if *main { 24.0 } else { 70.0 }), None => Mat4::IDENTITY }; // coord77: rad/s GUESSED
                out.push(EntityInstance { model: gm, transform: xf * *rest * spin, palette: None, paint });
            }
        }
    }

    /// seat `i` of a vehicle kind (engine car space): 0 = retail 'driver' point, i = 'passenger_i' point
    /// (car_pc points, VERIFIED names boat_yacht02 / car_4dr_police01 / heli_4dr_police01); mirrored driver if missing (GUESSED).
    pub(crate) fn seat(&self, kind: &str, i: usize) -> Option<Vec3> {
        let m = self.models.get(&kind.to_ascii_lowercase())?;
        let want = if i == 0 { "driver".to_string() } else { format!("passenger_{i}") };
        if let Some(p) = m.seats.iter().find(|s| s.0.eq_ignore_ascii_case(&want)) { return Some(p.1); }
        let d = m.seats.iter().find(|s| s.0.eq_ignore_ascii_case("driver")).map(|s| s.1)?;
        Some(Vec3::new(if i % 2 == 0 { d.x } else { -d.x }, d.y, d.z - 0.9 * (i / 2) as f32))
    }

    /// flow62: where the player stands while riding (engine feet, facing) - his seat in the vehicle (seat 1 = passenger,
    /// GUESSED: tss01 Carlos drives the boat, the player defends it from the passenger side).
    pub(crate) fn ride(&self, io: &Io) -> Option<(Vec3, f32)> {
        if !on62() { return None; }
        let vn = io.player_veh.as_ref()?.to_ascii_lowercase();
        let v = io.vehicles.get(&vn).filter(|v| v.shown)?;
        let k = io.seat62.iter().find(|(n, _)| n.starts_with('#')).map_or(1, |(_, k)| *k); // tss01: seat 4 = passenger_4 (aft deck)
        let seat = self.seat(&v.kind, k).unwrap_or(Vec3::ZERO);
        Some((xform62(v).transform_point3(seat), v.yaw))
    }
}

/// flow62: CPU side of one mission vehicle (thread). cutboat82: pub(crate) (cutscene vehicles, sr2_cutscene). Wheeled cars = sr2_cars (real wheels); boats / helis / anything
/// without >= 2 wheel hubs = every shown part as one rigid body (rotors static, GUESSED until a spin is wanted).
pub(crate) fn load62(name: &str) -> anyhow::Result<(crate::drive::CarData, Vec<(String, Vec3)>, Vec<(Vec3, bool)>)> {
    use crate::sr2_cars::{Sr2CarMat, Sr2CarModel};
    use sr_formats::sr2_vehicle as sv;
    use sr_vehicle::Geometry;
    let v = sv::load_sr2_vehicle(name).map_err(|e| anyhow::anyhow!("{e}"))?;
    let hubs = v.parts.iter().filter(|p| p.block.is_none() && (p.kind == 2 || p.kind == 3)).count();
    let pts: Vec<(String, Vec3)> = v.points.iter().map(|p| (p.name.clone(), Vec3::new(-p.pos[0], p.pos[1], p.pos[2]))).collect();
    log::info!("flow62: {name}: {} parts, {hubs} wheel hubs, points {:?}", v.parts.len(), v.points.iter().map(|p| p.name.as_str()).collect::<Vec<_>>());
    if hubs >= 2 {
        let m = crate::sr2_cars::load_model(name)?;
        let (car, tex) = crate::sr2_cars::build_car(name, m);
        return Ok((crate::drive::CarData::new_sr2(car, Default::default(), tex), pts, Vec::new()));
    }
    let vids = crate::sr2_look81::variant(name).and_then(|vn| crate::sr2_look81::vids81(name, &vn)).filter(|_| v.default_vids.is_some()).or_else(|| v.default_vids.clone()).unwrap_or_default(); // look81: mission Variant parts (police boat light-bar top)
    let hidden: HashSet<String> = (0..v.parts.len()).filter(|&i| v.default_vids.is_some() && !v.part_visible(i, &vids)).map(|i| v.parts[i].name.clone()).collect();
    // coord77 ROTOR77: helis: kind-27 parts (rotors, VERIFIED heli47) grouped by their top kind-27 ancestor, cut out of the body
    let heli = rotor77_on() && name.to_ascii_lowercase().contains("heli");
    let mut root_of: HashMap<usize, usize> = HashMap::new();
    if heli {
        for (i, p) in v.parts.iter().enumerate() {
            if p.kind != 27 || hidden.contains(&p.name) { continue; }
            let mut r = i;
            for _ in 0..16 { let par = v.parts[r].parent; if par >= 0 && v.parts.get(par as usize).is_some_and(|q| q.kind == 27) { r = par as usize } else { break } }
            root_of.insert(i, r);
        }
    }
    let rotor_names: HashSet<String> = root_of.keys().map(|&i| v.parts[i].name.clone()).collect();
    let lod = v.assemble(0, &|n: &str| !hidden.contains(n) && !rotor_names.contains(n));
    if lod.indices.is_empty() { anyhow::bail!("no triangles"); }
    let draws = crate::sr2_assets::mesh_file(&format!("{name}.car_pc")).and_then(|d| crate::sr2_assets::car_draws(&d)).map(|x| x.1);
    let b79 = boat79_on(); // boat79
    let liv79 = if b79 && crate::sr2_cars::livery71_on() { crate::sr2_cars::livery71v(name, crate::sr2_look81::want81(name).as_deref()) } else { None }; // look81: mission Variant (tss01 police boats 'Police')
    let pre = if b79 { pre79(name, liv79.as_ref()) } else { Vec::new() };
    let mut st79 = Mats79::default();
    if b79 { probe86(name, &lod, &pre); } // decal86c (log only)
    let grey = format!("sr2grey_{name}");
    let (mut mats, mut mat_of, mut tex_keys): (Vec<Sr2CarMat>, Vec<(u16, u16)>, Vec<String>) = (Vec::new(), Vec::new(), Vec::new());
    let mut g = Geometry::default();
    for x in &lod.vertices {
        g.positions.push([-x.pos[0], x.pos[1], x.pos[2]]);
        g.normals.push([-x.normal[0], x.normal[1], x.normal[2]]);
        g.uvs.push(x.uv);
        g.uvs1.push(x.uv1);
    }
    for sm in &lod.submeshes {
        if b79 {
            // boat79: car-path materials + DECAL73 overlay
            let Some(mi) = st79.get(name, sm.material, &pre, liv79.as_ref()) else { continue };
            let first = g.indices.len() as u32;
            let (a, b) = (sm.first_index as usize, (sm.first_index + sm.index_count) as usize);
            if decal86_on() && decal86_mesh(&pre, sm.material) { push86(&mut g, &lod, a, b, mi, &|p| [-p[0], p[1], p[2]]); continue; } // decal86c
            for t in lod.indices[a.min(lod.indices.len())..b.min(lod.indices.len())].chunks_exact(3) { g.indices.extend_from_slice(&[t[0], t[2], t[1]]); }
            g.draws.push((first, g.indices.len() as u32 - first, mi));
            if let Some(&(_, om)) = st79.ov.iter().find(|o| o.0 == mi) { overlay79(&mut g, &lod, a, b, om, &|p| [-p[0], p[1], p[2]]); }
            continue;
        }
        let d = draws.as_ref().and_then(|d| d.get(sm.material as usize));
        if d.is_some_and(|d| d.skip) { continue; }
        let mi = match mat_of.iter().find(|m| m.0 == sm.material) {
            Some(m) => m.1,
            None => {
                let mut m = Sr2CarMat { diffuse: Some(grey.clone()), ..Default::default() };
                if let Some(d) = d {
                    for k in [&d.diffuse, &d.normal, &d.spec].into_iter().flatten() { if !tex_keys.contains(k) { tex_keys.push(k.clone()); } }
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
        for t in lod.indices[a.min(lod.indices.len())..b.min(lod.indices.len())].chunks_exact(3) { g.indices.extend_from_slice(&[t[0], t[2], t[1]]); } // mirrored x flips the winding
        g.draws.push((first, g.indices.len() as u32 - first, mi));
    }
    // coord77 ROTOR77: rotor groups -> wheel models (pivot = root part world pos, axis main = up, else thinner x/z extent)
    let mut wheels77 = Vec::new();
    let mut rotors77 = Vec::new();
    let mut roots: Vec<usize> = root_of.values().copied().collect::<HashSet<_>>().into_iter().collect();
    roots.sort();
    let main_pt = v.point("rotor_main").map(|p| p.pos);
    let main_root = roots.iter().copied().min_by(|&a, &b| {
        let d = |r: usize| { let w = v.part_world(r).1; main_pt.map_or(-w[1], |m| (w[0] - m[0]).powi(2) + (w[2] - m[2]).powi(2) + 0.1 * (w[1] - m[1]).powi(2)) };
        d(a).total_cmp(&d(b))
    });
    for &r in &roots {
        let names: HashSet<String> = root_of.iter().filter(|(_, rr)| **rr == r).map(|(&i, _)| v.parts[i].name.clone()).collect();
        let rl = v.assemble(0, &|n: &str| names.contains(n));
        if rl.indices.is_empty() { continue; }
        let c = v.part_world(r).1;
        let main = Some(r) == main_root;
        let axis = if main { Vec3::Y } else {
            let blades: HashSet<String> = names.iter().filter(|n| **n != v.parts[r].name).cloned().collect();
            let bl = if blades.is_empty() { rl.clone() } else { v.assemble(0, &|n: &str| blades.contains(n)) };
            let (lo, hi) = bl.bbox().unwrap_or(([0.0; 3], [0.0; 3]));
            if (hi[0] - lo[0]) <= (hi[2] - lo[2]) { Vec3::X } else { Vec3::Z }
        };
        let mut rg = Geometry::default();
        for x in &rl.vertices {
            rg.positions.push([-x.pos[0] + c[0], x.pos[1] - c[1], x.pos[2] - c[2]]);
            rg.normals.push([-x.normal[0], x.normal[1], x.normal[2]]);
            rg.uvs.push(x.uv);
            rg.uvs1.push(x.uv1);
        }
        for sm in &rl.submeshes {
            if b79 {
                let Some(mi) = st79.get(name, sm.material, &pre, liv79.as_ref()) else { continue }; // boat79
                let first = rg.indices.len() as u32;
                let (a, b) = (sm.first_index as usize, (sm.first_index + sm.index_count) as usize);
                if decal86_on() && decal86_mesh(&pre, sm.material) { push86(&mut rg, &rl, a, b, mi, &|p| [-p[0] + c[0], p[1] - c[1], p[2] - c[2]]); continue; } // decal86c
                for t in rl.indices[a.min(rl.indices.len())..b.min(rl.indices.len())].chunks_exact(3) { rg.indices.extend_from_slice(&[t[0], t[2], t[1]]); }
                rg.draws.push((first, rg.indices.len() as u32 - first, mi));
                if let Some(&(_, om)) = st79.ov.iter().find(|o| o.0 == mi) { overlay79(&mut rg, &rl, a, b, om, &|p| [-p[0] + c[0], p[1] - c[1], p[2] - c[2]]); }
                continue;
            }
            let d = draws.as_ref().and_then(|d| d.get(sm.material as usize));
            if d.is_some_and(|d| d.skip) { continue; }
            let mi = match mat_of.iter().find(|m| m.0 == sm.material) {
                Some(m) => m.1,
                None => {
                    let mut m = Sr2CarMat { diffuse: Some(grey.clone()), ..Default::default() };
                    if let Some(d) = d {
                        for k in [&d.diffuse, &d.normal, &d.spec].into_iter().flatten() { if !tex_keys.contains(k) { tex_keys.push(k.clone()); } }
                        m = Sr2CarMat { diffuse: d.diffuse.clone().or(m.diffuse), normal: d.normal.clone(), spec: d.spec.clone(), paint: d.paint, glass: d.glass, ..Default::default() };
                        if m.glass && d.diffuse.is_none() { m.diffuse = None; }
                    }
                    mats.push(m);
                    mat_of.push((sm.material, (mats.len() - 1) as u16));
                    (mats.len() - 1) as u16
                }
            };
            let first = rg.indices.len() as u32;
            let (a, b) = (sm.first_index as usize, (sm.first_index + sm.index_count) as usize);
            for t in rl.indices[a.min(rl.indices.len())..b.min(rl.indices.len())].chunks_exact(3) { rg.indices.extend_from_slice(&[t[0], t[2], t[1]]); }
            rg.draws.push((first, rg.indices.len() as u32 - first, mi));
        }
        log::info!("flow62: {name} rotor77 group '{}' ({} parts) pivot {:?} axis {axis:?} main {main}", v.parts[r].name, names.len(), Vec3::new(-c[0], c[1], c[2]));
        wheels77.push(crate::sr2_cars::Sr2Wheel { center: Vec3::new(-c[0], c[1], c[2]), radius: 0.3, width: 0.3, steered: false, geometry: rg });
        rotors77.push((axis, main));
    }
    let mut textures = vec![crate::entities::Rgba { name: grey.clone(), w: 1, h: 1, rgba: vec![150, 150, 155, 255] }];
    let mut have = HashSet::new();
    for k in &tex_keys {
        if let Some((w, h, rgba)) = crate::sr2_assets::rgba(k, &[name]) { have.insert(k.to_ascii_lowercase()); textures.push(crate::entities::Rgba { name: k.to_ascii_lowercase(), w, h, rgba }); }
    }
    for m in &mut mats {
        for t in [&mut m.diffuse, &mut m.normal, &mut m.spec] { if t.as_ref().is_some_and(|n| *n != grey && !have.contains(&n.to_ascii_lowercase())) { *t = None; } }
        if m.diffuse.is_none() && !m.glass { m.diffuse = Some(grey.clone()); }
    }
    let (lo, hi) = lod.bbox().unwrap_or(([0.0; 3], [0.0; 3]));
    log::info!("flow62: {name} rigid SR2 mesh: {} verts, {} mats, textures {}/{}, bbox {lo:?}..{hi:?}", g.positions.len(), mats.len(), have.len(), tex_keys.len());
    let seats = pts.iter().filter(|p| p.0.eq_ignore_ascii_case("driver")).cloned().collect();
    if b79 {
        // boat79: car-path materials; body paint group (carpaint colour with most triangles) -> instance paint (linear, as livery71)
        let white = format!("sr2white_{name}");
        let mut textures = vec![crate::entities::Rgba { name: grey.clone(), w: 1, h: 1, rgba: vec![150, 150, 155, 255] }, crate::entities::Rgba { name: white.clone(), w: 1, h: 1, rgba: vec![255, 255, 255, 255] }];
        textures.append(&mut st79.tex);
        let mut groups: Vec<([f32; 3], usize)> = Vec::new();
        for &(_, count, mi) in g.draws.iter().chain(wheels77.iter().flat_map(|w| w.geometry.draws.iter())) {
            let Some(m) = st79.mats.get(mi as usize).filter(|m| m.paint) else { continue };
            let Some((_, c)) = m.consts.iter().find(|(h, _)| *h == 0x3e34_4564) else { continue };
            match groups.iter_mut().find(|x| (0..3).all(|i| (x.0[i] - c[i]).abs() < 0.01)) { Some(x) => x.1 += count as usize, None => groups.push(([c[0], c[1], c[2]], count as usize)) }
        }
        if let Some(x) = groups.iter().max_by_key(|x| x.1) && let Ok(mut p) = crate::sr2_cars::LIVERY71_PAINT.lock() {
            p.get_or_insert_with(Default::default).insert(name.to_ascii_lowercase(), [x.0[0].max(0.0).powf(2.2), x.0[1].max(0.0).powf(2.2), x.0[2].max(0.0).powf(2.2)]);
        }
        log::info!("boat79: {name}: {} mats ({} decal overlays), {} textures {:?}, paint groups {groups:?}, livery {:?}", st79.mats.len(), st79.ov.len(), textures.len(), textures.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), liv79.as_ref().map(|l| &l.decals));
        for (i, m) in st79.mats.iter().enumerate() { log::info!("boat79: {name} mat {i}: diffuse {:?} decal {:?} paint {} glass {} tint {:?} base {:?}", m.diffuse, m.decal, m.paint, m.glass, st79.tints[i], m.consts.iter().find(|(h, _)| *h == 0x3e34_4564).map(|x| x.1)); }
        let model = Sr2CarModel { name: name.to_string(), body: g, mats: st79.mats, textures, seats, wheels: wheels77, mat_tints: st79.tints, ..Default::default() };
        let (car, tex) = crate::sr2_cars::build_car(name, model);
        return Ok((crate::drive::CarData::new_sr2(car, Default::default(), tex), pts, rotors77));
    }
    let model = Sr2CarModel { name: name.to_string(), body: g, mats, textures, seats, wheels: wheels77, ..Default::default() };
    let (car, tex) = crate::sr2_cars::build_car(name, model);
    Ok((crate::drive::CarData::new_sr2(car, Default::default(), tex), pts, rotors77))
}
