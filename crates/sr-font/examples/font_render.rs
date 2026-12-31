// SPDX-License-Identifier: Apache-2.0
//! Render a line of text with a retail VF3 font into a PNG.
//!
//!   cargo run -p sr-font --example font_render -- <font.vf3_xbox2> <out.png> [text]
//!
//! Reads the font and its atlas PEG from `$SR1_PACKFILES`.  The output has the
//! text on top and the atlas below it with every glyph rectangle outlined.

use sr_font::Font;
use sr_formats::vpp::PackSet;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let font_name = args.first().map_or("px_giant.vf3_xbox2", |s| s);
    let out = args.get(1).map_or("font.png", |s| s);
    let text = args.get(2).map_or("Saints Row: Stilwater $1,250 AVAWAY P.", |s| s);
    let packs = PackSet::open_default()?;
    let font = Font::parse(&packs.read(font_name)?)?;
    let peg = packs.read(&font.peg_entry_name())?;
    let entries = sr_formats::peg::entries(&peg)?;
    let entry = entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(&font.bitmap_name))
        .ok_or("atlas missing")?;
    let tex = sr_formats::peg::decode(&peg, entry)?;
    let (aw, ah) = (tex.width, tex.height);
    let scale = 2.0;
    let quads = font.layout(text, 8.0, 8.0, scale);
    let text_w = (font.measure(text) * scale) as usize + 16;
    let text_h = (font.height() as f32 * scale) as usize + 16;
    let w = text_w.max(aw);
    let h = text_h + ah;
    let mut img = vec![40u8; w * h * 4];
    let blend = |img: &mut Vec<u8>, x: usize, y: usize, rgba: &[u8]| {
        if x >= w || y >= h {
            return;
        }
        let o = (y * w + x) * 4;
        let a = rgba[3] as u32;
        for c in 0..3 {
            img[o + c] = ((rgba[c] as u32 * a + img[o + c] as u32 * (255 - a)) / 255) as u8;
        }
        img[o + 3] = 255;
    };
    for q in &quads {
        for py in 0..q.h as usize {
            for px in 0..q.w as usize {
                let sx = q.atlas_x as usize + (px as f32 / scale) as usize;
                let sy = q.atlas_y as usize + (py as f32 / scale) as usize;
                if sx < aw && sy < ah {
                    let s = (sy * aw + sx) * 4;
                    blend(&mut img, q.x as usize + px, q.y as usize + py, &tex.rgba[s..s + 4]);
                }
            }
        }
    }
    for y in 0..ah {
        for x in 0..aw {
            let s = (y * aw + x) * 4;
            blend(&mut img, x, text_h + y, &tex.rgba[s..s + 4]);
        }
    }
    let height = font.height() as usize;
    for g in font.glyphs.iter().filter(|g| g.width > 0) {
        let (gx, gy, gw) = (g.u as usize, g.v as usize, g.width as usize);
        for x in gx..gx + gw {
            blend(&mut img, x, text_h + gy, &[255, 0, 0, 160]);
            blend(&mut img, x, text_h + gy + height - 1, &[255, 0, 0, 160]);
        }
        for y in gy..gy + height {
            blend(&mut img, gx, text_h + y, &[0, 255, 0, 160]);
        }
    }
    let file = std::io::BufWriter::new(std::fs::File::create(out)?);
    let mut enc = png::Encoder::new(file, w as u32, h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&img)?;
    println!("{font_name}: {} glyphs, height {}, atlas {}x{} -> {out}", font.glyphs.len(), font.height(), aw, ah);
    Ok(())
}
