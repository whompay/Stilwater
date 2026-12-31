// SPDX-License-Identifier: Apache-2.0
//! bldmod (USER s160): replace a map building with a custom one (first: run-down 80s bowling alley on the burnt-out
//! wreckBS lot, sr_chunk10).
//!
//! Folder `<exe dir>/buildmods` (or STILWATER_BLDMOD_DIR), one `<name>.bld` text manifest per building:
//!   mesh <file>.swpm            render mesh in ENGINE WORLD space (format: propmod.rs)
//!   col <file>.swcol            collision: "SWCL", u32 1, u32 vertex count, u32 triangle count, f32x3 verts, u32x3 tris
//!   host <chunk stem>           chunk whose collision gets the new triangles (e.g. sr_chunk10)
//!   remove <chunk stem> <object name | #instance> ...   static objects cut from that chunk (render, far copy, collision)
//! Removed objects are cut from the chunk BEFORE doors / props are extracted, so nothing of them is drawn or collides.
//! STILWATER_BLDMOD=0 = off (stock map).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use glam::{Mat4, Vec3};
use sr_render::{EntityDraw, EntityInstance, EntityShade, GpuModel, ModelVertex, Renderer};

pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BLDMOD").map_or(true, |v| v.trim() != "0"))
}

/// int160 BOWL160 (default ON, STILWATER_BOWL160=0 = old: those manifest lines are ignored): extra .bld lines
///   shade <si>                        whole model self-lit (entity SELF64 term, 0.6 = lit room, 1+ = glowing panels / neon)
///   dist <m>                          draw distance of this model (interiors: short)
///   clip <chunk> x0 z0 x1 z1 <objects..>  render + collision triangles of those objects centred in the rect are dropped
///   navcut x0 z0 x1 z1                footprint closed to ped navigation (ped_nav wet())
///   glow <texture> <si>               draws of that texture self-lit at night (si), 30 % of it by day (signs); `_cut` in a texture
///                                     name = alpha-tested (cut-out) draw
///   light x y z r g b radius k        interior point light (engine space, gamma colour) while the camera is within 70 m
///   door <file.swpm> <name> hx hy hz yaw dir width height   swing door leaf (mesh in hinge space: origin on the hinge at mid
///                                     height, +Y up, leaf along dir * +X), joins doors.rs (press E / pushed by peds)
pub fn bowl160_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BOWL160").map_or(true, |v| v.trim() != "0"))
}

/// int160: a door leaf of a custom building (hinge space mesh).
struct DoorSrc {
    name: String,
    hinge: Mat4,
    dir: f32,
    width: f32,
    height: f32,
    verts: Vec<ModelVertex>,
    idx: Vec<u32>,
    draws: Vec<(u32, u32, Option<String>, bool)>,
}

/// Draw distance of the new buildings (m). The stock far layer draws to the far plane.
const DRAW_DIST: f32 = 1500.0;

struct Bld {
    name: String,
    host: String,
    removes: Vec<(String, Vec<String>)>,
    verts: Vec<ModelVertex>,
    idx: Vec<u32>,
    draws: Vec<(u32, u32, Option<String>, bool)>,
    texs: Vec<(String, u32, u32, Vec<Vec<u8>>)>,
    col_v: Vec<[f32; 3]>,
    col_t: Vec<[u32; 3]>,
    center: Vec3,
    shade160: Option<f32>,                // int160
    dist160: f32,                         // int160
    lights160: Vec<(Vec3, Vec3, f32, f32)>, // int160: pos, colour, radius, intensity
    doors160: Vec<DoorSrc>,               // int160
    glow160: Vec<(String, f32)>,          // int160: texture -> self-lit strength at night (signs)
    navcut160: Vec<[f32; 4]>,             // int160: x0 z0 x1 z1 (engine) closed to ped navigation
    dyn161: Vec<(String, Vec<ModelVertex>, Vec<u32>, Vec<(u32, u32, Option<String>, bool)>)>, // b161: 'dyn <name> <swpm>' = extra meshes drawn by code (bowling pins / ball)
    notes176: Vec<String>, // mods176: lines of a mod's .bld that are not understood
    clips160: Vec<(String, [f32; 5], Vec<String>)>, // int160: chunk, rect x0 z0 x1 z1 (+ b161 ymax, NaN = centre rule), object names
}

fn dir() -> Option<std::path::PathBuf> {
    if let Ok(d) = std::env::var("STILWATER_BLDMOD_DIR") {
        return Some(d.into());
    }
    std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.join("buildmods")))
}

struct Rd<'a>(&'a [u8], usize);
impl Rd<'_> {
    fn bytes(&mut self, n: usize) -> Option<&[u8]> {
        let s = self.0.get(self.1..self.1 + n)?;
        self.1 += n;
        Some(s)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.bytes(4)?.try_into().ok()?))
    }
    fn f32(&mut self) -> Option<f32> {
        Some(f32::from_le_bytes(self.bytes(4)?.try_into().ok()?))
    }
}

/// mods175: limits a mesh from a mod must keep (a bad count or range would abort or upset the GPU instead of failing to load).
fn sane175(m: &Mesh) -> bool {
    let (v, i, d, t) = m;
    v.iter().all(|v| v.pos.iter().chain(&v.normal).chain(&v.uv).all(|x| x.is_finite() && x.abs() < 1.0e6))
        && d.iter().all(|&(f, c, _, _)| f as u64 + c as u64 <= i.len() as u64)
        && d.len() <= 4096
        && t.iter().all(|(n, w, h, l)| {
            !n.is_empty() && n.len() < 200 && *w > 0 && *h > 0 && *w <= 8192 && *h <= 8192 && l.len() <= 14
                && l.iter().enumerate().all(|(k, b)| b.len() == ((*w as usize >> k).max(1)) * ((*h as usize >> k).max(1)) * 4)
        })
}

type Mesh = (Vec<ModelVertex>, Vec<u32>, Vec<(u32, u32, Option<String>, bool)>, Vec<(String, u32, u32, Vec<Vec<u8>>)>);

/// .swpm (see propmod.rs). Glass draws: texture name containing "glass".
fn parse_mesh(data: &[u8]) -> Option<Mesh> {
    let mut r = Rd(data, 0);
    if r.bytes(4)? != b"SWPM" || r.u32()? != 1 {
        return None;
    }
    let (nv, ni, nd, nt) = (r.u32()? as usize, r.u32()? as usize, r.u32()? as usize, r.u32()? as usize);
    if nv as u64 * 32 + ni as u64 * 4 + nd as u64 * 12 > data.len() as u64 {
        return None; // mods175: counts larger than the file (no huge allocation)
    }
    let mut verts = Vec::with_capacity(nv);
    for _ in 0..nv {
        let f: Vec<f32> = (0..8).map(|_| r.f32()).collect::<Option<_>>()?;
        verts.push(ModelVertex { pos: [f[0], f[1], f[2]], normal: [f[3], f[4], f[5]], uv: [f[6], f[7]], uv1: [0.0; 2], uv2: [0.0; 2] });
    }
    let mut idx: Vec<u32> = (0..ni).map(|_| r.u32()).collect::<Option<_>>()?;
    if idx.iter().any(|&i| i as usize >= nv) || ni % 3 != 0 {
        return None;
    }
    let mut d0 = Vec::new();
    for _ in 0..nd {
        d0.push((r.u32()?, r.u32()?, r.u32()?));
    }
    let mut texs = Vec::new();
    for _ in 0..nt {
        let n = r.u32()? as usize;
        let name = String::from_utf8(r.bytes(n)?.to_vec()).ok()?;
        let (w, h, nl) = (r.u32()?, r.u32()?, r.u32()?);
        let mut levels = Vec::new();
        for _ in 0..nl {
            let b = r.u32()? as usize;
            levels.push(r.bytes(b)?.to_vec());
        }
        if levels.first().map(Vec::len) != Some(w as usize * h as usize * 4) {
            return None;
        }
        texs.push((name, w, h, levels));
    }
    // Front faces wind with the vertex normals (engine handedness), as propmod.
    for t in idx.chunks_exact_mut(3) {
        let [a, b, c] = [t[0], t[1], t[2]].map(|i| Vec3::from(verts[i as usize].pos));
        let n: Vec3 = (0..3).map(|k| Vec3::from(verts[t[k] as usize].normal)).sum();
        if (b - a).cross(c - a).dot(n) < 0.0 {
            t.swap(1, 2);
        }
    }
    let draws = d0
        .iter()
        .map(|&(f, c, t)| {
            let name = texs.get(t as usize).map(|x| x.0.clone());
            let glass = name.as_deref().is_some_and(|n| n.contains("glass"));
            (f, c, name, glass)
        })
        .collect();
    Some((verts, idx, draws, texs))
}

fn parse_col(data: &[u8]) -> Option<(Vec<[f32; 3]>, Vec<[u32; 3]>)> {
    let mut r = Rd(data, 0);
    if r.bytes(4)? != b"SWCL" || r.u32()? != 1 {
        return None;
    }
    let (nv, nt) = (r.u32()? as usize, r.u32()? as usize);
    let v: Vec<[f32; 3]> = (0..nv).map(|_| Some([r.f32()?, r.f32()?, r.f32()?])).collect::<Option<_>>()?;
    let t: Vec<[u32; 3]> = (0..nt).map(|_| Some([r.u32()?, r.u32()?, r.u32()?])).collect::<Option<_>>()?;
    if t.iter().flatten().any(|&i| i as usize >= nv) {
        return None;
    }
    Some((v, t))
}

/// `strict` = a building of a mod (mods175): its files must be in its own folder, within the size limits and sane.
fn load(path: &std::path::Path, strict: bool) -> Result<Bld, String> {
    let base = path.parent().unwrap_or(std::path::Path::new("."));
    let read = |f: &str| -> Result<Vec<u8>, String> {
        if strict {
            crate::mods175::safe_file(base, f, crate::mods175::MAX_MESH).and_then(|p| crate::mods175::read_limited(&p, crate::mods175::MAX_MESH)).map_err(|e| format!("{f}: {e}"))
        } else {
            std::fs::read(base.join(f)).map_err(|e| format!("{f}: {e}"))
        }
    };
    let parse_mesh = |d: &[u8]| parse_mesh(d).filter(|m| !strict || sane175(m));
    let parse_col = |d: &[u8]| parse_col(d).filter(|(v, _)| !strict || v.iter().flatten().all(|x| x.is_finite() && x.abs() < 1.0e6));
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    // mods176: .obj models where a .swpm / .swcol can stand (textures carry the folder name: two mods may use the same names)
    let tag176 = format!("{}/{}", base.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
    let mesh_of = |f: &str| -> Result<Mesh, String> {
        if crate::mods176_obj::is_obj(f) {
            let m = crate::mods176_obj::load(base, f, &format!("{tag176}/{f}"))?;
            return if sane175(&m) { Ok(m) } else { Err(format!("{f}: bad numbers in the model")) };
        }
        parse_mesh(&read(f)?).ok_or(format!("{f}: bad .swpm"))
    };
    let mut place176 = None; // mods176: 'place x y z facing [scale]' = the model's own origin stands there, its front (+Z) looks that way
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut b = Bld { name, host: String::new(), removes: Vec::new(), verts: Vec::new(), idx: Vec::new(), draws: Vec::new(), texs: Vec::new(), col_v: Vec::new(), col_t: Vec::new(), center: Vec3::ZERO, shade160: None, dist160: DRAW_DIST, lights160: Vec::new(), doors160: Vec::new(), glow160: Vec::new(), navcut160: Vec::new(), clips160: Vec::new(), dyn161: Vec::new(), notes176: Vec::new() }; // int160; b161 dyn161
    for line in text.lines() {
        let w: Vec<&str> = line.split_whitespace().collect();
        match w.as_slice() {
            ["mesh", f] => {
                let (v, i, dr, t) = mesh_of(f)?;
                (b.verts, b.idx, b.draws, b.texs) = (v, i, dr, t);
            }
            ["col", f] => {
                (b.col_v, b.col_t) = if crate::mods176_obj::is_obj(f) { crate::mods176_obj::load_col(base, f)? } else { parse_col(&read(f)?).ok_or(format!("{f}: bad .swcol"))? };
            }
            ["host", c] => b.host = c.to_ascii_lowercase(),
            ["remove", c, rest @ ..] => b.removes.push((c.to_ascii_lowercase(), rest.iter().map(|s| s.to_ascii_lowercase()).collect())),
            // int160 BOWL160
            ["shade", k] if bowl160_on() => b.shade160 = k.parse().ok(),
            ["glow", t, k] if bowl160_on() => b.glow160.push((t.to_string(), k.parse().unwrap_or(1.0))),
            ["clip", c, x0, z0, x1, z1, names @ ..] if bowl160_on() => {
                if let (Ok(xa), Ok(za), Ok(xb), Ok(zb)) = (x0.parse::<f32>(), z0.parse::<f32>(), x1.parse::<f32>(), z1.parse::<f32>()) {
                    // b161 CLIP161: optional 'y<ymax>' before the names = keep straddling triangles, lower their inside vertices
                    let (ym, names) = match names.first().and_then(|t| t.strip_prefix('y')).and_then(|v| v.parse::<f32>().ok()) {
                        Some(v) if clip161_on() => (v, &names[1..]),
                        Some(_) => (f32::NAN, &names[1..]),
                        None => (f32::NAN, names),
                    };
                    b.clips160.push((c.to_ascii_lowercase(), [xa.min(xb), za.min(zb), xa.max(xb), za.max(zb), ym], names.iter().map(|s| s.to_ascii_lowercase()).collect()));
                }
            }
            ["navcut", x0, z0, x1, z1] if bowl160_on() => {
                if let (Ok(xa), Ok(za), Ok(xb), Ok(zb)) = (x0.parse::<f32>(), z0.parse::<f32>(), x1.parse::<f32>(), z1.parse::<f32>()) {
                    b.navcut160.push([xa.min(xb), za.min(zb), xa.max(xb), za.max(zb)]);
                }
            }
            ["dist", k] if bowl160_on() => b.dist160 = k.parse().unwrap_or(DRAW_DIST),
            // b161: a mesh the game code draws itself (Blds::dyn161 + its own transforms)
            ["dyn", dname, file] => {
                let (v, i, dr, t) = mesh_of(file)?;
                for tx in t {
                    if !b.texs.iter().any(|x| x.0 == tx.0) {
                        b.texs.push(tx);
                    }
                }
                b.dyn161.push((dname.to_string(), v, i, dr));
            }
            ["light", rest @ ..] if bowl160_on() && rest.len() == 8 => {
                let f: Vec<f32> = rest.iter().filter_map(|x| x.parse().ok()).collect();
                if f.len() == 8 {
                    b.lights160.push((Vec3::new(f[0], f[1], f[2]), Vec3::new(f[3], f[4], f[5]), f[6], f[7]));
                }
            }
            ["door", file, dname, rest @ ..] if bowl160_on() && rest.len() == 7 => {
                let f: Vec<f32> = rest.iter().filter_map(|x| x.parse().ok()).collect();
                let (v, i, dr, t) = mesh_of(file)?;
                if f.len() == 7 {
                    for tx in t {
                        if !b.texs.iter().any(|x| x.0 == tx.0) {
                            b.texs.push(tx);
                        }
                    }
                    let hinge = Mat4::from_translation(Vec3::new(f[0], f[1], f[2])) * Mat4::from_rotation_y(f[3].to_radians());
                    b.doors160.push(DoorSrc { name: dname.to_string(), hinge, dir: f[4], width: f[5], height: f[6], verts: v, idx: i, draws: dr });
                }
            }
            ["place", rest @ ..] if rest.len() == 4 || rest.len() == 5 => {
                let f: Vec<f32> = rest.iter().filter_map(|x| x.parse().ok()).filter(|x: &f32| x.is_finite() && x.abs() < 1.0e5).collect();
                if f.len() != rest.len() || f.get(4).is_some_and(|s| *s < 0.001 || *s > 1000.0) {
                    return Err(format!("bad line: {}", line.trim()));
                }
                place176 = Some(Mat4::from_translation(Vec3::new(f[0], f[1], f[2])) * Mat4::from_rotation_y((f[3] + 180.0).to_radians()) * Mat4::from_scale(Vec3::splat(f.get(4).copied().unwrap_or(1.0))));
            }
            _ => {
                if strict && bowl160_on() && !w.is_empty() && !w[0].starts_with('#') && b.notes176.len() < 5 {
                    b.notes176.push(format!("line not understood: {}", line.trim().chars().take(60).collect::<String>()));
                }
            }
        }
    }
    if let Some(m) = place176 {
        for v in b.verts.iter_mut() {
            v.pos = m.transform_point3(v.pos.into()).to_array();
            v.normal = m.transform_vector3(v.normal.into()).normalize_or(Vec3::Y).to_array();
        }
        for v in b.col_v.iter_mut() {
            *v = m.transform_point3((*v).into()).to_array();
        }
    }
    if strict && b.host.is_empty() && !b.col_t.is_empty() {
        b.host = "auto".into(); // mods176: the chunk under the building
    }
    if b.verts.is_empty() && b.doors160.is_empty() {
        return Err("no mesh".into());
    }
    let (lo, hi) = b.verts.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, c), v| (a.min(Vec3::from(v.pos)), c.max(Vec3::from(v.pos))));
    b.center = (lo + hi) * 0.5;
    Ok(b)
}

/// mods175: the buildings of the active mod set. Files are parsed once per run and kept; a new set only changes the list.
struct Set175 {
    gn: u32,
    v: Vec<&'static Bld>,
    /// `navcut` rects of all of them
    cuts: Vec<[f32; 4]>,
}
fn set175() -> &'static Set175 {
    static CUR: std::sync::atomic::AtomicPtr<Set175> = std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());
    static MAKE: Mutex<()> = Mutex::new(());
    let get = |gn: u32| {
        // SAFETY: only leaked boxes are ever stored here.
        unsafe { CUR.load(std::sync::atomic::Ordering::Acquire).as_ref::<'static>() }.filter(|s| s.gn == gn)
    };
    if let Some(s) = get(crate::mods175::generation()) {
        return s;
    }
    let _g = MAKE.lock().unwrap_or_else(|e| e.into_inner());
    let (gn, act) = if crate::mods175::on() { crate::mods175::active() } else { (crate::mods175::generation(), Default::default()) };
    if let Some(s) = get(gn) {
        return s;
    }
    static OLD: OnceLock<Vec<Bld>> = OnceLock::new();
    static POOL: Mutex<Option<HashMap<(std::path::PathBuf, u64), Option<&'static Bld>>>> = Mutex::new(None);
    let mut v: Vec<&'static Bld> = old_blds(&OLD).iter().filter(|b| {
        let f = format!("{}.bld", b.name).to_ascii_lowercase();
        !act.owned.contains(&f) && !(act.no_old_bowling && f.starts_with("bowling"))
    }).collect();
    if on() {
        let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
        let pool = pool.get_or_insert_with(HashMap::new);
        for (id, p) in &act.buildings {
            let b = *pool.entry((p.clone(), act.stamps.get(id).copied().unwrap_or(0)) /* mods176 */).or_insert_with(|| match std::panic::catch_unwind(|| load(p, true)).unwrap_or_else(|_| Err("could not be read".into())) {
                Ok(b) => {
                    log::info!("mods175: {id}: building '{}' loaded ({} verts, {} tris, {} textures, {} collision tris, host {}, centre {:.1?})", b.name, b.verts.len(), b.idx.len() / 3, b.texs.len(), b.col_t.len(), b.host, b.center);
                    for n in &b.notes176 {
                        crate::mods175::report(id, format!("buildings/{}.bld: {n}", b.name));
                    }
                    Some(&*Box::leak(Box::new(b)))
                }
                Err(e) => {
                    crate::mods175::report(id, format!("buildings/{}: {e}", p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
                    None
                }
            });
            v.extend(b);
        }
    }
    let cuts = if on() && bowl160_on() { v.iter().flat_map(|b| b.navcut160.iter().copied()).collect() } else { Vec::new() };
    log::info!("mods175: buildings of mod set {gn}: {:?}", v.iter().map(|b| b.name.as_str()).collect::<Vec<_>>());
    let s: &'static mut Set175 = Box::leak(Box::new(Set175 { gn, v, cuts }));
    CUR.store(s, std::sync::atomic::Ordering::Release);
    s
}
fn blds() -> &'static Vec<&'static Bld> {
    &set175().v
}
/// mods175: chunk stems the current buildings change (their collision is dropped when the set changes).
pub fn stems175() -> HashSet<String> {
    let mut s = HashSet::new();
    for b in blds() {
        s.insert(b.host.clone());
        if b.host == "auto" {
            s.extend(AUTO176.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|x| x.0 == b.name).map(|x| x.1.clone()));
        }
        s.extend(b.removes.iter().map(|r| r.0.clone()));
        s.extend(b.clips160.iter().map(|r| r.0.clone()));
    }
    s
}
/// mods175: may the custom door `key` ("bld160.<building>.<n>") still join the world?
pub fn door_ok175(key: &str) -> bool {
    key.strip_prefix("bld160.").and_then(|k| k.rsplit_once('.')).is_none_or(|(n, _)| blds().iter().any(|b| b.name == n))
}

/// The old `buildmods/` folder.
fn old_blds(cell: &'static OnceLock<Vec<Bld>>) -> &'static Vec<Bld> {
    cell.get_or_init(|| {
        let mut v = Vec::new();
        if !on() {
            return v;
        }
        let Some(d) = dir() else { return v };
        let Ok(rd) = std::fs::read_dir(&d) else {
            log::info!("bldmod: no folder {}", d.display());
            return v;
        };
        let mut files: Vec<_> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("bld"))).collect();
        files.sort();
        for p in files {
            match load(&p, false) {
                Ok(b) => {
                    log::info!("bldmod: '{}' loaded ({} verts, {} tris, {} textures, {} collision tris, centre {:.1?}, host {}, removes {:?})", b.name, b.verts.len(), b.idx.len() / 3, b.texs.len(), b.col_t.len(), b.center, b.host, b.removes);
                    log::info!("bowl160: '{}' shade {:?} dist {} lights {} doors {}", b.name, b.shade160, b.dist160, b.lights160.len(), b.doors160.len());
                    v.push(b);
                }
                Err(e) => log::warn!("bldmod: {}: {e}", p.display()),
            }
        }
        v
    })
}

fn stem(name: &str) -> String {
    let n = name.rsplit(['/', '\\']).next().unwrap_or(name).to_ascii_lowercase();
    n.split('.').next().unwrap_or(&n).to_owned()
}

/// Instances of the objects to remove from chunk `stem` (names matched case-insensitively, `#N` = instance N).
fn removed_instances(chunk: &sr_chunk::Chunk, stem: &str) -> HashSet<usize> {
    let mut set = HashSet::new();
    for b in blds() {
        for (c, names) in &b.removes {
            if c != stem {
                continue;
            }
            for n in names {
                if let Some(k) = n.strip_prefix('#').and_then(|k| k.parse::<usize>().ok()) {
                    set.insert(k);
                } else {
                    set.extend(chunk.objects.iter().filter(|o| o.name.eq_ignore_ascii_case(n)).filter_map(|o| o.instance));
                }
            }
        }
    }
    set
}

fn wants(stem: &str) -> bool {
    blds().iter().any(|b| b.host == stem || b.removes.iter().any(|(c, _)| c == stem) || b.clips160.iter().any(|(c, _, _)| c == stem)) // int160: + clips
}

/// int160 BOWL160 `clip`: (instances, rect) per clip line of chunk `stem`.
fn clip_sets160(chunk: &sr_chunk::Chunk, stem: &str) -> Vec<(HashSet<usize>, [f32; 5])> {
    let mut out = Vec::new();
    for b in blds() {
        for (c, r, names) in b.clips160.iter().filter(|x| x.0 == stem) {
            let _ = c;
            let set: HashSet<usize> = chunk.objects.iter().filter(|o| names.iter().any(|n| o.name.eq_ignore_ascii_case(n))).filter_map(|o| o.instance).collect();
            out.push((set, *r));
        }
    }
    out
}
static CLIPC160: Mutex<Option<HashMap<String, Vec<(HashSet<usize>, [f32; 5])>>>> = Mutex::new(None);
/// b161 CLIP161 (USER s161 'hole in the ground right outside the building'): STILWATER_CLIP161=0 = old (drop by centre only).
pub fn clip161_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CLIP161").map_or(true, |v| v.trim() != "0"))
}
/// b161: triangle with these corners under clip rect r: Some(true) = drop, Some(false) = keep but lower inside corners to r[4],
/// None = untouched.
fn clip161(r: &[f32; 5], p: &[[f32; 3]; 3]) -> Option<bool> {
    if r[4].is_nan() {
        let (cx, cz) = ((p[0][0] + p[1][0] + p[2][0]) / 3.0, (p[0][2] + p[1][2] + p[2][2]) / 3.0);
        return in_rect160(r, cx, cz).then_some(true);
    }
    let n = p.iter().filter(|q| in_rect160(r, q[0], q[2])).count();
    match n {
        3 => Some(true),
        0 => None,
        _ => Some(false),
    }
}
fn in_rect160(r: &[f32; 5], x: f32, z: f32) -> bool {
    x > r[0] && x < r[2] && z > r[1] && z < r[3]
}

/// Render path (chunk.rs build_cs123, also the far `_al` layer): cut the removed objects' meshes.
pub fn cut(chunk: &mut sr_chunk::Chunk, name: &str) {
    let gn = crate::mods175::generation(); // mods175: caches belong to one mod set
    let st = stem(name);
    if !wants(&st) {
        return;
    }
    let set = removed_instances(chunk, &st);
    let before = chunk.meshes.len();
    chunk.meshes.retain(|m| !set.contains(&m.instance));
    log::info!("bldmod: {name}: {} instance(s) removed, {} mesh(es) cut", set.len(), before - chunk.meshes.len());
    // int160 BOWL160 clip: triangles of the clipped objects inside the rect become degenerate (submesh ranges stay valid)
    let clips = clip_sets160(chunk, &st);
    if !clips.is_empty() {
        let mut n = 0usize;
        for m in chunk.meshes.iter_mut() {
            for (set, r) in clips.iter().filter(|(s, _)| s.contains(&m.instance)) {
                let _ = set;
                let mut lower: Vec<u32> = Vec::new(); // b161
                for t in m.indices.chunks_exact_mut(3) {
                    let c = [0, 1, 2].map(|k| m.positions.get(t[k] as usize).copied().unwrap_or([f32::MAX; 3]));
                    if t[0] == t[1] {
                        continue;
                    }
                    match clip161(r, &c) {
                        Some(true) => {
                            t[1] = t[0];
                            t[2] = t[0];
                            n += 1;
                        }
                        Some(false) => lower.extend(t.iter().copied()),
                        None => {}
                    }
                }
                for i in lower {
                    if let Some(q) = m.positions.get_mut(i as usize) && in_rect160(r, q[0], q[2]) && q[1] > r[4] {
                        q[1] = r[4];
                    }
                }
            }
        }
        log::info!("bowl160: {name}: clip: {n} render triangle(s) dropped");
        if let Ok(mut c) = CLIPC160.lock() {
            c.get_or_insert_with(HashMap::new).insert(format!("{gn}:{st}"), clips);
        }
    }
    // int160 BOWL160: the host chunk's custom doors join doors.rs (re-registered with the same key on a reload)
    let mut defs = Vec::new();
    for b in blds().iter().filter(|b| b.host == st) {
        for (k, d) in b.doors160.iter().enumerate() {
            defs.push(crate::doors::DoorDef {
                key: format!("bld160.{}.{k}", b.name),
                name: d.name.clone(),
                hinge: d.hinge,
                dir: d.dir,
                width: d.width,
                half_height: d.height * 0.5,
                vertices: d.verts.clone(),
                indices: d.idx.clone(),
                draws: d.draws.clone(),
            });
        }
    }
    if !defs.is_empty() {
        log::info!("bowl160: {name}: {} custom door(s) registered", defs.len());
        crate::doors::register160(defs);
    }
    if let Ok(mut c) = CACHE.lock() {
        c.get_or_insert_with(HashMap::new).insert(format!("{gn}:{st}"), set);
    }
}

/// int160 BOWL160: interior lights of the custom buildings near the camera into free local-light slots (from the end, like the
/// store light sets), else over the slots of the farthest lights. Call after night38 / the store lights (app.rs).
/// int160 BOWL160: inside a custom building's `navcut` footprint (ped_nav: treated like water = a wall for routes, goals, spawns).
pub fn nav_blocked160(p: Vec3) -> bool {
    set175().cuts.iter().any(|c| p.x > c[0] && p.x < c[2] && p.z > c[1] && p.z < c[3])
}

static NIGHT160: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// int160: 0 day .. 1 night (from the hour given to lights160; dusk 18.5-20, dawn 5.5-7, GUESSED).
fn night160() -> f32 {
    f32::from_bits(NIGHT160.load(std::sync::atomic::Ordering::Relaxed))
}
pub fn lights160(l: &mut sr_render::Lighting, cam: Vec3, hour: f32) {
    let h = hour.rem_euclid(24.0);
    let n = if h < 12.0 { 1.0 - ((h - 5.5) / 1.5).clamp(0.0, 1.0) } else { ((h - 18.5) / 1.5).clamp(0.0, 1.0) };
    NIGHT160.store(n.to_bits(), std::sync::atomic::Ordering::Relaxed);
    if !on() || !bowl160_on() {
        return;
    }
    let mut want: Vec<(f32, Vec3, Vec3, f32, f32)> = Vec::new();
    for b in blds().iter().filter(|b| !b.lights160.is_empty() && b.center.distance(cam) < 70.0) {
        want.extend(b.lights160.iter().map(|&(p, c, r, k)| (p.distance(cam), p, c, r, k)));
    }
    if want.is_empty() {
        return;
    }
    want.sort_by(|a, b| a.0.total_cmp(&b.0));
    want.truncate(12);
    let mut used = [false; sr_render::PointLight::MAX];
    for (d, p, c, r, k) in want {
        let free = (0..sr_render::PointLight::MAX).rev().find(|&i| !used[i] && (l.local_lights[i].intensity <= 0.0 || l.local_lights[i].radius <= 0.0));
        let slot = free.or_else(|| {
            (0..sr_render::PointLight::MAX).filter(|&i| !used[i]).max_by(|&a, &b| l.local_lights[a].position.distance(cam).total_cmp(&l.local_lights[b].position.distance(cam))).filter(|&i| l.local_lights[i].position.distance(cam) > d)
        });
        let Some(i) = slot else { break };
        used[i] = true;
        l.local_lights[i] = sr_render::PointLight { position: p, color: c, radius: r, intensity: k };
        l.local_spots[i] = sr_render::SpotCone::default();
        l.light_tags60[i] = sr_render::LightTag60::default();
    }
}

static CACHE: Mutex<Option<HashMap<String, HashSet<usize>>>> = Mutex::new(None);

/// mods176 `host auto` (or no host line): (building, chunk) pairs that got its collision.
static AUTO176: Mutex<std::collections::BTreeSet<(String, String)>> = Mutex::new(std::collections::BTreeSet::new());
/// mods176: does the collision of building `b` go into chunk `st`, whose collision covers lo..hi (x, z)?
fn auto176(b: &Bld, st: &str, cm: &sr_collision::CollisionMesh) -> bool {
    if b.host != "auto" || b.col_v.is_empty() || !st.starts_with("sr_chunk") {
        return false;
    }
    let c = b.col_v.iter().fold(Vec3::ZERO, |s, v| s + Vec3::from(*v)) / b.col_v.len() as f32;
    // ground of this chunk under the middle of the building (a box over the whole chunk would hit the neighbours too)
    let hit = cm.triangles.iter().any(|t| {
        let [Some(p), Some(q), Some(r)] = t.map(|i| cm.vertices.get(i as usize)) else { return false };
        let e = |a: &[f32; 3], b: &[f32; 3]| (b[0] - a[0]) * (c.z - a[2]) - (b[2] - a[2]) * (c.x - a[0]);
        let (x, y, z) = (e(p, q), e(q, r), e(r, p));
        (x >= 0.0 && y >= 0.0 && z >= 0.0) || (x <= 0.0 && y <= 0.0 && z <= 0.0)
    });
    if hit {
        AUTO176.lock().unwrap_or_else(|e| e.into_inner()).insert((b.name.clone(), st.to_owned()));
    }
    hit
}

/// Collision path (player.rs build_collision): drop the removed objects' triangles, add the new building's.
pub fn collision(name: &str, data: &[u8], cm: &mut sr_collision::CollisionMesh) {
    let st = stem(name);
    if !wants(&st) && !blds().iter().any(|b| auto176(b, &st, cm)) {
        return;
    }
    let key175 = format!("{}:{st}", crate::mods175::generation()); // mods175
    let cached = CACHE.lock().ok().and_then(|c| c.as_ref().and_then(|m| m.get(&key175).cloned()));
    let set = match cached {
        Some(s) => s,
        None => match sr_chunk::parse(data) {
            Ok(c) => removed_instances(&c, &st),
            Err(e) => {
                log::warn!("bldmod: {name}: parse for collision failed: {e}");
                HashSet::new()
            }
        },
    };
    // int160 BOWL160 clip sets (cached by the render cut, else parsed here)
    let clips: Vec<(HashSet<usize>, [f32; 5])> = if blds().iter().any(|b| b.clips160.iter().any(|c| c.0 == st)) {
        match CLIPC160.lock().ok().and_then(|c| c.as_ref().and_then(|m| m.get(&key175).cloned())) {
            Some(c) => c,
            None => sr_chunk::parse(data).map(|c| clip_sets160(&c, &st)).unwrap_or_default(),
        }
    } else {
        Vec::new()
    };
    let before = cm.triangles.len();
    if !set.is_empty() || !clips.is_empty() {
        // b161 CLIP161: straddling triangles of clipped objects keep, their corners inside the rect go down to ymax
        let mut low: Vec<(u32, f32)> = Vec::new();
        for t in 0..cm.triangles.len() {
            let Some(&i) = cm.instances.get(t) else { continue };
            for (s, r) in clips.iter().filter(|(s, r)| s.contains(&(i as usize)) && !r[4].is_nan()) {
                let _ = s;
                let tr = cm.triangles[t];
                let p = tr.map(|k| cm.vertices.get(k as usize).copied().unwrap_or([f32::MAX; 3]));
                if clip161(r, &p) == Some(false) {
                    for (k, q) in tr.iter().zip(p.iter()) {
                        if in_rect160(r, q[0], q[2]) && q[1] > r[4] {
                            low.push((*k, r[4]));
                        }
                    }
                }
            }
        }
        for (k, y) in low {
            if let Some(v) = cm.vertices.get_mut(k as usize) {
                v[1] = v[1].min(y);
            }
        }
        let clipped = |t: usize| -> bool {
            let Some(&i) = cm.instances.get(t) else { return false };
            clips.iter().any(|(s, r)| {
                s.contains(&(i as usize)) && {
                    let tr = cm.triangles[t];
                    let p = tr.map(|k| cm.vertices.get(k as usize).copied().unwrap_or([f32::MAX; 3]));
                    clip161(r, &p) == Some(true)
                }
            })
        };
        let keep: Vec<bool> = (0..cm.triangles.len()).map(|t| !cm.instances.get(t).is_some_and(|i| set.contains(&(*i as usize))) && !clipped(t)).collect();
        let mut k = keep.iter();
        cm.triangles.retain(|_| *k.next().unwrap_or(&true));
        let mut k = keep.iter();
        cm.materials.retain(|_| *k.next().unwrap_or(&true));
        let mut k = keep.iter();
        cm.flags.retain(|_| *k.next().unwrap_or(&true));
        let mut k = keep.iter();
        cm.instances.retain(|_| *k.next().unwrap_or(&true));
    }
    let removed = before - cm.triangles.len();
    let mut added = 0;
    for b in blds().iter().filter(|b| !b.col_t.is_empty() && (b.host == st || auto176(b, &st, cm))).collect::<Vec<_>>() {
        let n = b.col_t.len();
        let add = sr_collision::CollisionMesh {
            vertices: b.col_v.clone(),
            triangles: b.col_t.clone(),
            materials: vec![0; n],
            flags: vec![0; n],
            instances: vec![u32::MAX; n],
            ..Default::default()
        };
        sr_collision::append(cm, &add);
        added += n;
    }
    log::info!("bldmod: {name}: collision -{removed} +{added} triangles");
}

/// The new buildings as entities (GPU models + their textures kept resident).
#[derive(Default)]
pub struct Blds {
    models: Vec<Option<GpuModel>>,
    glow: Vec<Option<GpuModel>>, // int160: the `glow` draws of each building (own instance, self-lit paint)
    dyn161: Vec<(String, Option<GpuModel>, f32)>, // b161: code-drawn meshes (name, model, the building's shade)
    held: Vec<Arc<sr_render::GpuTexture>>,
    uploaded: bool,
}

impl Blds {
    pub fn update(&mut self, renderer: &mut Renderer) {
        if self.uploaded {
            return;
        }
        self.uploaded = true;
        for b in blds() {
            for (name, w, h, levels) in &b.texs {
                let data = sr_render::texture::TextureData {
                    name: name.clone(),
                    width: *w,
                    height: *h,
                    format: sr_render::texture::TexFormat::Rgba8,
                    levels: levels.clone(),
                    alpha: if bowl160_on() && name.contains("_cut") { sr_render::texture::AlphaMode::Cutout } else { sr_render::texture::AlphaMode::Opaque }, // int160 (ext160 request)
                    border_clear: false,
                };
                self.held.push(renderer.upload_texture(&data));
            }
            let is_glow = |t: &Option<String>| t.as_deref().is_some_and(|t| b.glow160.iter().any(|g| g.0 == t || t.rsplit_once(':').is_some_and(|x| x.1 == g.0))); // int160
            let mk = |want_glow: bool| -> Vec<EntityDraw> {
                b.draws
                    .iter()
                    .filter(|(_, _, tex, _)| is_glow(tex) == want_glow)
                    .map(|(first, count, tex, glass)| EntityDraw {
                        first: *first,
                        count: *count,
                        texture: tex.clone(),
                        shade: if *glass { EntityShade::Glass } else { EntityShade::Lit },
                        alpha_cutoff: if bowl160_on() && tex.as_deref().is_some_and(|t| t.contains("_cut")) { 0.5 } else { 0.0 }, // int160
                        ..Default::default()
                    })
                    .collect()
            };
            let draws = mk(false);
            let gd = mk(true);
            self.models.push(if draws.is_empty() { None } else { renderer.upload_model(&format!("bldmod {}", b.name), &b.verts, &b.idx, &draws) });
            self.glow.push(if gd.is_empty() { None } else { renderer.upload_model(&format!("bldmod {} glow", b.name), &b.verts, &b.idx, &gd) }); // int160
            for (dn, v, i, dr) in &b.dyn161 { // b161
                let draws: Vec<EntityDraw> = dr.iter().map(|(first, count, tex, _)| EntityDraw { first: *first, count: *count, texture: tex.clone(), shade: EntityShade::Lit, ..Default::default() }).collect();
                self.dyn161.push((dn.clone(), renderer.upload_model(&format!("bldmod dyn {dn}"), v, i, &draws), b.shade160.unwrap_or(0.6)));
            }
        }
    }

    /// b161: a `dyn` mesh by name: (model, self-lit paint of its building).
    pub fn dyn161(&self, name: &str) -> Option<(&GpuModel, [f32; 3])> {
        self.dyn161.iter().find(|d| d.0 == name).and_then(|d| Some((d.1.as_ref()?, sr_render::selflit_paint160(d.2))))
    }

    pub fn instances(&self, focus: Vec3) -> Vec<EntityInstance<'_>> {
        blds()
            .iter()
            .zip(&self.models)
            .filter(|(b, _)| b.center.distance_squared(focus) < b.dist160 * b.dist160) // int160: per-model distance (default DRAW_DIST)
            .filter_map(|(b, m)| Some(EntityInstance { model: m.as_ref()?, transform: Mat4::IDENTITY, palette: None, paint: b.shade160.map_or([1.0; 3], sr_render::selflit_paint160) })) // int160 BOWL160
            .chain(blds().iter().zip(&self.glow).filter(|(b, _)| b.center.distance_squared(focus) < b.dist160 * b.dist160).filter_map(|(b, m)| {
                // int160: one strength per building (the first glow line), 30 % by day
                let si = b.glow160.first().map_or(1.0, |g| g.1) * (0.3 + 0.7 * night160());
                Some(EntityInstance { model: m.as_ref()?, transform: Mat4::IDENTITY, palette: None, paint: sr_render::selflit_paint160(si) })
            }))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    /// mods176: an .obj building with 'place', collision that finds its chunk, a typo that is reported.
    #[test]
    fn mods176_bld_places_an_obj() {
        let d = std::env::temp_dir().join(format!("mods176_{}_bld", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a.obj"), "v 0 0 0\nv 1 0 0\nv 0 0 2\nf 1 3 2\n").unwrap();
        std::fs::write(d.join("a.bld"), "# x\nmesh a.obj\ncol a.obj\nplace 100 5 -50 0 2\ncolour red\n").unwrap();
        let b = super::load(&d.join("a.bld"), true).unwrap();
        // facing 0 looks along -z: the front (+Z) of the model goes to -z, +X to -x, twice the size
        let p = |i: usize| glam::Vec3::from(b.col_v[i]);
        let want = [[100.0, 5.0, -50.0], [98.0, 5.0, -50.0], [100.0, 5.0, -54.0]];
        assert!(want.iter().all(|w| (0..3).any(|i| p(i).distance((*w).into()) < 1e-3)), "{:?}", b.col_v);
        assert!(b.verts.iter().all(|v| v.normal[1] > 0.99));
        assert_eq!((b.host.as_str(), b.notes176.len()), ("auto", 1));
        let ground = |y: f32| sr_collision::CollisionMesh { vertices: vec![[0.0, y, 0.0], [200.0, y, 0.0], [200.0, y, -200.0], [0.0, y, -200.0]], triangles: vec![[0, 1, 2], [0, 2, 3]], ..Default::default() };
        assert!(super::auto176(&b, "sr_chunk10", &ground(5.0)));
        let mut far = ground(5.0);
        far.vertices.iter_mut().for_each(|v| v[0] += 500.0);
        assert!(!super::auto176(&b, "sr_chunk11", &far));
        for bad in ["place 1 2 3\nmesh ../a.obj\n", "mesh a.obj\nplace 1 nan 3 0\n", "mesh a.obj\nplace 1 2 3 0 0\n", "mesh b.obj\n"] {
            std::fs::write(d.join("a.bld"), bad).unwrap();
            assert!(super::load(&d.join("a.bld"), true).is_err(), "{bad:?}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Survey: every building-sized static object of the exterior chunks (STILWATER_BLD_DUMP=<out file>).
    #[test]
    fn bldmod_dump() {
        let Ok(out) = std::env::var("STILWATER_BLD_DUMP") else { return };
        let dir = std::env::var("STILWATER_BLD_DIR").unwrap_or_else(|_| "../research/interiors/world".into());
        let mut lines = Vec::new();
        let mut names: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).collect();
        names.sort();
        for p in names {
            let stem = p.file_stem().unwrap().to_string_lossy().to_string();
            let Ok(d) = std::fs::read(&p) else { continue };
            let Ok(c) = sr_chunk::parse(&d) else { lines.push(format!("{stem} PARSE FAIL")); continue };
            for (oi, o) in c.objects.iter().enumerate() {
                let s = [o.bounds_max[0] - o.bounds_min[0], o.bounds_max[1] - o.bounds_min[1], o.bounds_max[2] - o.bounds_min[2]];
                if s[0].max(s[2]) < 10.0 || s[1] < 4.0 || s[0].max(s[2]) > 80.0 { continue; }
                let (mut tris, mut meshes) = (0usize, 0usize);
                if let Some(inst) = o.instance {
                    for m in c.meshes.iter().filter(|m| m.instance == inst) { tris += m.indices.len() / 3; meshes += 1; }
                }
                lines.push(format!("{stem}\t{oi}\t{}\tinst {:?}\tflags {:#x}\tmin {:.1} {:.1} {:.1}\tsize {:.1} {:.1} {:.1}\tmeshes {meshes} tris {tris}\tlo {:?}",
                    o.name, o.instance, o.flags, o.bounds_min[0], o.bounds_min[1], o.bounds_min[2], s[0], s[1], s[2], o.lo_type));
            }
        }
        std::fs::write(out, lines.join("\n")).unwrap();
    }
}
