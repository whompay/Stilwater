// SPDX-License-Identifier: Apache-2.0
//! Renders a posed, textured character to PNG on the CPU.
//! `cargo run -p sr-character --example char_render -- <preset> <out_dir> [clip]`
//! Writes `<out_dir>/<preset>_pose.png` (front 3/4 view: bind, idle, walk, run)
//! and `<out_dir>/<preset>_walk.png` (4-frame walk contact sheet).

use glam::{Mat4, Vec3};
use sr_character::raster::{Canvas, view_proj};
use sr_character::{Assets, Character, Locomotion};
use std::path::Path;

fn save(c: &Canvas, path: &Path) {
    let file = std::fs::File::create(path).expect("create png");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), c.width as u32, c.height as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().and_then(|mut w| w.write_image_data(&c.rgba)).expect("write png");
    println!("wrote {}", path.display());
}

fn frame(ch: &Character, palette: &[Mat4], tex: &std::collections::HashMap<String, std::sync::Arc<sr_formats::peg::DecodedTexture>>, eye: Vec3, w: usize, h: usize) -> Canvas {
    let mut c = Canvas::new(w, h, [60, 66, 78, 255]);
    let vp = view_proj(eye, Vec3::new(0.0, 0.9, 0.0), 40.0, w as f32 / h as f32);
    c.draw_ground(vp, 1.5);
    c.draw_character(ch, palette, Mat4::IDENTITY, vp, tex);
    c
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let preset = args.get(1).map(String::as_str).unwrap_or("player");
    let out = Path::new(args.get(2).map(String::as_str).unwrap_or("."));
    let _ = std::fs::create_dir_all(out);
    let assets = Assets::open_default().expect("packfiles");
    let mut ch = Character::assemble(&assets, preset).expect("assemble");
    // CHAR_ONLY=<substring>: keep only matching parts (debugging).
    if let Ok(only) = std::env::var("CHAR_ONLY") {
        ch.parts.retain(|p| p.mesh.contains(only.as_str()));
    }
    let tex = ch.load_textures(&assets);
    println!("{}: rig {} ({} bones), anim set {}", ch.name, ch.rig_name, ch.rig.bones.len(), ch.anim_set);
    for p in &ch.parts {
        println!("  {} : {} verts, {} tris, {} draws, {} bones remapped, {} unmatched", p.mesh, p.vertices.len(), p.indices.len() / 3, p.draws.len(), p.remapped_bones, p.unmatched_bones);
        for d in &p.draws {
            let m = &p.materials[d.material];
            let ok = |n: &Option<String>| n.as_ref().map(|n| if tex.contains_key(&n.to_ascii_lowercase()) { n.clone() } else { format!("{n} (MISSING)") });
            println!("     mat {:2} {:08x} {:?} {:?} tint {:?} tris {}", d.material, m.id, m.kind, ok(&m.diffuse), m.tint, d.count / 3);
        }
    }
    let (lo, hi) = ch.bounds();
    println!("bounds {lo:?} .. {hi:?}");
    let file_stem = preset.replace(['#', '/'], "_").to_ascii_lowercase();
    let eye = Vec3::new(1.5, 1.4, 2.8);
    let (w, h) = (360, 540);
    let mut sheet = Canvas::new(w * 4, h, [0, 0, 0, 255]);
    let mut clips: Vec<(String, Option<sr_anim::Anim>)> = vec![("bind".into(), None)];
    if let Some(c) = args.get(3) {
        clips.push((c.clone(), Some(assets.anim(c).expect("clip"))));
    }
    for st in [Locomotion::Idle, Locomotion::Walk, Locomotion::Run] {
        if clips.len() >= 4 {
            break;
        }
        match assets.locomotion_clip(&ch.anim_set, st) {
            Ok((n, a)) => clips.push((n, Some(a))),
            Err(e) => println!("{e}"),
        }
    }
    for (i, (name, clip)) in clips.iter().enumerate() {
        let palette = match clip {
            Some(a) => ch.pose(a, a.duration() * 0.25),
            None => ch.bind_palette(),
        };
        println!("panel {i}: {name}");
        sheet.blit(&frame(&ch, &palette, &tex, eye, w, h), i * w, 0);
    }
    save(&sheet, &out.join(format!("{file_stem}_pose.png")));
    let (walk_name, walk) = assets.locomotion_clip(&ch.anim_set, Locomotion::Walk).expect("walk clip");
    let mut sheet = Canvas::new(w * 4, h, [0, 0, 0, 255]);
    let side = Vec3::new(3.0, 1.2, 0.6);
    for i in 0..4 {
        let t = walk.duration() * i as f32 / 4.0;
        sheet.blit(&frame(&ch, &ch.pose(&walk, t), &tex, side, w, h), i * w, 0);
    }
    println!("walk sheet: {walk_name} ({:.2} s)", walk.duration());
    save(&sheet, &out.join(format!("{file_stem}_walk.png")));
}
