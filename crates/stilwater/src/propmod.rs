// SPDX-License-Identifier: Apache-2.0
//! propmod: replacement meshes for street props (USER s160: custom fire hydrant).
//!
//! Files `<dir>/<match>.swpm`, dir = STILWATER_PROPMOD_DIR or `<exe dir>/propmods`. A knockable prop whose object
//! name contains `<match>` (lower case) draws the replacement instead of its chunk mesh: scaled to the original's
//! height, standing on the original's base, centred on its footprint. Collision box, mass, breaking and water are
//! the original prop's. STILWATER_PROPMOD=0 = off (old look).
//!
//! .swpm (little endian): "SWPM", u32 version 1, u32 vertex count, u32 index count, u32 draw count, u32 texture count;
//! vertices (pos3 normal3 uv2 f32, Y up); u32 indices; draws (u32 first, u32 count, u32 texture); textures (u32 name
//! length, name, u32 width, u32 height, u32 levels, per level u32 bytes + RGBA8 top row first).

use std::sync::{Arc, Mutex, OnceLock};

use glam::Vec3;
use sr_render::ModelVertex;

pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PROPMOD").map_or(true, |v| v.trim() != "0"))
}

struct PropMod {
    key: String,
    verts: Vec<ModelVertex>,
    idx: Vec<u32>,
    draws: Vec<(u32, u32, Option<String>, bool)>,
    lo: Vec3,
    hi: Vec3,
    texs: Vec<(String, u32, u32, Vec<Vec<u8>>)>,
}

fn dir() -> Option<std::path::PathBuf> {
    if let Ok(d) = std::env::var("STILWATER_PROPMOD_DIR") {
        return Some(d.into());
    }
    std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.join("propmods")))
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

fn parse(key: &str, data: &[u8]) -> Option<PropMod> {
    let mut r = Rd(data, 0);
    if r.bytes(4)? != b"SWPM" || r.u32()? != 1 {
        return None;
    }
    let (nv, ni, nd, nt) = (r.u32()? as usize, r.u32()? as usize, r.u32()? as usize, r.u32()? as usize);
    if nv as u64 * 32 + ni as u64 * 4 + nd as u64 * 12 > data.len() as u64 {
        return None; // mods175: counts larger than the file (no huge allocation)
    }
    let mut verts = Vec::with_capacity(nv);
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for _ in 0..nv {
        let f: Vec<f32> = (0..8).map(|_| r.f32()).collect::<Option<_>>()?;
        let p = Vec3::new(f[0], f[1], f[2]);
        lo = lo.min(p);
        hi = hi.max(p);
        verts.push(ModelVertex { pos: [f[0], f[1], f[2]], normal: [f[3], f[4], f[5]], uv: [f[6], f[7]], uv1: [0.0; 2], uv2: [0.0; 2] });
    }
    let mut idx: Vec<u32> = (0..ni).map(|_| r.u32()).collect::<Option<_>>()?;
    if idx.iter().any(|&i| i as usize >= nv) || ni % 3 != 0 {
        return None;
    }
    let mut draws0 = Vec::new();
    for _ in 0..nd {
        draws0.push((r.u32()?, r.u32()?, r.u32()?));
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
    // Winding: front faces wind so the face normal agrees with the vertex normals (the engine's handedness).
    for t in idx.chunks_exact_mut(3) {
        let [a, b, c] = [t[0], t[1], t[2]].map(|i| Vec3::from(verts[i as usize].pos));
        let n = Vec3::from(verts[t[0] as usize].normal) + Vec3::from(verts[t[1] as usize].normal) + Vec3::from(verts[t[2] as usize].normal);
        if (b - a).cross(c - a).dot(n) < 0.0 {
            t.swap(1, 2);
        }
    }
    let flip = std::env::var("STILWATER_PROPMOD_FLIP").is_ok_and(|v| v.trim() == "1");
    if flip {
        for t in idx.chunks_exact_mut(3) {
            t.swap(1, 2);
        }
    }
    let draws = draws0.iter().map(|&(f, c, t)| (f, c, texs.get(t as usize).map(|x| x.0.clone()), false)).collect();
    Some(PropMod { key: key.to_ascii_lowercase(), verts, idx, draws, lo, hi, texs })
}

/// mods175: same limits as bldmod.rs sane175 for a prop of a mod.
fn sane175(m: &PropMod) -> bool {
    m.verts.iter().all(|v| v.pos.iter().chain(&v.normal).chain(&v.uv).all(|x| x.is_finite() && x.abs() < 1.0e6))
        && m.draws.iter().all(|&(f, c, _, _)| f as u64 + c as u64 <= m.idx.len() as u64)
        && m.draws.len() <= 1024
        && m.texs.iter().all(|(n, w, h, l)| {
            !n.is_empty() && n.len() < 200 && *w > 0 && *h > 0 && *w <= 8192 && *h <= 8192 && l.len() <= 14
                && l.iter().enumerate().all(|(k, b)| b.len() == ((*w as usize >> k).max(1)) * ((*h as usize >> k).max(1)) * 4)
        })
}
/// mods175: the props of the active mod set, the last mod first (it wins), then the old propmods/ folder.
fn mods() -> Arc<Vec<&'static PropMod>> {
    static CUR: Mutex<Option<(u32, Arc<Vec<&'static PropMod>>)>> = Mutex::new(None);
    static POOL: Mutex<Option<std::collections::HashMap<(std::path::PathBuf, u64), Option<&'static PropMod>>>> = Mutex::new(None);
    let mut cur = CUR.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((g, v)) = cur.as_ref().filter(|c| c.0 == crate::mods175::generation()) {
        let _ = g;
        return v.clone();
    }
    let (gn, act) = if crate::mods175::on() { crate::mods175::active() } else { (crate::mods175::generation(), Default::default()) };
    let mut v: Vec<&'static PropMod> = Vec::new();
    if on() {
        let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
        let pool = pool.get_or_insert_with(Default::default);
        for (id, p) in act.props.iter().rev() {
            v.extend(*pool.entry((p.clone(), act.stamps.get(id).copied().unwrap_or(0)) /* mods176 */).or_insert_with(|| {
                let key = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                let m = if crate::mods176_obj::is_obj(&p.to_string_lossy()) { from_obj176(id, &key, p) } else { crate::mods175::read_limited(p, crate::mods175::MAX_MESH).and_then(|b| std::panic::catch_unwind(|| parse(&key, &b)).ok().flatten().filter(sane175).ok_or("not a valid .swpm".into())) };
                match m {
                    Ok(m) => {
                        log::info!("mods175: {id}: prop '{}' loaded ({} verts, {} tris, {} textures)", m.key, m.verts.len(), m.idx.len() / 3, m.texs.len());
                        Some(&*Box::leak(Box::new(m)))
                    }
                    Err(e) => {
                        crate::mods175::report(id, format!("props/{}: {e}", p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
                        None
                    }
                }
            }));
        }
    }
    v.extend(old_mods().iter().filter(|m| !act.owned.contains(&format!("{}.swpm", m.key))));
    let v = Arc::new(v);
    *cur = Some((gn, v.clone()));
    v
}
/// mods176: a prop from an .obj model.
fn from_obj176(id: &str, key: &str, p: &std::path::Path) -> Result<PropMod, String> {
    let base = p.parent().ok_or("no folder")?;
    let f = p.file_name().ok_or("no name")?.to_string_lossy();
    let (verts, idx, draws, texs) = std::panic::catch_unwind(|| crate::mods176_obj::load(base, &f, &format!("{id}/{key}"))).unwrap_or_else(|_| Err("could not be read".into()))?;
    let (lo, hi) = verts.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), v| (a.min(Vec3::from(v.pos)), b.max(Vec3::from(v.pos))));
    let m = PropMod { key: key.to_ascii_lowercase(), verts, idx, draws, lo, hi, texs };
    if sane175(&m) { Ok(m) } else { Err("bad numbers in the model".into()) }
}
/// The old `propmods/` folder.
fn old_mods() -> &'static Vec<PropMod> {
    static M: OnceLock<Vec<PropMod>> = OnceLock::new();
    M.get_or_init(|| {
        let mut v = Vec::new();
        if !on() {
            return v;
        }
        let Some(d) = dir() else { return v };
        let Ok(rd) = std::fs::read_dir(&d) else {
            log::info!("propmod: no folder {}", d.display());
            return v;
        };
        for e in rd.flatten() {
            let p = e.path();
            if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("swpm")) {
                continue;
            }
            let key = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            match std::fs::read(&p).ok().and_then(|b| parse(&key, &b)) {
                Some(m) => {
                    log::info!("propmod: '{}' loaded ({} verts, {} tris, {} textures, size {:.2?})", m.key, m.verts.len(), m.idx.len() / 3, m.texs.len(), m.hi - m.lo);
                    v.push(m);
                }
                None => log::warn!("propmod: {} is not a valid .swpm", p.display()),
            }
        }
        v
    })
}

/// Replacement (vertices, indices, draws, model key) for a prop named `oname` whose local box is lo..hi.
pub fn swap(oname: &str, lo: Vec3, hi: Vec3) -> Option<(Vec<ModelVertex>, Vec<u32>, Vec<(u32, u32, Option<String>, bool)>, u64)> {
    let n = oname.to_ascii_lowercase();
    let m = mods().iter().copied().find(|m| !m.key.is_empty() && n.contains(&m.key))?;
    let (oh, mh) = (hi.y - lo.y, m.hi.y - m.lo.y);
    let s = if oh > 0.05 && mh > 0.05 { (oh / mh).clamp(0.5, 2.0) } else { 1.0 };
    let base = Vec3::new((lo.x + hi.x) * 0.5, lo.y, (lo.z + hi.z) * 0.5);
    let mbase = Vec3::new((m.lo.x + m.hi.x) * 0.5, m.lo.y, (m.lo.z + m.hi.z) * 0.5);
    let verts = m.verts.iter().map(|v| ModelVertex { pos: ((Vec3::from(v.pos) - mbase) * s + base).to_array(), ..*v }).collect();
    static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());
    if let Ok(mut l) = LOGGED.lock() && !l.contains(&n) {
        log::info!("propmod: '{oname}' -> '{}' (original size {:.2?}, scale {s:.2})", m.key, hi - lo);
        l.push(n);
    }
    let mut h: u64 = 0x5057_4d00_0000_0000;
    for b in m.key.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
    }
    h ^= ((s * 1000.0) as u64) << 8 ^ ((base.x * 100.0) as i64 as u64) << 24 ^ ((base.z * 100.0) as i64 as u64) << 40;
    Some((verts, m.idx.clone(), m.draws.clone(), h))
}

/// Upload the replacement textures once and keep them resident (the renderer cache holds weak references).
pub fn upload_textures(renderer: &mut sr_render::Renderer) {
    static HELD: Mutex<Vec<Arc<sr_render::GpuTexture>>> = Mutex::new(Vec::new());
    static DONE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(u32::MAX); // mods175: once per mod set
    let gn = crate::mods175::generation();
    if DONE.swap(gn, std::sync::atomic::Ordering::Relaxed) == gn {
        return;
    }
    let Ok(mut held) = HELD.lock() else { return };
    held.clear();
    for m in mods().iter() {
        for (name, w, h, levels) in &m.texs {
            let data = sr_render::texture::TextureData {
                name: name.clone(),
                width: *w,
                height: *h,
                format: sr_render::texture::TexFormat::Rgba8,
                levels: levels.clone(),
                alpha: sr_render::texture::AlphaMode::Opaque,
                border_clear: false,
            };
            held.push(renderer.upload_texture(&data));
        }
    }
}
