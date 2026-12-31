// SPDX-License-Identifier: Apache-2.0
//! Calibration aid for the minimap projection: rasterise the render geometry
//! of every exterior city chunk top-down (engine X right, engine Z down) and
//! print its engine-space extent.
//!
//!   cargo run -p sr-ui --example map_calib -- <out.png> [size]
//!
//! Optional: `--overlay <map.png>` blends the footprint over a decoded copy of
//! `mapsaintsrow.tga` using [`sr_ui::MapProjection::default`], so the fit can
//! be checked by eye; `--proj <u_per_x> <u_off> <v_per_z> <v_off>` tries other
//! constants.

use sr_formats::vpp::PackSet;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = args.first().ok_or("usage: map_calib <out.png> [size]")?;
    let size: usize = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(1024);
    let packs = PackSet::open_default()?;
    let city = sr_world::parse_city(&packs.read("sr_city.bbcity_xbox2")?)?;
    println!("city rect (game): x {}..{} z {}..{}", city.min.x, city.max.x, city.min.z, city.max.z);
    let mut points: Vec<[f32; 2]> = Vec::new();
    for c in city.exterior_chunks() {
        let Ok(d) = packs.read(&format!("{}.bbchunk_xbox2", c.name.to_ascii_lowercase())) else {
            println!("{}: missing", c.name);
            continue;
        };
        let Ok(chunk) = sr_chunk::parse(&d) else {
            println!("{}: parse error", c.name);
            continue;
        };
        let m = chunk.merged();
        points.extend(m.positions.iter().map(|p| [p[0], p[2]]));
    }
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for p in &points {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    println!("engine geometry extent: x {:.0}..{:.0} z {:.0}..{:.0} ({} vertices)", lo[0], hi[0], lo[1], hi[1], points.len());
    let mut img = vec![0u8; size * size * 4];
    let overlay = args.iter().position(|a| a == "--overlay").and_then(|i| args.get(i + 1));
    let mut proj = sr_ui::MapProjection::default();
    if let Some(i) = args.iter().position(|a| a == "--proj") {
        let v: Vec<f32> = args[i + 1..].iter().take(4).filter_map(|s| s.parse().ok()).collect();
        if v.len() == 4 {
            proj = sr_ui::MapProjection { u_per_x: v[0], u_off: v[1], v_per_z: v[2], v_off: v[3] };
        }
    }
    if let Some(path) = overlay {
        let dec = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path)?));
        let mut r = dec.read_info()?;
        let mut buf = vec![0; r.output_buffer_size().ok_or("png size")?];
        let info = r.next_frame(&mut buf)?;
        let (w, h) = (info.width as usize, info.height as usize);
        for y in 0..size {
            for x in 0..size {
                let s = ((y * h / size) * w + x * w / size) * 4;
                img[(y * size + x) * 4..][..4].copy_from_slice(&[buf[s] / 2, buf[s + 1] / 2, buf[s + 2] / 2, 255]);
            }
        }
        for p in &points {
            let uv = proj.uv(p[0], p[1]);
            let (x, y) = ((uv[0] * size as f32) as usize, (uv[1] * size as f32) as usize);
            if x < size && y < size {
                let o = (y * size + x) * 4;
                img[o] = img[o].saturating_add(40);
            }
        }
    } else {
        let span = (hi[0] - lo[0]).max(hi[1] - lo[1]);
        for p in &points {
            let x = ((p[0] - lo[0]) / span * (size - 1) as f32) as usize;
            let y = ((p[1] - lo[1]) / span * (size - 1) as f32) as usize;
            let o = (y * size + x) * 4;
            img[o] = img[o].saturating_add(30);
            img[o + 1] = img[o + 1].saturating_add(30);
            img[o + 2] = img[o + 2].saturating_add(30);
            img[o + 3] = 255;
        }
    }
    let file = std::io::BufWriter::new(std::fs::File::create(out)?);
    let mut enc = png::Encoder::new(file, size as u32, size as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&img)?;
    Ok(())
}
