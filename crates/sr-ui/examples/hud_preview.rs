// SPDX-License-Identifier: Apache-2.0
//! CPU preview of the HUD: lays it out with the game's textures and fonts
//! and rasterises the quads the way `sr-render/src/overlay.wgsl` does
//! (straight alpha, circle / pie masks), over a grey background.
//!
//!   cargo run -p sr-ui --example hud_preview -- <out.png> [w h] [x z yaw_deg]
//!
//! Reads `$SR1_PACKFILES`.

use sr_formats::vpp::PackSet;
use sr_ui::{FontAtlas, Hud, HudState, UiQuad};
use std::collections::HashMap;

struct Tex {
    w: usize,
    h: usize,
    rgba: Vec<u8>,
}

fn decode(packs: &PackSet, peg_name: &str, tex: &str) -> Option<Tex> {
    let peg = packs.read(peg_name).ok()?;
    let entries = sr_formats::peg::entries(&peg).ok()?;
    let e = entries.iter().find(|e| e.name.eq_ignore_ascii_case(tex))?;
    let t = sr_formats::peg::decode(&peg, e).ok()?;
    Some(Tex { w: t.width, h: t.height, rgba: t.rgba })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = args.first().ok_or("usage: hud_preview <out.png> [w h] [x z yaw]")?;
    let num = |i: usize, d: f32| args.get(i).and_then(|s| s.parse().ok()).unwrap_or(d);
    let (w, h) = (num(1, 1280.0) as usize, num(2, 720.0) as usize);
    let packs = PackSet::open_default()?;
    let mut hud = Hud::new();
    let mut textures: HashMap<String, Tex> = HashMap::new();
    for (peg, tex) in sr_ui::HUD_TEXTURES {
        if let Some(t) = decode(&packs, peg, tex) {
            textures.insert(tex.to_ascii_lowercase(), t);
            hud.add_texture(tex);
        }
    }
    let mut font = |name: &str| -> Option<FontAtlas> {
        let f = sr_font::Font::parse(&packs.read(name).ok()?).ok()?;
        let t = decode(&packs, &f.peg_entry_name(), &f.bitmap_name)?;
        let atlas = FontAtlas::new(f, t.w as u32, t.h as u32);
        hud.add_texture(&atlas.texture);
        textures.insert(atlas.texture.to_ascii_lowercase(), t);
        Some(atlas)
    };
    let (fd, fb, fo) = (font(sr_ui::FONT_DEBUG), font(sr_ui::FONT_BIG), font(sr_ui::FONT_BIG_OUTLINE));
    hud.font_debug = fd;
    hud.font_big = fb;
    hud.font_big_outline = fo;
    // Default: the church start (engine space) looking north-east.
    let state = HudState {
        fps: 60.0,
        position: [num(3, 697.5), 70.0, num(4, 609.9)],
        yaw_deg: num(5, 30.0),
        chunk: Some("sr_chunk02".into()),
        mode: "WALK".into(),
        health: 0.7,
        cash: 1250,
        hour: 14.25,
        ..Default::default() // hud16
    };
    let quads = hud.build(&state, w as u32, h as u32);
    let mut img: Vec<[f32; 3]> = (0..w * h).map(|i| if (i % w / 32 + i / w / 32) % 2 == 0 { [0.35; 3] } else { [0.45; 3] }).collect();
    for q in &quads {
        draw(&mut img, w, h, q, q.texture.as_deref().and_then(|n| textures.get(&n.to_ascii_lowercase())));
    }
    let bytes: Vec<u8> = img.iter().flat_map(|c| [c[0], c[1], c[2], 1.0]).map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8).collect();
    let file = std::io::BufWriter::new(std::fs::File::create(out)?);
    let mut enc = png::Encoder::new(file, w as u32, h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&bytes)?;
    println!("{} quads, {} textures -> {out}", quads.len(), textures.len());
    Ok(())
}

/// Rasterise one quad (a parallelogram): invert the corner frame per pixel.
fn draw(img: &mut [[f32; 3]], w: usize, h: usize, q: &UiQuad, tex: Option<&Tex>) {
    let v = q.vertices();
    let (o, ex, ey) = (v[0].pos, sub(v[1].pos, v[0].pos), sub(v[3].pos, v[0].pos));
    let det = ex[0] * ey[1] - ex[1] * ey[0];
    if det.abs() < 1e-6 {
        return;
    }
    let xs = v.iter().map(|v| v.pos[0]);
    let ys = v.iter().map(|v| v.pos[1]);
    let x0 = xs.clone().fold(f32::MAX, f32::min).max(0.0) as usize;
    let x1 = (xs.fold(f32::MIN, f32::max).ceil() as usize).min(w);
    let y0 = ys.clone().fold(f32::MAX, f32::min).max(0.0) as usize;
    let y1 = (ys.fold(f32::MIN, f32::max).ceil() as usize).min(h);
    let mask = v[0].mask;
    for py in y0..y1 {
        for px in x0..x1 {
            let d = [px as f32 + 0.5 - o[0], py as f32 + 0.5 - o[1]];
            let a = (d[0] * ey[1] - d[1] * ey[0]) / det;
            let b = (ex[0] * d[1] - ex[1] * d[0]) / det;
            if !(0.0..=1.0).contains(&a) || !(0.0..=1.0).contains(&b) {
                continue;
            }
            let lerp = |i: usize| v[0].uv[i] * (1.0 - a) * (1.0 - b) + v[1].uv[i] * a * (1.0 - b) + v[2].uv[i] * a * b + v[3].uv[i] * (1.0 - a) * b;
            let (u, t) = (lerp(0), lerp(1));
            let mut c = q.colour;
            if let Some(t2) = tex {
                let sx = ((u.clamp(0.0, 1.0) * t2.w as f32) as usize).min(t2.w - 1);
                let sy = ((t.clamp(0.0, 1.0) * t2.h as f32) as usize).min(t2.h - 1);
                let s = &t2.rgba[(sy * t2.w + sx) * 4..][..4];
                for k in 0..4 {
                    c[k] *= s[k] as f32 / 255.0;
                }
            }
            let (lx, ly) = (a * 2.0 - 1.0, b * 2.0 - 1.0);
            if mask[0] == 1.0 && lx * lx + ly * ly > 1.0 {
                continue;
            }
            if mask[0] == 2.0 {
                let ang = lx.atan2(-ly).rem_euclid(std::f32::consts::TAU);
                let tau = std::f32::consts::TAU;
                if !((ang >= mask[1] && ang <= mask[2]) || (ang + tau >= mask[1] && ang + tau <= mask[2])) {
                    continue;
                }
            }
            let p = &mut img[py * w + px];
            for k in 0..3 {
                p[k] = p[k] * (1.0 - c[3]) + c[k] * c[3];
            }
        }
    }
}

fn sub(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] - b[0], a[1] - b[1]]
}
