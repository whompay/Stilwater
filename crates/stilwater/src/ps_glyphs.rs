// SPDX-License-Identifier: Apache-2.0
//! pspad179: PlayStation button glyphs, drawn by code (the retail sheets only hold 360 buttons).
//!
//! One 1024x256 atlas of 128 px cells is rasterised at boot from signed distance functions and
//! uploaded next to the retail sheets. Letters (L1, R2, ...) are not in the atlas: `input_device`
//! writes them with the UI font on top of the blank cap.

use crate::input_device::PadBtn;
use std::sync::atomic::AtomicBool;

pub const TEXTURE: &str = "pspad179_glyphs.tga";
pub const CELL: f32 = 128.0;
pub const SIZE: (u32, u32) = (1024, 256);

/// True once the atlas is on the GPU.
pub static READY: AtomicBool = AtomicBool::new(false);

const ORDER: [PadBtn; 13] = [
    PadBtn::A, PadBtn::B, PadBtn::X, PadBtn::Y, PadBtn::LB, PadBtn::RB, PadBtn::LT, PadBtn::RT,
    PadBtn::LS, PadBtn::RS, PadBtn::Start, PadBtn::Back, PadBtn::DPad,
];

/// Atlas rect [x, y, w, h] and drawn height relative to a face button (same scale as the 360 set).
pub fn cell(b: PadBtn) -> ([f32; 4], f32) {
    let i = ORDER.iter().position(|o| *o == b).unwrap_or(0);
    let (x, y) = ((i % 8) as f32 * CELL, (i / 8) as f32 * CELL);
    let (hw, hh) = half(b);
    // 2 px of clear border around the art
    let r = [x + 64.0 - hw - 2.0, y + 64.0 - hh - 2.0, 2.0 * hw + 4.0, 2.0 * hh + 4.0];
    let k = match b {
        PadBtn::LS | PadBtn::RS => 1.3,
        PadBtn::LB | PadBtn::RB | PadBtn::Start | PadBtn::Back => 0.95,
        PadBtn::LT | PadBtn::RT | PadBtn::DPad => 1.15,
        _ => 1.0,
    };
    (r, k)
}

/// The letters on the cap ("" = the atlas already shows the symbol).
pub fn letters(b: PadBtn) -> &'static str {
    match b {
        PadBtn::LB => "L1",
        PadBtn::RB => "R1",
        PadBtn::LT => "L2",
        PadBtn::RT => "R2",
        PadBtn::LS => "L",
        PadBtn::RS => "R",
        _ => "",
    }
}

pub fn name(b: PadBtn) -> &'static str {
    match b {
        PadBtn::A => "CROSS",
        PadBtn::B => "CIRCLE",
        PadBtn::X => "SQUARE",
        PadBtn::Y => "TRIANGLE",
        PadBtn::LB => "L1",
        PadBtn::RB => "R1",
        PadBtn::LT => "L2",
        PadBtn::RT => "R2",
        PadBtn::LS => "L3",
        PadBtn::RS => "R3",
        PadBtn::Start => "OPTIONS",
        PadBtn::Back => "SHARE",
        PadBtn::DPad => "D-PAD",
    }
}

/// Half extents of the art in a cell.
fn half(b: PadBtn) -> (f32, f32) {
    match b {
        PadBtn::LB | PadBtn::RB => (58.0, 40.0),
        PadBtn::LT | PadBtn::RT => (56.0, 48.0),
        PadBtn::Start | PadBtn::Back => (56.0, 42.0),
        _ => (56.0, 56.0),
    }
}

// --- signed distances (px, < 0 inside), origin = cell centre, y down ---

fn len(x: f32, y: f32) -> f32 {
    (x * x + y * y).sqrt()
}

/// Rounded box with one radius for the top and one for the bottom corners.
fn rbox(x: f32, y: f32, hw: f32, hh: f32, top: f32, bottom: f32) -> f32 {
    let r = if y < 0.0 { top } else { bottom };
    let (qx, qy) = (x.abs() - hw + r, y.abs() - hh + r);
    len(qx.max(0.0), qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

/// Line a-b with round ends, `w` = half width.
fn seg(x: f32, y: f32, a: (f32, f32), b: (f32, f32), w: f32) -> f32 {
    let (px, py, bx, by) = (x - a.0, y - a.1, b.0 - a.0, b.1 - a.1);
    let t = ((px * bx + py * by) / (bx * bx + by * by)).clamp(0.0, 1.0);
    len(px - bx * t, py - by * t) - w
}

/// Outline of the cap.
fn body(b: PadBtn, x: f32, y: f32) -> f32 {
    let (hw, hh) = half(b);
    match b {
        // shoulder: flat bar, round on top; trigger: taller, much rounder on top
        PadBtn::LB | PadBtn::RB => rbox(x, y, hw, hh, 26.0, 14.0),
        PadBtn::LT | PadBtn::RT => rbox(x, y, hw, hh, 46.0, 14.0),
        PadBtn::Start | PadBtn::Back => rbox(x, y, hw, hh, 24.0, 24.0),
        PadBtn::DPad => {
            // four separate arrow pads: a rounded box whose inner end is a point towards the centre
            let (u, v) = if x.abs() > y.abs() { (x.abs(), y) } else { (y.abs(), x) };
            let pad = rbox(u - 34.0, v, 22.0, 18.0, 7.0, 7.0);
            pad.max((v.abs() - (u - 7.0)) * std::f32::consts::FRAC_1_SQRT_2)
        }
        _ => len(x, y) - hw,
    }
}

const PINK: [f32; 3] = [240.0, 132.0, 205.0];
const BLUE: [f32; 3] = [128.0, 176.0, 240.0];
const RED: [f32; 3] = [245.0, 96.0, 92.0];
const GREEN: [f32; 3] = [72.0, 214.0, 168.0];
const WHITE: [f32; 3] = [236.0, 236.0, 236.0];

/// Symbol on the cap: (distance, colour).
fn symbol(b: PadBtn, x: f32, y: f32) -> (f32, [f32; 3]) {
    let w = 5.0; // half stroke
    match b {
        PadBtn::A => {
            let d = 23.0;
            (seg(x, y, (-d, -d), (d, d), w).min(seg(x, y, (-d, d), (d, -d), w)), BLUE)
        }
        PadBtn::B => ((len(x, y) - 27.0).abs() - w, RED),
        PadBtn::X => (rbox(x, y, 24.0, 24.0, 2.0, 2.0).abs() - w, PINK),
        PadBtn::Y => {
            let (t, l, r) = ((0.0, -31.0), (-28.0, 17.0), (28.0, 17.0));
            (seg(x, y, t, l, w).min(seg(x, y, l, r, w)).min(seg(x, y, r, t, w)), GREEN)
        }
        // Options: three lines
        PadBtn::Start => ([-15.0, 0.0, 15.0].iter().map(|o| seg(x, y, (-24.0, *o), (24.0, *o), 3.6)).fold(f32::MAX, f32::min), WHITE),
        // Share / Create: three rays
        PadBtn::Back => {
            let rays = [((0.0, -2.0), (0.0, -20.0)), ((-13.0, 4.0), (-25.0, -10.0)), ((13.0, 4.0), (25.0, -10.0))];
            (rays.iter().map(|(a, c)| seg(x, y + -6.0, *a, *c, 4.2)).fold(f32::MAX, f32::min), WHITE)
        }
        _ => (f32::MAX, WHITE),
    }
}

/// Colour of one sample point (straight alpha 0 / 1; the caller supersamples).
fn sample(b: PadBtn, x: f32, y: f32) -> Option<[f32; 3]> {
    let d = body(b, x, y);
    if d > 0.0 {
        return None;
    }
    let (_, hh) = half(b);
    let v = ((y + hh) / (2.0 * hh)).clamp(0.0, 1.0); // 0 top .. 1 bottom
    if b == PadBtn::DPad {
        let g = 206.0 - 46.0 * v;
        return Some(if d > -3.5 { [12.0, 12.0, 14.0] } else { [g, g, g * 0.985] });
    }
    if d > -2.5 {
        return Some([10.0, 10.0, 12.0]); // dark edge, for light backgrounds
    }
    if d > -8.0 {
        let g = 168.0 - 58.0 * v;
        return Some([g, g, g * 1.02]); // metal ring, for the dark menu bands
    }
    let (s, c) = symbol(b, x, y);
    if s <= 0.0 {
        return Some(c);
    }
    if matches!(b, PadBtn::LS | PadBtn::RS) && (len(x, y) - 38.0).abs() < 1.8 {
        return Some([92.0, 93.0, 98.0]); // rim of the stick's thumb dish
    }
    let g = 50.0 - 22.0 * v;
    Some([g, g, g * 1.08])
}

/// The atlas as straight-alpha RGBA.
pub fn rgba() -> Vec<u8> {
    const SS: usize = 4;
    let (w, h) = (SIZE.0 as usize, SIZE.1 as usize);
    let cell = CELL as usize;
    let mut out = vec![0u8; w * h * 4];
    for (i, b) in ORDER.iter().enumerate() {
        let (ox, oy) = ((i % 8) * cell, (i / 8) * cell);
        for py in 0..cell {
            for px in 0..cell {
                let (mut acc, mut n) = ([0.0f32; 3], 0.0f32);
                for s in 0..SS * SS {
                    let x = px as f32 + ((s % SS) as f32 + 0.5) / SS as f32 - CELL * 0.5;
                    let y = py as f32 + ((s / SS) as f32 + 0.5) / SS as f32 - CELL * 0.5;
                    if let Some(c) = sample(*b, x, y) {
                        for k in 0..3 {
                            acc[k] += c[k];
                        }
                        n += 1.0;
                    }
                }
                if n > 0.0 {
                    let o = ((oy + py) * w + ox + px) * 4;
                    for k in 0..3 {
                        out[o + k] = (acc[k] / n).round().clamp(0.0, 255.0) as u8;
                    }
                    out[o + 3] = (n / (SS * SS) as f32 * 255.0).round() as u8;
                }
            }
        }
    }
    out
}

/// Rasterise and upload the atlas (boot, with the retail UI sheets).
pub fn upload(renderer: &mut sr_render::Renderer) {
    renderer.upload_overlay_texture(&sr_render::texture::TextureData::from_rgba(TEXTURE, SIZE.0, SIZE.1, rgba()));
    READY.store(true, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pspad179_atlas_cells() {
        let px = rgba();
        assert_eq!(px.len(), (SIZE.0 * SIZE.1 * 4) as usize);
        let alpha = |x: usize, y: usize| px[(y * SIZE.0 as usize + x) * 4 + 3];
        for b in ORDER {
            let (r, _) = cell(b);
            let (x0, y0, x1, y1) = (r[0] as usize, r[1] as usize, (r[0] + r[2]) as usize, (r[1] + r[3]) as usize);
            // all of the art is inside its rect, and there is art
            let (cx, cy) = (x0 / 128 * 128, y0 / 128 * 128);
            let mut n = 0;
            for y in cy..cy + 128 {
                for x in cx..cx + 128 {
                    if alpha(x, y) > 0 {
                        n += 1;
                        assert!(x >= x0 && x < x1 && y >= y0 && y < y1, "{b:?} pixel {x},{y} outside {r:?}");
                    }
                }
            }
            assert!(n > 2000, "{b:?}: {n} px");
        }
        // STILWATER_PSGLYPH_DUMP=<file.png>: look at the art
        if let Ok(p) = std::env::var("STILWATER_PSGLYPH_DUMP") {
            sr_render::save_png(std::path::Path::new(&p), SIZE.0, SIZE.1, &px).unwrap();
        }
    }
}
