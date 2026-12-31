// SPDX-License-Identifier: Apache-2.0
//! bvh113 (session 113): stress test for the broad-phase corruption seen after long teleports
//! (lc10: `thread 'main' has overflowed its stack`, tss04 / lc10: parry3d `bvh_insert.rs:314 key not present`).
//! A city of chunk-sized static meshes; the "player" teleports to random far points: chunks out of range are
//! dropped, chunks in range are (re)inserted, ~200 obstacle boxes around the player are replaced, then the world
//! is stepped. After every teleport a ray straight down at the player must hit the ground.
//! Run with STILWATER_BVH113=0 to see the old behaviour (expected: panic or stack overflow at some point).

use glam::{Quat, Vec3};
use sr_physics::{ObstacleBox, PhysicsWorld};
use std::collections::HashSet;

/// Small deterministic LCG (no rand dependency).
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 33) as f32) / (u32::MAX >> 1) as f32
    }
}

/// A flat 256 m square "chunk" ground plus a few wall boxes on it (two triangles per face).
fn chunk_mesh(cx: f32, cz: f32, rng: &mut Lcg) -> (Vec<[f32; 3]>, Vec<[u32; 3]>) {
    let mut v = Vec::new();
    let mut t = Vec::new();
    let mut quad = |a: [f32; 3], b: [f32; 3], c: [f32; 3], d: [f32; 3], v: &mut Vec<[f32; 3]>, t: &mut Vec<[u32; 3]>| {
        let i = v.len() as u32;
        v.extend([a, b, c, d]);
        t.push([i, i + 1, i + 2]);
        t.push([i, i + 2, i + 3]);
    };
    let h = 128.0;
    quad([cx - h, 0.0, cz - h], [cx + h, 0.0, cz - h], [cx + h, 0.0, cz + h], [cx - h, 0.0, cz + h], &mut v, &mut t);
    for _ in 0..40 {
        let x = cx + (rng.next() - 0.5) * 240.0;
        let z = cz + (rng.next() - 0.5) * 240.0;
        let s = 2.0 + rng.next() * 10.0;
        let y = 3.0 + rng.next() * 20.0;
        quad([x - s, 0.0, z], [x + s, 0.0, z], [x + s, y, z], [x - s, y, z], &mut v, &mut t);
        quad([x, 0.0, z - s], [x, 0.0, z + s], [x, y, z + s], [x, y, z - s], &mut v, &mut t);
    }
    (v, t)
}

#[test]
fn bvh113_teleport_stress() {
    let mut w = PhysicsWorld::new();
    let mut rng = Lcg(113);
    let grid = 7i32; // 7 x 7 chunks of 256 m = ~1.8 km city
    let centre = |i: i32, j: i32| (i as f32 * 256.0, j as f32 * 256.0);
    let mut loaded: HashSet<(i32, i32)> = HashSet::new();
    let mut next_id = 1u32;
    // STILWATER_BVH113_ITERS: number of teleports (default 300; the s113 job also ran 20000)
    let iters: usize = std::env::var("STILWATER_BVH113_ITERS").ok().and_then(|v| v.parse().ok()).unwrap_or(300);
    for step in 0..iters {
        // teleport somewhere far (whole city), like the mission bot / a mission teleport in a car
        let px = rng.next() * (grid - 1) as f32 * 256.0;
        let pz = rng.next() * (grid - 1) as f32 * 256.0;
        let want: HashSet<(i32, i32)> = (0..grid)
            .flat_map(|i| (0..grid).map(move |j| (i, j)))
            .filter(|&(i, j)| {
                let (x, z) = centre(i, j);
                // varying radius: some teleports drop / add only a few chunks (below the bvh113 threshold),
                // so the incremental path is exercised too
                (x - px).abs() < 150.0 + 250.0 * ((step % 5) as f32 / 4.0) && (z - pz).abs() < 400.0
            })
            .collect();
        // drop chunks out of range (player.rs: physics.remove_static per chunk + its #soft twin)
        let gone: Vec<(i32, i32)> = loaded.difference(&want).copied().collect();
        for (i, j) in gone {
            w.remove_static(&format!("c{i}_{j}"));
            w.remove_static(&format!("c{i}_{j}#soft"));
            loaded.remove(&(i, j));
        }
        // insert the new ones (some re-inserted under the same name = remove + insert in insert_static)
        for &(i, j) in &want {
            if !loaded.contains(&(i, j)) || rng.next() < 0.2 {
                let (x, z) = centre(i, j);
                let (v, t) = chunk_mesh(x, z, &mut rng);
                w.add_static_mesh(&format!("c{i}_{j}"), &v, &t).expect("mesh");
                if rng.next() < 0.5 {
                    let (v2, t2) = chunk_mesh(x, z, &mut rng);
                    w.add_static_mesh(&format!("c{i}_{j}#soft"), &v2, &t2).expect("soft mesh");
                }
                loaded.insert((i, j));
            }
        }
        // obstacle boxes around the player: all new ids after a teleport (old ones removed)
        let n = (rng.next() * 250.0) as u32;
        let boxes: Vec<ObstacleBox> = (0..n)
            .map(|k| {
                let id = next_id + k;
                ObstacleBox {
                    id,
                    center: Vec3::new(px + (rng.next() - 0.5) * 200.0, 1.0, pz + (rng.next() - 0.5) * 200.0),
                    rotation: Quat::from_rotation_y(rng.next() * 6.28),
                    half: Vec3::new(0.5 + rng.next() * 2.0, 0.8, 1.0 + rng.next() * 2.0),
                    velocity: Vec3::ZERO,
                    mass: 100.0 + rng.next() * 1500.0,
                }
            })
            .collect();
        next_id += n;
        w.set_obstacles(&boxes);
        // a few frames where the same boxes move a little (incremental updates)
        for f in 0..3 {
            let moved: Vec<ObstacleBox> = boxes
                .iter()
                .map(|b| ObstacleBox { center: b.center + Vec3::new(0.1 * f as f32, 0.0, 0.05 * f as f32), ..*b })
                .collect();
            w.set_obstacles(&moved);
            w.step(1.0 / 60.0);
        }
        // the ground under the player must still be found
        let hit = w.raycast_static(Vec3::new(px, 50.0, pz), Vec3::NEG_Y, 200.0);
        assert!(hit.is_some(), "step {step}: no ground under ({px:.0}, {pz:.0}) after teleport");
    }
}
