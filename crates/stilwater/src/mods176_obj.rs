// SPDX-License-Identifier: Apache-2.0
//! mods176 (USER s175: "goal is to make this EXTREMELY moddable"): Wavefront .obj + .mtl + .png models for mods, so that a modder
//! needs nothing but Blender (or any other 3D program). Used wherever a .swpm / .swcol is allowed (props/, .bld lines).
//! OBJ space = engine space: metres, Y up, right-handed, faces counter-clockwise; +Z is the model's front (Blender's OBJ export
//! with its default "Forward -Z, Up Y"). Texture coordinates: OBJ v = 0 at the bottom, engine v = 0 at the top.
//! Material names steer the look: `glass` in the name = glass, `_cut` = cut-out alpha (fences, leaves), see bldmod.rs.
//! Every file goes through mods175::safe_file (stays inside the mod folder) and the size limits below.

use sr_render::ModelVertex;
use std::collections::HashMap;
use std::path::Path;

use glam::Vec3;

const MAX_OBJ: u64 = 64 << 20;
const MAX_MTL: u64 = 1 << 20;
const MAX_VERTS: usize = 1_000_000;
const MAX_TRIS: usize = 1_000_000;
const MAX_MATS: usize = 256;
/// All pictures of one model together (texels).
const MAX_TEXELS: usize = 64 << 20;

pub type Tex = (String, u32, u32, Vec<Vec<u8>>);
pub type Mesh = (Vec<ModelVertex>, Vec<u32>, Vec<(u32, u32, Option<String>, bool)>, Vec<Tex>);

pub fn is_obj(f: &str) -> bool {
    f.len() > 4 && f.is_char_boundary(f.len() - 4) && f[f.len() - 4..].eq_ignore_ascii_case(".obj")
}

/// A parsed .obj: triangles per material, not yet any texture.
#[derive(Default, Debug)]
pub struct Obj {
    pub verts: Vec<ModelVertex>,
    /// (material name, indices), in order of first use
    pub parts: Vec<(String, Vec<u32>)>,
    pub mtllibs: Vec<String>,
}

fn nums<const N: usize>(it: &mut dyn Iterator<Item = &str>, line: usize) -> Result<[f32; N], String> {
    let mut o = [0.0; N];
    for x in o.iter_mut() {
        *x = it.next().and_then(|t| t.parse::<f32>().ok()).filter(|v| v.is_finite() && v.abs() < 1.0e6).ok_or(format!("line {line}: bad number"))?;
    }
    Ok(o)
}

/// Text -> triangles. Polygons are cut into fans; missing normals = flat shading.
pub fn parse(text: &str) -> Result<Obj, String> {
    let (mut p, mut t, mut n): (Vec<[f32; 3]>, Vec<[f32; 2]>, Vec<[f32; 3]>) = Default::default();
    let mut o = Obj::default();
    let mut part = usize::MAX;
    let mut mat = String::from("none");
    let mut seen: HashMap<(u32, u32, u32), u32> = HashMap::new();
    let mut tris = 0usize;
    let mut faces = 0u32;
    // a line may go on after a backslash
    let joined;
    let text = if text.contains("\\\n") || text.contains("\\\r\n") {
        joined = text.replace("\\\r\n", " ").replace("\\\n", " ");
        &joined
    } else {
        text
    };
    for (li, l) in text.lines().enumerate() {
        let li = li + 1;
        let l = l.trim();
        let (k, rest) = l.split_once(char::is_whitespace).unwrap_or((l, ""));
        let rest = rest.trim();
        let mut w = rest.split_whitespace();
        match k {
            "v" => p.push(nums::<3>(&mut w, li)?),
            "vt" => t.push(nums::<2>(&mut w, li)?),
            "vn" => n.push(nums::<3>(&mut w, li)?),
            "mtllib" if !rest.is_empty() && o.mtllibs.len() < 16 => o.mtllibs.push(rest.to_owned()),
            "usemtl" => {
                mat = if rest.is_empty() { "none".into() } else { rest.chars().take(80).collect() };
                part = usize::MAX;
            }
            "f" => {
                if part == usize::MAX {
                    part = match o.parts.iter().position(|x| x.0 == mat) {
                        Some(i) => i,
                        None if o.parts.len() >= MAX_MATS => return Err(format!("more than {MAX_MATS} materials")),
                        None => {
                            o.parts.push((mat.clone(), Vec::new()));
                            o.parts.len() - 1
                        }
                    };
                }
                faces += 1;
                // corner = v | v/vt | v//vn | v/vt/vn, 1-based, negative = from the end
                let at = |s: &str, len: usize| -> Result<usize, String> {
                    let i: i64 = s.parse().map_err(|_| format!("line {li}: bad face"))?;
                    let i = if i < 0 { len as i64 + i } else { i - 1 };
                    if i < 0 || i >= len as i64 { Err(format!("line {li}: a face uses a point that is not there")) } else { Ok(i as usize) }
                };
                let mut c: Vec<(usize, Option<usize>, Option<usize>)> = Vec::new();
                for f in w {
                    let mut x = f.split('/');
                    let v = at(x.next().unwrap_or(""), p.len())?;
                    let vt = x.next().filter(|s| !s.is_empty()).map(|s| at(s, t.len())).transpose()?;
                    let vn = x.next().filter(|s| !s.is_empty()).map(|s| at(s, n.len())).transpose()?;
                    c.push((v, vt, vn));
                    if c.len() > 1024 {
                        return Err(format!("line {li}: a face with more than 1024 corners"));
                    }
                }
                if c.len() < 3 {
                    continue; // lines and points
                }
                tris += c.len() - 2;
                if tris > MAX_TRIS {
                    return Err(format!("more than {MAX_TRIS} triangles"));
                }
                // Newell normal of the polygon
                let mut fnv = Vec3::ZERO;
                for i in 0..c.len() {
                    let (a, b) = (Vec3::from(p[c[i].0]), Vec3::from(p[c[(i + 1) % c.len()].0]));
                    fnv += Vec3::new((a.y - b.y) * (a.z + b.z), (a.z - b.z) * (a.x + b.x), (a.x - b.x) * (a.y + b.y));
                }
                let fnv = fnv.normalize_or(Vec3::Y);
                let mut ids = Vec::with_capacity(c.len());
                for (v, vt, vn) in c {
                    let nv = vn.map(|i| Vec3::from(n[i])).filter(|x| x.length_squared() > 1e-8).map(Vec3::normalize);
                    // flat shaded corners are not shared between faces
                    let key = (v as u32, vt.map_or(u32::MAX, |i| i as u32), if nv.is_some() { vn.unwrap_or(0) as u32 } else { u32::MAX - faces });
                    let next = o.verts.len() as u32;
                    let id = *seen.entry(key).or_insert(next);
                    if id == next {
                        if o.verts.len() >= MAX_VERTS {
                            return Err(format!("more than {MAX_VERTS} points"));
                        }
                        let uv = vt.map_or([0.0; 2], |i| [t[i][0], 1.0 - t[i][1]]);
                        o.verts.push(ModelVertex { pos: p[v], normal: nv.unwrap_or(fnv).to_array(), uv, uv1: [0.0; 2], uv2: [0.0; 2] });
                    }
                    ids.push(id);
                }
                for i in 1..ids.len() - 1 {
                    // engine rule (propmod / bldmod): front faces wind with the vertex normals
                    let mut tri = [ids[0], ids[i], ids[i + 1]];
                    let [a, b, d] = tri.map(|k| Vec3::from(o.verts[k as usize].pos));
                    let s: Vec3 = tri.iter().map(|&k| Vec3::from(o.verts[k as usize].normal)).sum();
                    if (b - a).cross(d - a).dot(s) < 0.0 {
                        tri.swap(1, 2);
                    }
                    o.parts[part].1.extend(tri);
                }
            }
            _ => {} // o, g, s, vp, l, comments
        }
    }
    o.parts.retain(|x| !x.1.is_empty());
    if o.parts.is_empty() { Err("no faces in this .obj".into()) } else { Ok(o) }
}

/// .mtl: material -> (colour 0..1, picture).
fn parse_mtl(text: &str) -> HashMap<String, ([f32; 3], Option<String>)> {
    let mut out: HashMap<String, ([f32; 3], Option<String>)> = HashMap::new();
    let mut cur = None;
    for l in text.lines() {
        let l = l.trim();
        let (k, rest) = l.split_once(char::is_whitespace).unwrap_or((l, ""));
        let rest = rest.trim();
        if k == "newmtl" && out.len() < 4096 {
            let n: String = rest.chars().take(80).collect();
            out.insert(n.clone(), ([0.8; 3], None));
            cur = Some(n);
        }
        let Some(m) = cur.as_ref().and_then(|c| out.get_mut(c)) else { continue };
        match k {
            "Kd" => {
                if let Ok(c) = nums::<3>(&mut rest.split_whitespace(), 0) {
                    m.0 = c.map(|x| x.clamp(0.0, 1.0));
                }
            }
            "map_Kd" => {
                // options (-s 1 1 1, -bm 1 ...) come first: then the name is the last word
                let f = if rest.starts_with('-') { rest.split_whitespace().last().unwrap_or("") } else { rest };
                m.1 = (!f.is_empty()).then(|| f.trim_matches('"').to_owned());
            }
            _ => {}
        }
    }
    out
}

/// A file named in an .obj / .mtl: relative to the folder of the .obj, else (3D programs like to write full paths) the bare file
/// name in that folder. Always inside `base`.
fn beside(base: &Path, dir: &str, name: &str, max: u64) -> Result<std::path::PathBuf, String> {
    let bare = name.rsplit(['/', '\\']).next().unwrap_or(name);
    crate::mods175::safe_file(base, &format!("{dir}{name}"), max).or_else(|_| crate::mods175::safe_file(base, &format!("{dir}{bare}"), max))
}

fn text_of(p: &Path, max: u64) -> Result<String, String> {
    let b = crate::mods175::read_limited(p, max)?;
    if b.contains(&0) {
        return Err("not a text file".into());
    }
    Ok(String::from_utf8_lossy(&b).into_owned())
}

/// `<base>/<rel>` (.obj) with its materials. `tag` keeps texture names of different mods apart.
pub fn load(base: &Path, rel: &str, tag: &str) -> Result<Mesh, String> {
    let p = crate::mods175::safe_file(base, rel, MAX_OBJ)?;
    let o = parse(&text_of(&p, MAX_OBJ)?).map_err(|e| format!("{rel}: {e}"))?;
    let dir = rel.rfind(['/', '\\']).map_or("", |i| &rel[..=i]);
    let mut mats = HashMap::new();
    let mut miss = None;
    for m in &o.mtllibs {
        match beside(base, dir, m, MAX_MTL).and_then(|p| text_of(&p, MAX_MTL)) {
            Ok(t) => mats.extend(parse_mtl(&t)),
            Err(e) => miss = Some(e),
        }
    }
    if mats.is_empty() && let Some(e) = miss {
        return Err(format!("{rel}: material file {e}"));
    }
    let (mut idx, mut draws, mut texs): (Vec<u32>, Vec<_>, Vec<Tex>) = Default::default();
    let mut texels = 0usize;
    let mut done: HashMap<String, (u32, u32, Vec<Vec<u8>>)> = HashMap::new(); // several materials, one picture
    for (name, ix) in &o.parts {
        let (kd, map) = mats.get(name).cloned().unwrap_or(([0.8; 3], None));
        let (w, h, levels) = match &map {
            Some(f) => match done.get(f) {
                Some(t) => t.clone(),
                None => {
                    if !f.to_ascii_lowercase().ends_with(".png") {
                        return Err(format!("{rel}: material {name}: pictures must be .png ({f})"));
                    }
                    let p = beside(base, dir, f, crate::mods175::MAX_IMAGE).map_err(|e| format!("{rel}: material {name}: {e}"))?;
                    let t = crate::mods175::load_texture(&p, name, crate::mods175::MAX_IMAGE_DIM).map_err(|e| format!("{rel}: material {name}: {e}"))?;
                    let t = (t.width, t.height, t.levels);
                    done.insert(f.clone(), t.clone());
                    t
                }
            },
            None => {
                // plain colour (.mtl colours are linear)
                let c = kd.map(|x| {
                    let s = if x <= 0.0031308 { x * 12.92 } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 };
                    (s * 255.0).round() as u8
                });
                (4, 4, vec![[c[0], c[1], c[2], 255].repeat(16)])
            }
        };
        texels += w as usize * h as usize;
        if texels > MAX_TEXELS {
            return Err(format!("{rel}: its pictures are too big together (limit 64 million pixels)"));
        }
        let tex = format!("{tag}:{name}");
        draws.push((idx.len() as u32, ix.len() as u32, Some(tex.clone()), name.to_ascii_lowercase().contains("glass")));
        idx.extend(ix);
        texs.push((tex, w, h, levels));
    }
    Ok((o.verts, idx, draws, texs))
}

/// Collision triangles from an .obj (materials do not matter).
pub fn load_col(base: &Path, rel: &str) -> Result<(Vec<[f32; 3]>, Vec<[u32; 3]>), String> {
    let p = crate::mods175::safe_file(base, rel, MAX_OBJ)?;
    let o = parse(&text_of(&p, MAX_OBJ)?).map_err(|e| format!("{rel}: {e}"))?;
    let t = o.parts.iter().flat_map(|x| x.1.chunks_exact(3)).map(|t| [t[0], t[1], t[2]]).collect();
    Ok((o.verts.iter().map(|v| v.pos).collect(), t))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOX: &str = "mtllib my box.mtl\no Box\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nvn 0 0 1\nusemtl red\nf 1/1/1 2/2/1 3/3/1 4/4/1\nusemtl pic\nf -4/-4 -3/-3 -2/-2\nusemtl red\nf 1 2 3\n";

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("mods176_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn png(p: &Path, w: u32, h: u32) {
        let mut e = png::Encoder::new(std::fs::File::create(p).unwrap(), w, h);
        e.set_color(png::ColorType::Rgb);
        e.write_header().unwrap().write_image_data(&vec![9u8; (w * h * 3) as usize]).unwrap();
    }

    #[test]
    fn mods176_obj_reads_faces_and_materials() {
        let o = parse(BOX).unwrap();
        assert_eq!(o.parts.len(), 2);
        assert_eq!((o.parts[0].0.as_str(), o.parts[0].1.len()), ("red", 9)); // quad = 2 triangles, + 1
        assert_eq!(o.verts[0].uv, [0.0, 1.0]); // v turned over
        assert_eq!(o.verts[4].normal, [0.0, 0.0, 1.0]); // no normal given: from the face
        // a clockwise face with a normal towards the viewer is turned round
        let o = parse("v 0 0 0\nv 1 0 0\nv 1 1 0\nvn 0 0 1\nf 3//1 2//1 1//1\n").unwrap();
        let t = &o.parts[0].1;
        let q = |i: usize| Vec3::from(o.verts[t[i] as usize].pos);
        assert!((q(1) - q(0)).cross(q(2) - q(0)).z > 0.0);
        for bad in ["", "v 1 2\n", "v 1 2 nan\nf 1 1 1", "v 0 0 0\nf 1 2 3\n", "v 0 0 0\nf 0 0 0\n", "v 0 0 0\nf -2 1 1\n", "v 0 0 0\nf 1/9 1 1\n", "v 0 0 0\nf a b c\n", "v 1e30 0 0\n", "f\n", "v 0 0 0\nf 1 1\n"] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn mods176_obj_files_stay_inside_the_mod() {
        let root = tmp("obj");
        let base = root.join("mod");
        std::fs::create_dir_all(base.join("tex")).unwrap();
        std::fs::write(base.join("a.obj"), BOX).unwrap();
        png(&base.join("wall.png"), 8, 4);
        png(&root.join("secret.png"), 8, 8);
        let mtl = |map: &str| std::fs::write(base.join("my box.mtl"), format!("newmtl red\nKd 1 0 0\nnewmtl pic\nmap_Kd {map}\n")).unwrap();
        // full path of the modder's own computer -> the file beside the .obj
        for ok in ["wall.png", "C:\\Users\\me\\wall.png", "/home/me/wall.png", "-s 1 1 1 wall.png", "../wall.png"] {
            mtl(ok);
            let m = load(&base, "a.obj", "t").unwrap_or_else(|e| panic!("{ok}: {e}"));
            assert_eq!((m.2.len(), m.3[1].1, m.3[1].2), (2, 8, 4));
            assert_eq!(m.3[0].3[0][..4], [255, 0, 0, 255]);
            assert_eq!(m.3[0].0, "t:red");
        }
        for bad in ["../secret.png", "wall.jpg", "nothing.png", "a.obj"] {
            mtl(bad);
            assert!(load(&base, "a.obj", "t").is_err(), "{bad}");
        }
        assert!(load(&base, "../mod/a.obj", "t").is_err());
        std::fs::remove_file(base.join("my box.mtl")).unwrap();
        assert!(load(&base, "a.obj", "t").unwrap_err().contains("material file"));
        assert_eq!(load_col(&base, "a.obj").unwrap().1.len(), 4);
        std::fs::write(base.join("b.obj"), [0u8, 1, 2]).unwrap();
        assert!(load(&base, "b.obj", "t").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}
