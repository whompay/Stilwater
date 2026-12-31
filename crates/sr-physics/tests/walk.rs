// SPDX-License-Identifier: Apache-2.0
//! Headless walking test on real city collision (`SR1_PACKFILES`; skips when
//! unset): load sr_chunk01 + sr_chunk02 collision, drop the character on a
//! street, walk for 10 s (straight, turning, running, jumping) and check it
//! stays on the ground and never falls through.

use glam::Vec3;
use sr_physics::{Character, CharacterConfig, MoveInput, PhysicsWorld};
use std::time::Instant;

fn load(world: &mut PhysicsWorld, names: &[&str]) -> bool {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else { return false };
    let packs = sr_formats::vpp::PackSet::open_dir(dir).expect("packfiles");
    for n in names {
        let data = packs.read(&format!("{n}.bbchunk_xbox2")).expect("chunk");
        let t = Instant::now();
        let (cm, _) = sr_collision::extract(&data).expect("collision");
        let t1 = t.elapsed();
        let tris = world.add_static_mesh(n, &cm.vertices, &cm.triangles).expect("trimesh");
        println!("{n}: {tris} triangles, decode {:?}, build {:?}", t1, t.elapsed() - t1);
    }
    world.sync();
    true
}

/// A walkable street point: the ray from high above lands on a flat, open
/// surface; the median height of such points around `around` is used.
fn find_street(world: &PhysicsWorld, around: Vec3) -> Option<Vec3> {
    let mut found: Vec<Vec3> = Vec::new();
    for i in 0..400 {
        let a = i as f32 * 2.399;
        let r = 2.0 * (i as f32).sqrt();
        let p = around + Vec3::new(a.cos() * r, 0.0, a.sin() * r);
        let Some(h) = world.raycast(Vec3::new(p.x, 300.0, p.z), Vec3::NEG_Y, 600.0) else { continue };
        if h.normal.y < 0.98 {
            continue;
        }
        // Clear space above (not under a bridge/roof) and flat surroundings.
        let flat = [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z].iter().all(|d| {
            world
                .raycast(Vec3::new(h.point.x + d.x * 3.0, 300.0, h.point.z + d.z * 3.0), Vec3::NEG_Y, 600.0)
                .is_some_and(|g| (g.point.y - h.point.y).abs() < 0.3)
        });
        if flat {
            found.push(h.point);
        }
    }
    found.sort_by(|a, b| a.y.total_cmp(&b.y));
    println!("{} flat points, heights {:?}", found.len(), found.iter().step_by(found.len() / 8 + 1).map(|p| p.y).collect::<Vec<_>>());
    found.get(found.len() / 2).copied()
}

#[test]
fn walk_on_city_streets() {
    let mut world = PhysicsWorld::new();
    if !load(&mut world, &["sr_chunk01", "sr_chunk02"]) {
        println!("SR1_PACKFILES not set; skipping");
        return;
    }
    // sr_chunk01 viewer start (docs/HANDOFF.md) and the middle of sr_chunk02.
    for around in [Vec3::new(1185.0, 0.0, -132.0), Vec3::new(800.0, 0.0, 150.0)] {
        let street = find_street(&world, around).expect("street point");
        println!("start on street at {street:?}");
        let mut ch = Character::new(street + Vec3::Y * 0.5, CharacterConfig::default());
        let dt = 1.0 / 60.0;
        let mut travelled = 0.0;
        let mut airborne_frames = 0;
        let mut jumps = 0;
        let mut last = ch.position;
        let mut min_y = f32::MAX;
        let mut max_gap: f32 = 0.0;
        for f in 0..600 {
            let t = f as f32 * dt;
            // Walk a slow curve, run in the middle, jump twice.
            let yaw = t * 0.6;
            let input = MoveInput {
                direction: Vec3::new(yaw.sin(), 0.0, -yaw.cos()),
                run: (3.0..7.0).contains(&t),
                jump: f == 240 || f == 420,
            };
            if input.jump && ch.grounded {
                jumps += 1;
            }
            ch.update(&world, &input, dt);
            travelled += (ch.position - last).length();
            last = ch.position;
            min_y = min_y.min(ch.position.y);
            if !ch.grounded {
                airborne_frames += 1;
            }
            // Ground must always be right under the feet (never fall through).
            let g = world.raycast(ch.center(), Vec3::NEG_Y, 200.0).expect("ground under the character");
            let gap = ch.position.y - g.point.y;
            assert!(gap > -0.05, "feet below the ground at frame {f}: {:?} ground {:?}", ch.position, g.point);
            if ch.grounded {
                max_gap = max_gap.max(gap);
            }
        }
        println!(
            "end {:?} grounded {} travelled {travelled:.1} m, min y {min_y:.2}, airborne {airborne_frames} frames, \
             jumps {jumps}, max grounded gap {max_gap:.3}",
            ch.position, ch.grounded
        );
        assert!(ch.grounded, "not on the ground after 10 s");
        assert!(min_y > street.y - 3.0, "fell from {} to {min_y}", street.y);
        assert!(travelled > 15.0, "barely moved: {travelled}");
        assert!(jumps >= 1 && airborne_frames > 20, "jump did not leave the ground");
        assert!(max_gap < 0.5, "hovering while grounded: {max_gap}");
    }
}

#[test]
fn flat_ground_and_step() {
    // Synthetic: a 40 m floor plus a 0.3 m step block and a 2 m wall.
    let mut world = PhysicsWorld::new();
    let quad = |v: &mut Vec<[f32; 3]>, t: &mut Vec<[u32; 3]>, a: [f32; 3], b: [f32; 3], c: [f32; 3], d: [f32; 3]| {
        let n = v.len() as u32;
        v.extend_from_slice(&[a, b, c, d]);
        t.push([n, n + 1, n + 2]);
        t.push([n, n + 2, n + 3]);
    };
    let (mut v, mut t) = (Vec::new(), Vec::new());
    quad(&mut v, &mut t, [-20.0, 0.0, -20.0], [-20.0, 0.0, 20.0], [20.0, 0.0, 20.0], [20.0, 0.0, -20.0]);
    // Step top at y = 0.3 for x in 2..20, with its riser at x = 2.
    quad(&mut v, &mut t, [2.0, 0.3, -20.0], [2.0, 0.3, 20.0], [20.0, 0.3, 20.0], [20.0, 0.3, -20.0]);
    quad(&mut v, &mut t, [2.0, 0.0, -20.0], [2.0, 0.0, 20.0], [2.0, 0.3, 20.0], [2.0, 0.3, -20.0]);
    world.add_static_mesh("test", &v, &t).unwrap();
    world.sync();
    let mut ch = Character::new(Vec3::new(-5.0, 1.0, 0.0), CharacterConfig::default());
    let input = MoveInput { direction: Vec3::X, run: false, jump: false };
    for _ in 0..300 {
        ch.update(&world, &input, 1.0 / 60.0);
    }
    println!("after 5 s: {:?} grounded {}", ch.position, ch.grounded);
    assert!(ch.grounded);
    assert!(ch.position.x > 3.0, "did not step up: {:?}", ch.position);
    assert!((ch.position.y - 0.3).abs() < 0.1, "not on the step: {:?}", ch.position);
    assert!(world.remove_static("test"));
    world.sync();
    assert!(world.raycast(Vec3::new(0.0, 5.0, 0.0), Vec3::NEG_Y, 10.0).is_none());
}
