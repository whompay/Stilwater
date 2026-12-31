// SPDX-License-Identifier: Apache-2.0
//! Software-rasterize chunks (world space, engine convention) to a PPM image, for
//! checking geometry, textures and winding without a GPU.
//!
//! usage: chunk_render <out.ppm> <w> <h> top|persp|backface <cam...> -- <file.bbchunk_xbox2>...
//!   top:  cam = (none)   orthographic, looking down -Y, north (-Z) up, fits all chunks
//!   persp/backface: cam = ex ey ez tx ty tz fov_deg
//!   CHUNK_PEGS=a.peg_xbox2:b.peg_xbox2 adds shared PEGs searched after the chunk's own.
//!   backface: back-facing triangles drawn red (front = CCW in a right-handed view).
//!   Files (chunks and CHUNK_PEGS) that do not exist on disk are read by name from
//!   `$SR1_PACKFILES`. LAYERS=1 composites the material layers like the renderer:
//!   decal slots 0xC596A112 (UV1) / 0x5C9FF0A8 (UV2) by their alpha, terrain
//!   0xC6EF4EFD layer B (UV1) by the mask's red channel (UV2).

use std::collections::HashMap;

struct Tex {
    w: usize,
    h: usize,
    rgba: Vec<u8>,
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn norm(a: [f32; 3]) -> [f32; 3] {
    let l = dot(a, a).sqrt().max(1e-9);
    [a[0] / l, a[1] / l, a[2] / l]
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let sep = args.iter().position(|a| a == "--").expect("missing --");
    let out = &args[1];
    let (w, h): (usize, usize) = (args[2].parse().unwrap(), args[3].parse().unwrap());
    let mode = args[4].as_str();
    let cam: Vec<f32> = args[5..sep].iter().map(|s| s.parse().unwrap()).collect();
    let files = &args[sep + 1..];

    let packs = sr_formats::vpp::PackSet::open_default().ok();
    let read = |f: &str| -> Option<Vec<u8>> {
        std::fs::read(f).ok().or_else(|| {
            let name = std::path::Path::new(f).file_name()?.to_str()?;
            packs.as_ref()?.read(name).ok()
        })
    };
    let mut chunks = Vec::new();
    for f in files {
        let data = read(f).expect("chunk file");
        let c = sr_chunk::parse(&data).unwrap();
        let peg = read(&std::path::Path::new(f).with_extension("peg_xbox2").display().to_string());
        chunks.push((c, peg));
    }
    let layers_on = std::env::var("LAYERS").is_ok_and(|v| v == "1");
    // Shared PEGs (e.g. sr_alwaysload.peg_xbox2), colon-separated in CHUNK_PEGS.
    let extra: Vec<Vec<u8>> = std::env::var("CHUNK_PEGS")
        .unwrap_or_default()
        .split(':')
        .filter(|s| !s.is_empty())
        .filter_map(|p| read(p))
        .collect();
    let mut bmin = [f32::MAX; 3];
    let mut bmax = [f32::MIN; 3];
    for (c, _) in &chunks {
        for k in 0..3 {
            bmin[k] = bmin[k].min(c.bounds_min[k]);
            bmax[k] = bmax[k].max(c.bounds_max[k]);
        }
    }
    eprintln!("bounds {bmin:?} .. {bmax:?}");
    // Projection: returns (sx, sy, depth, 1/w) with sy pointing up.
    let top = mode == "top";
    let (eye, f, r, u, tanf) = if top {
        ([0.0; 3], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0], 1.0)
    } else {
        let eye = [cam[0], cam[1], cam[2]];
        let f = norm(sub([cam[3], cam[4], cam[5]], eye));
        let r = norm(cross(f, [0.0, 1.0, 0.0]));
        let u = cross(r, f);
        (eye, f, r, u, (cam[6].to_radians() * 0.5).tan())
    };
    let aspect = w as f32 / h as f32;
    let (cx, cz) = ((bmin[0] + bmax[0]) * 0.5, (bmin[2] + bmax[2]) * 0.5);
    let half = ((bmax[0] - bmin[0]) / aspect).max(bmax[2] - bmin[2]) * 0.5 * 1.02;
    let project = |p: [f32; 3]| -> Option<[f32; 4]> {
        if top {
            let x = (p[0] - cx) / (half * aspect);
            let y = -(p[2] - cz) / half;
            Some([(x * 0.5 + 0.5) * w as f32, (y * 0.5 + 0.5) * h as f32, -p[1], 1.0])
        } else {
            let d = sub(p, eye);
            let z = dot(d, f);
            if z < 0.5 {
                return None;
            }
            let x = dot(d, r) / (z * tanf * aspect);
            let y = dot(d, u) / (z * tanf);
            Some([(x * 0.5 + 0.5) * w as f32, (y * 0.5 + 0.5) * h as f32, z, 1.0 / z])
        }
    };
    let light = norm([0.4, 0.8, 0.3]);
    let mut color = vec![[135u8, 170, 210]; w * h];
    let mut depth = vec![f32::MAX; w * h];
    let mut texid: Vec<String> = vec![String::new(); w * h];
    let mut back = 0usize;
    let mut front = 0usize;
    for (c, peg) in &chunks {
        let mut pegs: Vec<&Vec<u8>> = peg.iter().collect();
        pegs.extend(extra.iter());
        let entries: Vec<(usize, sr_formats::peg::PegEntry)> = pegs
            .iter()
            .enumerate()
            .flat_map(|(i, p)| sr_formats::peg::entries(p).unwrap_or_default().into_iter().map(move |e| (i, e)))
            .collect();
        let mut cache: HashMap<usize, Option<Tex>> = HashMap::new();
        let mut by_name: HashMap<String, Option<Tex>> = HashMap::new();
        let m = c.merged();
        for s in &m.submeshes {
            // Layers: (texture, uv set, mask texture) per material.
            let mut layer_list: Vec<(String, usize, Option<String>)> = Vec::new();
            let mut base_name: Option<String> = None;
            if layers_on {
                let mat = &c.materials[s.material];
                let slot = |want: u32| {
                    mat.textures
                        .iter()
                        .find(|(sl, _)| *sl == want)
                        .map(|(_, i)| c.textures[*i].clone())
                        .filter(|n| !n.to_ascii_lowercase().starts_with("missing"))
                };
                if mat.shader == 0xC6EF_4EFD {
                    base_name = slot(0x79A0_0DFF);
                    if let (Some(b), Some(mk)) = (slot(0xE0A9_5C45), slot(0x2CC5_917C)) {
                        layer_list.push((b, 1, Some(mk)));
                    }
                }
                let diffuse = s.texture.map(|t| c.textures[t].to_ascii_lowercase());
                for (sl, uvset, flag) in [(sr_chunk::SLOT_DECAL1, 1, sr_chunk::SUBMESH_UV1), (sr_chunk::SLOT_DECAL2, 2, sr_chunk::SUBMESH_UV2)] {
                    if let Some(d) = slot(sl).filter(|d| Some(d.to_ascii_lowercase()) != diffuse && s.flags & flag != 0) {
                        layer_list.push((d, uvset, None));
                    }
                }
                for name in layer_list.iter().flat_map(|l| [Some(l.0.clone()), l.2.clone()]).flatten().chain(base_name.clone()) {
                    by_name.entry(name.to_ascii_lowercase()).or_insert_with(|| {
                        let (pi, e) = entries.iter().find(|e| e.1.name.eq_ignore_ascii_case(&name))?;
                        let d = sr_formats::peg::decode(pegs[*pi], e).ok()?;
                        Some(Tex { w: d.width, h: d.height, rgba: d.rgba })
                    });
                }
            }
            let sample = |t: &Tex, u: f32, v: f32| -> [f32; 4] {
                let x = ((u.rem_euclid(1.0)) * t.w as f32) as usize % t.w;
                let y = ((v.rem_euclid(1.0)) * t.h as f32) as usize % t.h;
                let o = (y * t.w + x) * 4;
                [t.rgba[o] as f32, t.rgba[o + 1] as f32, t.rgba[o + 2] as f32, t.rgba[o + 3] as f32 / 255.0]
            };
            let base_override = base_name.as_ref().and_then(|n| by_name.get(&n.to_ascii_lowercase())).and_then(|t| t.as_ref());
            let tex = base_override.or_else(|| s.texture.and_then(|t| {
                cache
                    .entry(t)
                    .or_insert_with(|| {
                        let name = &c.textures[t];
                        let (pi, e) = entries.iter().find(|e| e.1.name.eq_ignore_ascii_case(name))?;
                        let d = sr_formats::peg::decode(pegs[*pi], e).ok()?;
                        Some(Tex { w: d.width, h: d.height, rgba: d.rgba })
                    })
                    .as_ref()
            }));
            let a = s.first_index as usize;
            for t in m.indices[a..a + s.index_count as usize].chunks_exact(3) {
                let i = [t[0] as usize, t[1] as usize, t[2] as usize];
                let (Some(p0), Some(p1), Some(p2)) =
                    (project(m.positions[i[0]]), project(m.positions[i[1]]), project(m.positions[i[2]]))
                else {
                    continue;
                };
                let area = (p1[0] - p0[0]) * (p2[1] - p0[1]) - (p2[0] - p0[0]) * (p1[1] - p0[1]);
                if area.abs() < 1e-9 {
                    continue;
                }
                let is_back = area < 0.0;
                if is_back {
                    back += 1;
                    if mode != "backface" {
                        continue;
                    }
                } else {
                    front += 1;
                }
                let fn_ = norm(cross(
                    sub(m.positions[i[1]], m.positions[i[0]]),
                    sub(m.positions[i[2]], m.positions[i[0]]),
                ));
                let shade = 0.45 + 0.55 * dot(fn_, light).abs();
                let x0 = p0[0].min(p1[0]).min(p2[0]).floor().max(0.0) as usize;
                let x1 = (p0[0].max(p1[0]).max(p2[0]).ceil() as isize).min(w as isize - 1);
                let y0 = p0[1].min(p1[1]).min(p2[1]).floor().max(0.0) as usize;
                let y1 = (p0[1].max(p1[1]).max(p2[1]).ceil() as isize).min(h as isize - 1);
                if x1 < 0 || y1 < 0 || (x1 as usize) < x0 || (y1 as usize) < y0 {
                    continue;
                }
                let uv = [m.uvs[i[0]], m.uvs[i[1]], m.uvs[i[2]]];
                let uv1 = [m.uvs1[i[0]], m.uvs1[i[1]], m.uvs1[i[2]]];
                let uv2 = [m.uvs2[i[0]], m.uvs2[i[1]], m.uvs2[i[2]]];
                for y in y0..=y1 as usize {
                    for x in x0..=x1 as usize {
                        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                        let w0 = ((p1[0] - px) * (p2[1] - py) - (p2[0] - px) * (p1[1] - py)) / area;
                        let w1 = ((p2[0] - px) * (p0[1] - py) - (p0[0] - px) * (p2[1] - py)) / area;
                        let w2 = 1.0 - w0 - w1;
                        if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                            continue;
                        }
                        let iw = w0 * p0[3] + w1 * p1[3] + w2 * p2[3];
                        let z = if top { w0 * p0[2] + w1 * p1[2] + w2 * p2[2] } else { 1.0 / iw };
                        let idx = (h - 1 - y) * w + x;
                        if z >= depth[idx] {
                            continue;
                        }
                        let rgb = if is_back {
                            [255.0, 0.0, 0.0]
                        } else if let Some(tx) = tex {
                            let uu = (w0 * uv[0][0] * p0[3] + w1 * uv[1][0] * p1[3] + w2 * uv[2][0] * p2[3]) / iw;
                            let vv = (w0 * uv[0][1] * p0[3] + w1 * uv[1][1] * p1[3] + w2 * uv[2][1] * p2[3]) / iw;
                            let tx_ = ((uu.rem_euclid(1.0)) * tx.w as f32) as usize % tx.w;
                            let ty_ = ((vv.rem_euclid(1.0)) * tx.h as f32) as usize % tx.h;
                            let o = (ty_ * tx.w + tx_) * 4;
                            if tx.rgba[o + 3] < 128 && layer_list.is_empty() && base_override.is_none() {
                                continue;
                            }
                            let mut rgb = [tx.rgba[o] as f32, tx.rgba[o + 1] as f32, tx.rgba[o + 2] as f32];
                            let interp = |set: &[[f32; 2]; 3]| {
                                [
                                    (w0 * set[0][0] * p0[3] + w1 * set[1][0] * p1[3] + w2 * set[2][0] * p2[3]) / iw,
                                    (w0 * set[0][1] * p0[3] + w1 * set[1][1] * p1[3] + w2 * set[2][1] * p2[3]) / iw,
                                ]
                            };
                            for (name, set, mask) in &layer_list {
                                let Some(Some(lt)) = by_name.get(&name.to_ascii_lowercase()) else { continue };
                                let luv = interp(if *set == 1 { &uv1 } else { &uv2 });
                                let c = sample(lt, luv[0], luv[1]);
                                let a = match mask {
                                    Some(mk) => match by_name.get(&mk.to_ascii_lowercase()) {
                                        Some(Some(mt)) => {
                                            let muv = interp(&uv2);
                                            sample(mt, muv[0], muv[1])[0] / 255.0
                                        }
                                        _ => 0.0,
                                    },
                                    None => c[3],
                                };
                                for k in 0..3 {
                                    rgb[k] += (c[k] - rgb[k]) * a;
                                }
                            }
                            rgb
                        } else if s.flags & sr_chunk::SUBMESH_WATER != 0 {
                            [40.0, 80.0, 120.0]
                        } else {
                            [200.0, 0.0, 200.0]
                        };
                        let k = if is_back { 1.0 } else { shade };
                        depth[idx] = z;
                        texid[idx] = s.texture.map(|t| c.textures[t].clone()).unwrap_or_default();
                        color[idx] = [(rgb[0] * k) as u8, (rgb[1] * k) as u8, (rgb[2] * k) as u8];
                    }
                }
            }
        }
    }
    eprintln!("front {front} back {back} (back fraction {:.3})", back as f32 / (front + back).max(1) as f32);
    // PICK=x,y (image pixel, y down) prints the texture drawn there.
    if let Ok(p) = std::env::var("PICK") {
        for xy in p.split(';') {
            let v: Vec<usize> = xy.split(',').map(|s| s.parse().unwrap()).collect();
            eprintln!("pick {xy}: {}", texid[v[1] * w + v[0]]);
        }
    }
    let mut buf = format!("P6\n{w} {h}\n255\n").into_bytes();
    for c in color {
        buf.extend_from_slice(&c);
    }
    std::fs::write(out, buf).unwrap();
}
