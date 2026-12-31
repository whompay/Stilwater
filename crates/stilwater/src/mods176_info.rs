// SPDX-License-Identifier: Apache-2.0
//! mods176: tools for people who make mods. Off for everybody else: they work only when a folder `modinfo` stands next to
//! stilwater.exe (or STILWATER_MODINFO_DIR). Child module of app.rs.
//! * P in the game: what is in the middle of the screen? Position, facing, chunk, object name and textures are appended to
//!   modinfo/modinfo.txt, the colour textures of that object are saved as modinfo/textures/<name>.png, ready to be painted over
//!   and dropped into a mod's textures/ folder.
//! * modinfo/want.txt (one name per line) at the start: game files go to modinfo/files/, textures to modinfo/textures/.
//! Nothing is ever written outside that folder. Guide: docs/MODDING.md.

use super::Running;
use crate::assets::Assets;
use glam::Vec3;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

/// The tool folder, if the modder made one.
pub(super) fn dir() -> Option<&'static Path> {
    static D: OnceLock<Option<PathBuf>> = OnceLock::new();
    D.get_or_init(|| {
        if !crate::mods175::on() {
            return None;
        }
        let d = std::env::var_os("STILWATER_MODINFO_DIR").map(PathBuf::from).or_else(|| Some(std::env::current_exe().ok()?.parent()?.join("modinfo")))?;
        d.is_dir().then_some(d)
    })
    .as_deref()
}

/// What the ray hits first in one chunk: distance, instance, colour textures (the hit one first).
pub(crate) struct Hit {
    pub dist: f32,
    pub object: String,
    pub lo_type: Option<String>,
    pub textures: Vec<String>,
}

/// Ray against a triangle (both sides), distance along `d`.
fn tri(o: Vec3, d: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    let (e1, e2) = (b - a, c - a);
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-9 {
        return None;
    }
    let t = o - a;
    let u = t.dot(p) / det;
    let q = t.cross(e1);
    let v = d.dot(q) / det;
    let k = e2.dot(q) / det;
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0 && k > 0.05).then_some(k)
}
/// Does the ray come near this box within `max`?
fn in_box(o: Vec3, d: Vec3, lo: Vec3, hi: Vec3, max: f32) -> bool {
    let inv = d.recip();
    let (a, b) = ((lo - Vec3::splat(0.05) - o) * inv, (hi + Vec3::splat(0.05) - o) * inv);
    let (n, f) = (a.min(b), a.max(b));
    let (n, f) = (n.max_element(), f.min_element());
    f >= n.max(0.0) && n < max
}

pub(crate) fn pick(c: &sr_chunk::Chunk, o: Vec3, d: Vec3, max: f32) -> Option<Hit> {
    let mut best = max;
    let mut at = None;
    for (mi, m) in c.meshes.iter().enumerate() {
        if !in_box(o, d, m.bounds_min.into(), m.bounds_max.into(), best) {
            continue;
        }
        for (ti, t) in m.indices.chunks_exact(3).enumerate() {
            let [Some(a), Some(b), Some(e)] = [t[0], t[1], t[2]].map(|i| m.positions.get(i as usize).map(|p| Vec3::from(*p))) else { continue };
            if let Some(k) = tri(o, d, a, b, e).filter(|k| *k < best) {
                best = k;
                at = Some((mi, ti as u32 * 3));
            }
        }
    }
    let (mi, first) = at?;
    let m = &c.meshes[mi];
    let hit = m.submeshes.iter().find(|s| first >= s.first_index && first < s.first_index + s.index_count);
    let mut textures: Vec<String> = Vec::new();
    for s in hit.into_iter().chain(&m.submeshes) {
        let mat = c.materials.get(s.material);
        for t in s.texture.into_iter().chain(mat.into_iter().flat_map(|x| x.textures.iter().map(|y| y.1))) {
            if let Some(n) = c.textures.get(t).filter(|n| !n.to_ascii_lowercase().ends_with(".tgn")) && !textures.contains(n) {
                textures.push(n.clone());
            }
        }
    }
    let ob = c.objects.iter().find(|x| x.instance == Some(m.instance) && !x.name.is_empty());
    Some(Hit { dist: best, object: ob.map_or_else(|| format!("#{}", m.instance), |x| x.name.clone()), lo_type: ob.and_then(|x| x.lo_type.clone()), textures })
}

/// A name as a file name (they come from the game's data, but nothing may leave the folder).
fn plain(n: &str) -> String {
    let s: String = n.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.') { c } else { '_' }).take(120).collect();
    s.trim_matches('.').to_owned()
}
fn stem(n: &str) -> &str {
    n.rsplit_once('.').map_or(n, |x| x.0)
}

/// Save the game's own picture as PNG. Some(true) = written, Some(false) = was there already (never over a modder's work).
fn save_texture(assets: &Arc<Assets>, dir: &Path, name: &str, pegs: &[String]) -> Option<bool> {
    let f = dir.join("textures").join(format!("{}.png", plain(&stem(name).to_ascii_lowercase())));
    if f.exists() {
        return Some(false);
    }
    if !assets.index_ready() {
        assets.wait_index(std::time::Duration::from_secs(20));
    }
    let (w, h, rgba) = assets.original176(name, pegs)?;
    std::fs::create_dir_all(dir.join("textures")).ok()?;
    sr_render::save_png(&f, w, h, &rgba).ok()?;
    Some(true)
}

/// modinfo/want.txt, once per start, in the background.
pub(super) fn start(assets: &Arc<Assets>) {
    let Some(d) = dir() else { return };
    log::info!("modinfo: modder tools on, folder {}", d.display());
    let assets = assets.clone();
    std::thread::spawn(move || {
        let Ok(t) = std::fs::read_to_string(d.join("want.txt")) else { return };
        let mut out = String::new();
        for n in t.lines().map(|l| l.split('#').next().unwrap_or("").trim()).filter(|l| !l.is_empty()).take(2000) {
            let file = d.join("files").join(plain(&n.to_ascii_lowercase()));
            let r = if assets.contains(n) {
                if file.exists() {
                    "already there"
                } else if assets.packs_read176(n).is_some_and(|b| std::fs::create_dir_all(d.join("files")).and_then(|()| std::fs::write(&file, b)).is_ok()) {
                    "saved in files/"
                } else {
                    "could not be read"
                }
            } else {
                match save_texture(&assets, d, n, &[]) {
                    Some(true) => "saved in textures/",
                    Some(false) => "already there",
                    None => "not found in the game",
                }
            };
            out += &format!("{n}: {r}\r\n");
        }
        log::info!("modinfo: want.txt: {}", out.replace("\r\n", "; "));
        let _ = std::fs::write(d.join("want_result.txt"), out);
    });
}

impl Running {
    /// P key.
    pub(super) fn mods176_info(&self) {
        let Some(dir) = dir() else { return };
        let Some(assets) = super::mods175_app::assets176() else { return };
        let (o, d) = (self.camera.pos, self.camera.forward().normalize_or(Vec3::NEG_Z));
        let feet = self.player.position();
        let yaw = (self.camera.yaw_deg + 180.0).rem_euclid(360.0) - 180.0;
        let far = 400.0;
        let chunks: Vec<String> = self.world.resident176().filter(|(_, b)| b.is_none_or(|(lo, hi)| in_box(o, d, lo, hi, far))).map(|x| x.0.to_owned()).collect();
        let hour = self.look.hour;
        std::thread::spawn(move || {
            let mut best: Option<(String, Hit)> = None;
            for n in chunks {
                let Some(c) = assets.read(&n).ok().and_then(|b| sr_chunk::parse(&b).ok()) else { continue };
                if let Some(h) = pick(&c, o, d, best.as_ref().map_or(far, |b| b.1.dist)) {
                    best = Some((n, h));
                }
            }
            let mut t = format!("you stand at    {:.2} {:.2} {:.2}   facing {yaw:.0}   (hour {hour:.1})\r\n", feet.x, feet.y, feet.z);
            let toast;
            if let Some((n, h)) = &best {
                let (p, st) = (o + d * h.dist, n.split('.').next().unwrap_or(n));
                t += &format!("you look at     {:.2} {:.2} {:.2}\r\nchunk           {st}\r\nobject          {}\r\n", p.x, p.y, p.z, h.object);
                if let Some(l) = &h.lo_type {
                    t += &format!("object type     {l}\r\n");
                }
                let pegs = [format!("{st}.peg_xbox2")];
                let mut n_png = 0;
                for x in h.textures.iter().take(24) {
                    let r = match save_texture(&assets, dir, x, &pegs) {
                        Some(new) => { n_png += u32::from(new); "" }
                        None => "   (could not be saved)",
                    };
                    t += &format!("texture         {}{r}\r\n", stem(x));
                }
                toast = format!("{} in {st}: {} textures ({n_png} new pictures) - see modinfo.txt", h.object, h.textures.len());
            } else {
                toast = "Nothing in the middle of the screen; your position is in modinfo.txt".to_owned();
            }
            t += "\r\n";
            log::info!("modinfo: {}", t.trim().replace("\r\n", " | "));
            let ok = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("modinfo.txt")).and_then(|mut f| f.write_all(t.as_bytes())).is_ok();
            crate::fps70::toast176(if ok { &toast } else { "modinfo.txt could not be written" });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mods176_pick_finds_the_nearest_object() {
        let quad = |z: f32, instance: usize| sr_chunk::ChunkMesh {
            positions: vec![[-1.0, -1.0, z], [1.0, -1.0, z], [1.0, 1.0, z], [-1.0, 1.0, z]],
            indices: vec![0, 1, 2, 0, 2, 3],
            submeshes: vec![sr_chunk::SubMesh { first_index: 0, index_count: 6, texture: Some(instance), material: 9, flags: 0 }],
            instance,
            bounds_min: [-1.0, -1.0, z],
            bounds_max: [1.0, 1.0, z],
            ..Default::default()
        };
        let c = sr_chunk::Chunk {
            name: "t".into(),
            textures: vec!["far.tga".into(), "near.tga".into()],
            materials: vec![],
            meshes: vec![quad(-20.0, 0), quad(-10.0, 1)],
            instances: vec![],
            objects: vec![],
            bounds_min: [0.0; 3],
            bounds_max: [0.0; 3],
            collision: 0..0,
        };
        let h = pick(&c, Vec3::new(0.2, 0.1, 0.0), Vec3::NEG_Z, 100.0).unwrap();
        assert_eq!((h.dist, h.object.as_str(), &h.textures[..]), (10.0, "#1", &["near.tga".to_owned()][..]));
        assert!(pick(&c, Vec3::new(5.0, 0.1, 0.0), Vec3::NEG_Z, 100.0).is_none());
        assert!(pick(&c, Vec3::ZERO, Vec3::NEG_Z, 5.0).is_none());
        assert_eq!(plain("../..\\C:evil.png"), "_.._C_evil.png");
        assert!(!plain("..").contains('.'));
    }
}
