// SPDX-License-Identifier: Apache-2.0
//! CPU-rasterize an assembled car (body + parts + wheels, textured from its PEG)
//! to a PNG, three-quarter view.
//!
//! usage: car_render <car name|file.car_xbox2> <out.png> [w h] [yaw_deg pitch_deg]
//!   A bare name (`car_2dr_sports05`) is read from `$SR1_PACKFILES`; textures come
//!   from `<name>.peg_xbox2`, then from every other PEG holding the name.
//!   CAR_RENDER_PAINT=r,g,b paint colour (0..1, default dark red; paint is picked at runtime).
//!   CAR_RENDER_WIRE=1 marks wheel hardpoints and the axle line in red.
//!   CAR_RENDER_ONLY=3,4 draws only those parts (plus the body unless -1 given).

use std::collections::HashMap;

use glam::{Vec3, Vec4};
use sr_formats::peg;
use sr_formats::vpp::PackSet;
use sr_vehicle::Car;

struct Tex {
    w: usize,
    h: usize,
    rgba: Vec<u8>,
}

impl Tex {
    fn sample(&self, u: f32, v: f32) -> [f32; 4] {
        let x = ((u.rem_euclid(1.0)) * self.w as f32) as usize % self.w;
        let y = ((v.rem_euclid(1.0)) * self.h as f32) as usize % self.h;
        let p = &self.rgba[(y * self.w + x) * 4..][..4];
        [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0, p[3] as f32 / 255.0]
    }
}

fn load_textures(packs: Option<&PackSet>, car: &Car, own_peg: Option<Vec<u8>>) -> HashMap<String, Tex> {
    let mut wanted: Vec<String> = (0..car.materials.len())
        .flat_map(|m| [car.diffuse_texture(m), car.decal_texture(m)])
        .flatten()
        .map(|s| s.to_ascii_lowercase())
        .collect();
    wanted.sort();
    wanted.dedup();
    let mut out = HashMap::new();
    let take = |data: &[u8], out: &mut HashMap<String, Tex>| {
        let Ok(entries) = peg::entries(data) else { return };
        for e in entries {
            let key = e.name.to_ascii_lowercase();
            if !wanted.contains(&key) || out.contains_key(&key) {
                continue;
            }
            // `misc-white.tga` (16x16 DXT1) decodes mostly black with the current
            // PEG reader (small-texture tiling?); it is plain white by name.
            if key.starts_with("misc-white") {
                out.insert(key, Tex { w: 1, h: 1, rgba: vec![255; 4] });
                continue;
            }
            if let Ok(t) = peg::decode(data, &e) {
                out.insert(key, Tex { w: t.width, h: t.height, rgba: t.rgba });
            }
        }
    };
    if let Some(d) = own_peg {
        take(&d, &mut out);
    }
    if let Some(packs) = packs {
        let missing: Vec<&String> = wanted.iter().filter(|w| !out.contains_key(*w)).collect();
        if !missing.is_empty() {
            eprintln!("searching all PEGs for {missing:?}");
            for (a, e) in packs.by_extension("peg_xbox2") {
                if wanted.iter().all(|w| out.contains_key(w)) {
                    break;
                }
                // Read the entry table first to avoid decoding unrelated PEGs.
                let Ok(data) = a.read(e) else { continue };
                let Ok(entries) = peg::entries(&data) else { continue };
                if entries.iter().any(|x| {
                    let k = x.name.to_ascii_lowercase();
                    wanted.contains(&k) && !out.contains_key(&k)
                }) {
                    take(&data, &mut out);
                }
            }
        }
    }
    for w in &wanted {
        if !out.contains_key(w) {
            eprintln!("texture not found: {w}");
        }
    }
    out
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: car_render <car name|file.car_xbox2> <out.png> [w h] [yaw pitch]");
        std::process::exit(2);
    }
    let (w, h): (usize, usize) = if args.len() >= 5 {
        (args[3].parse().unwrap_or(800), args[4].parse().unwrap_or(600))
    } else {
        (800, 600)
    };
    let yaw: f32 = args.get(5).and_then(|s| s.parse().ok()).unwrap_or(35.0);
    let pitch: f32 = args.get(6).and_then(|s| s.parse().ok()).unwrap_or(20.0);
    let src = &args[1];
    let packs = PackSet::open_default().ok();
    let (name, data, own_peg) = if src.ends_with(".car_xbox2") && std::path::Path::new(src).exists() {
        let p = std::path::Path::new(src);
        let peg = std::fs::read(p.with_extension("peg_xbox2")).ok();
        let name = p.file_stem().unwrap().to_string_lossy().to_string();
        let peg = peg.or_else(|| packs.as_ref().and_then(|ps| ps.read(&format!("{name}.peg_xbox2")).ok()));
        (name, std::fs::read(p).expect("read car"), peg)
    } else {
        let ps = packs.as_ref().expect("SR1_PACKFILES");
        let name = src.trim_end_matches(".car_xbox2").to_string();
        let data = ps.read(&format!("{name}.car_xbox2")).expect("car not found");
        (name.clone(), data, ps.read(&format!("{name}.peg_xbox2")).ok())
    };
    let car = Car::from_file(&name, &data).expect("parse car");
    eprintln!(
        "{name}: {} parts, {} wheels, {} materials, bbox {:?}..{:?}",
        car.parts.len(),
        car.wheels.len(),
        car.materials.len(),
        car.bbox_min,
        car.bbox_max
    );
    for wd in &car.wheels {
        eprintln!(
            "  wheel part {} axle {} {} {} at {:.3?} r {:.3} w {:.3} hubs {:?}",
            wd.part,
            wd.axle,
            if wd.left { "L" } else { "R" },
            if wd.steered { "steer" } else { "" },
            wd.position,
            wd.radius,
            wd.width,
            wd.hubs
        );
    }
    if std::env::var("CAR_RENDER_LIST").is_ok() {
        let desc = |g: &sr_vehicle::Geometry| {
            g.draws
                .iter()
                .map(|d| {
                    let m = d.2 as usize;
                    format!(
                        "{}:{:08x}:{}",
                        m,
                        car.materials.get(m).map(|x| x.shader).unwrap_or(0),
                        car.diffuse_texture(m).unwrap_or("-")
                    )
                })
                .collect::<Vec<_>>()
                .join(" ")
        };
        eprintln!("body: {}", desc(&car.body));
        for p in &car.parts {
            let t = p.world.translation;
            eprintln!(
                "part {} {:?} parent {:?} flags {:#x} at ({:.2},{:.2},{:.2}) verts {}: {}",
                p.index, p.kind, p.parent, p.flags, t.x, t.y, t.z, p.geometry.positions.len(), desc(&p.geometry)
            );
        }
    }
    let textures = load_textures(packs.as_ref(), &car, own_peg);
    if let Ok(dir) = std::env::var("CAR_RENDER_DUMP") {
        for (n, t) in &textures {
            let f = std::fs::File::create(format!("{dir}/{n}.png")).expect("dump");
            let mut e = png::Encoder::new(std::io::BufWriter::new(f), t.w as u32, t.h as u32);
            e.set_color(png::ColorType::Rgba);
            e.set_depth(png::BitDepth::Eight);
            e.write_header().expect("hdr").write_image_data(&t.rgba).expect("data");
        }
    }

    // Geometry selection.
    let only: Option<Vec<i64>> = std::env::var("CAR_RENDER_ONLY")
        .ok()
        .map(|s| s.split(',').filter_map(|x| x.trim().parse().ok()).collect());
    let mut geo = if only.as_ref().is_some_and(|o| o.contains(&-1)) {
        sr_vehicle::Geometry::default()
    } else {
        car.body.clone()
    };
    for p in car.parts.iter().filter(|p| p.visible || only.is_some()) {
        if let Some(o) = &only
            && !o.contains(&(p.index as i64))
        {
            continue;
        }
        let mut g = p.geometry.clone();
        g.transform(&p.world);
        geo.append(&g);
    }

    // Camera: orbit around the car centre.
    let centre = (car.bbox_min + car.bbox_max) * 0.5;
    let radius = (car.bbox_max - car.bbox_min).length() * 0.5;
    let (yr, pr) = (yaw.to_radians(), pitch.to_radians());
    let dir = Vec3::new(yr.sin() * pr.cos(), pr.sin(), yr.cos() * pr.cos());
    let fov = 40f32.to_radians();
    let dist = radius / (fov * 0.5).sin() * 0.8;
    let eye = centre + dir * dist;
    let view = glam::Mat4::look_at_rh(eye, centre, Vec3::Y);
    let proj = glam::Mat4::perspective_rh(fov, w as f32 / h as f32, 0.1, dist * 4.0);
    let vp = proj * view;
    let paint_colour: Vec<f32> = std::env::var("CAR_RENDER_PAINT")
        .ok()
        .map(|s| s.split(',').filter_map(|x| x.parse().ok()).collect())
        .filter(|v: &Vec<f32>| v.len() == 3)
        .unwrap_or(vec![0.55, 0.08, 0.06]);
    let light = Vec3::new(0.4, 0.8, 0.45).normalize();

    let mut color = vec![[0.0f32; 3]; w * h];
    for (i, c) in color.iter_mut().enumerate() {
        let t = (i / w) as f32 / h as f32;
        *c = [0.55 + 0.25 * t, 0.62 + 0.2 * t, 0.7 + 0.15 * t];
    }
    let mut depth = vec![f32::MAX; w * h];
    let clip: Vec<Vec4> = geo
        .positions
        .iter()
        .map(|p| vp * Vec3::from(*p).extend(1.0))
        .collect();
    let mut back = 0usize;
    let mut front = 0usize;
    for &(first, count, mat) in &geo.draws {
        let m = mat as usize;
        let diffuse = car.diffuse_texture(m).and_then(|n| textures.get(&n.to_ascii_lowercase()));
        let decal = car.decal_texture(m).and_then(|n| textures.get(&n.to_ascii_lowercase()));
        let shader = car.materials.get(m).map(|x| x.shader).unwrap_or(0);
        let glass = diffuse.is_none()
            && (shader == sr_vehicle::material::WINDOW_SHADER
                || shader == sr_vehicle::material::MIRROR_SHADER
                || car.materials.get(m).is_some_and(|x| x.texture(sr_vehicle::material::DIFFUSE).is_none()));
        let paint = shader == sr_vehicle::material::PAINT_SHADER;
        for t in geo.indices[first as usize..(first + count) as usize].chunks_exact(3) {
            let idx = [t[0] as usize, t[1] as usize, t[2] as usize];
            let cs = idx.map(|i| clip[i]);
            if cs.iter().any(|c| c.w <= 0.01) {
                continue;
            }
            let ndc = cs.map(|c| c.truncate() / c.w);
            let sx = ndc.map(|n| (n.x * 0.5 + 0.5) * w as f32);
            let sy = ndc.map(|n| (0.5 - n.y * 0.5) * h as f32);
            let area = (sx[1] - sx[0]) * (sy[2] - sy[0]) - (sx[2] - sx[0]) * (sy[1] - sy[0]);
            if area.abs() < 1e-8 {
                continue;
            }
            // Screen y points down: CCW in NDC = negative area here.
            if area > 0.0 {
                back += 1;
            } else {
                front += 1;
            }
            let pa = idx.map(|i| Vec3::from(geo.positions[i]));
            let fnrm = (pa[1] - pa[0]).cross(pa[2] - pa[0]).normalize_or_zero();
            let minx = sx.iter().cloned().fold(f32::MAX, f32::min).floor().max(0.0) as usize;
            let maxx = (sx.iter().cloned().fold(f32::MIN, f32::max).ceil() as isize).min(w as isize - 1);
            let miny = sy.iter().cloned().fold(f32::MAX, f32::min).floor().max(0.0) as usize;
            let maxy = (sy.iter().cloned().fold(f32::MIN, f32::max).ceil() as isize).min(h as isize - 1);
            if maxx < 0 || maxy < 0 {
                continue;
            }
            let iw = cs.map(|c| 1.0 / c.w);
            for y in miny..=maxy as usize {
                for x in minx..=maxx as usize {
                    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                    let w0 = ((sx[1] - px) * (sy[2] - py) - (sx[2] - px) * (sy[1] - py)) / area;
                    let w1 = ((sx[2] - px) * (sy[0] - py) - (sx[0] - px) * (sy[2] - py)) / area;
                    let w2 = 1.0 - w0 - w1;
                    if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                        continue;
                    }
                    let z = w0 * ndc[0].z + w1 * ndc[1].z + w2 * ndc[2].z;
                    let k = y * w + x;
                    if z >= depth[k] {
                        continue;
                    }
                    // Perspective-correct attributes.
                    let pw = [w0 * iw[0], w1 * iw[1], w2 * iw[2]];
                    let s = pw[0] + pw[1] + pw[2];
                    let uv = |c: usize| {
                        (pw[0] * geo.uvs[idx[0]][c] + pw[1] * geo.uvs[idx[1]][c] + pw[2] * geo.uvs[idx[2]][c]) / s
                    };
                    let (u, v) = (uv(0), uv(1));
                    let uv1 = |c: usize| {
                        (pw[0] * geo.uvs1[idx[0]][c] + pw[1] * geo.uvs1[idx[1]][c] + pw[2] * geo.uvs1[idx[2]][c]) / s
                    };
                    let (u1, v1) = (uv1(0), uv1(1));
                    let mut n = Vec3::ZERO;
                    for j in 0..3 {
                        n += Vec3::from(geo.normals[idx[j]]) * pw[j];
                    }
                    let mut n = n.normalize_or(fnrm);
                    let to_eye = (eye - pa[0]).normalize();
                    if n.dot(to_eye) < 0.0 {
                        n = -n;
                    }
                    let mut base = match diffuse {
                        Some(t) => t.sample(u, v),
                        None => [0.75, 0.75, 0.75, 1.0],
                    };
                    if paint {
                        for c in 0..3 {
                            base[c] *= paint_colour[c];
                        }
                    }
                    if let Some(d) = decal {
                        let o = d.sample(u1, v1);
                        for c in 0..3 {
                            base[c] = base[c] * (1.0 - o[3]) + o[c] * o[3];
                        }
                    }
                    if glass {
                        base = [0.15, 0.2, 0.25, 1.0];
                    } else if diffuse.is_some() && base[3] < 0.3 {
                        continue;
                    }
                    depth[k] = z;
                    let lambert = n.dot(light).max(0.0);
                    let shade = 0.35 + 0.65 * lambert;
                    let spec = if glass { n.dot((light + to_eye).normalize()).max(0.0).powf(40.0) } else { 0.0 };
                    color[k] = [
                        base[0] * shade + spec,
                        base[1] * shade + spec,
                        base[2] * shade + spec,
                    ];
                }
            }
        }
    }
    eprintln!("triangles facing camera: {front}, facing away: {back}");
    if std::env::var("CAR_RENDER_WIRE").is_ok() {
        for wd in &car.wheels {
            let c = vp * wd.position.extend(1.0);
            if c.w <= 0.0 {
                continue;
            }
            let (x, y) = ((c.x / c.w * 0.5 + 0.5) * w as f32, (0.5 - c.y / c.w * 0.5) * h as f32);
            for dy in -3i32..=3 {
                for dx in -3i32..=3 {
                    let (px, py) = (x as i32 + dx, y as i32 + dy);
                    if px >= 0 && py >= 0 && (px as usize) < w && (py as usize) < h {
                        color[py as usize * w + px as usize] = [1.0, 0.0, 0.0];
                    }
                }
            }
        }
    }
    let pixels: Vec<u8> = color
        .iter()
        .flat_map(|c| c.map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8))
        .collect();
    let file = std::fs::File::create(&args[2]).expect("create png");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w as u32, h as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().expect("png header").write_image_data(&pixels).expect("png data");
    eprintln!("wrote {}", args[2]);
}
