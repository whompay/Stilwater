// SPDX-License-Identifier: Apache-2.0
//! Top-down height maps of chunk collision vs render geometry, side by side:
//! left = collision (MOPP) heights, middle = render heights (`merged_all`),
//! right = difference (grey = same, red = render higher, e.g. foliage/glass/
//! awnings without collision, blue = collision only).
//!
//! `cargo run --release -p sr-collision --example coll_heightmap -- out.png PIXELS chunk [chunk...]`
//! (chunk names without extension, read from `$SR1_PACKFILES`).

fn raster(tris: &mut dyn Iterator<Item = [[f32; 3]; 3]>, mn: [f32; 3], scale: f32, n: usize) -> Vec<f32> {
    let mut h = vec![f32::NEG_INFINITY; n * n];
    for [a, b, c] in tris {
        let p = |v: [f32; 3]| ((v[0] - mn[0]) * scale, (v[2] - mn[2]) * scale, v[1]);
        let (a, b, c) = (p(a), p(b), p(c));
        let x0 = a.0.min(b.0).min(c.0).floor().max(0.0) as usize;
        let x1 = (a.0.max(b.0).max(c.0).ceil() as isize).min(n as isize - 1);
        let y0 = a.1.min(b.1).min(c.1).floor().max(0.0) as usize;
        let y1 = (a.1.max(b.1).max(c.1).ceil() as isize).min(n as isize - 1);
        let area = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
        if area.abs() < 1e-9 || x1 < 0 || y1 < 0 {
            continue;
        }
        for y in y0..=y1 as usize {
            for x in x0..=x1 as usize {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let w0 = ((b.0 - px) * (c.1 - py) - (b.1 - py) * (c.0 - px)) / area;
                let w1 = ((c.0 - px) * (a.1 - py) - (c.1 - py) * (a.0 - px)) / area;
                let w2 = 1.0 - w0 - w1;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let z = w0 * a.2 + w1 * b.2 + w2 * c.2;
                let o = &mut h[y * n + x];
                *o = o.max(z);
            }
        }
    }
    h
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 4 {
        eprintln!("usage: coll_heightmap out.png PIXELS chunk [chunk...]");
        std::process::exit(2);
    }
    let n: usize = args[2].parse().expect("pixels");
    let packs = sr_formats::vpp::PackSet::open_default().expect("packfiles");
    let mut coll = Vec::new();
    let mut rend = Vec::new();
    for name in &args[3..] {
        let data = packs.read(&format!("{name}.bbchunk_xbox2")).expect("chunk");
        let (cm, rep) = sr_collision::extract(&data).expect("collision");
        println!("{name}: {} collision tris, {rep:?}", cm.triangle_count());
        for t in 0..cm.triangle_count() {
            coll.push(cm.triangle(t));
        }
        let all = sr_chunk::parse(&data).expect("chunk").merged_all();
        for t in all.indices.chunks_exact(3) {
            rend.push([0, 1, 2].map(|k| all.positions[t[k] as usize]));
        }
    }
    let mut mn = [f32::MAX; 3];
    let mut mx = [f32::MIN; 3];
    for v in coll.iter().flatten() {
        for k in 0..3 {
            mn[k] = mn[k].min(v[k]);
            mx[k] = mx[k].max(v[k]);
        }
    }
    let scale = n as f32 / (mx[0] - mn[0]).max(mx[2] - mn[2]);
    let hc = raster(&mut coll.iter().copied(), mn, scale, n);
    let hr = raster(&mut rend.iter().copied(), mn, scale, n);
    // Height colour: low = dark, high = bright, over the 2nd..98th percentile.
    let mut hs: Vec<f32> = hc.iter().copied().filter(|v| v.is_finite()).collect();
    hs.sort_by(f32::total_cmp);
    let lo = hs.get(hs.len() / 50).copied().unwrap_or(0.0);
    let hi = hs.get(hs.len() * 49 / 50).copied().unwrap_or(1.0);
    let shade = |v: f32| -> [u8; 3] {
        if !v.is_finite() {
            return [0, 0, 40];
        }
        let t = ((v - lo) / (hi - lo).max(1e-3)).clamp(0.0, 1.0);
        let g = (40.0 + 215.0 * t) as u8;
        [g, g, g]
    };
    let w = 3 * n;
    let mut img = vec![0u8; w * n * 3];
    let (mut same, mut higher, mut only_c) = (0usize, 0usize, 0usize);
    for y in 0..n {
        for x in 0..n {
            let i = y * n + x;
            let d = match (hc[i].is_finite(), hr[i].is_finite()) {
                (true, true) if (hr[i] - hc[i]).abs() < 0.1 => {
                    same += 1;
                    [128, 128, 128]
                }
                (true, true) if hr[i] > hc[i] => {
                    higher += 1;
                    [230, 40, 40]
                }
                (true, _) => {
                    only_c += 1;
                    [40, 80, 255]
                }
                (false, true) => [90, 20, 20],
                _ => [0, 0, 0],
            };
            for (panel, c) in [shade(hc[i]), shade(hr[i]), d].into_iter().enumerate() {
                let o = (y * w + panel * n + x) * 3;
                img[o..o + 3].copy_from_slice(&c);
            }
        }
    }
    println!(
        "pixels with collision: same height {same}, render higher {higher}, collision above render/only {only_c}; \
         extent x {:.0}..{:.0} z {:.0}..{:.0} y {:.0}..{:.0}",
        mn[0], mx[0], mn[2], mx[2], mn[1], mx[1]
    );
    let f = std::fs::File::create(&args[1]).expect("create");
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), w as u32, n as u32);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().expect("png").write_image_data(&img).expect("png");
}
