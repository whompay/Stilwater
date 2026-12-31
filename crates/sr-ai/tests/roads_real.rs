// SPDX-License-Identifier: Apache-2.0
//! Ambient cars on the real vehicle navigation meshes (skipped without
//! `SR1_PACKFILES` / `SR1_LOOSE`): build the lane graph of chunks 01..06,
//! spawn followers in their lanes, drive 60 s and check they stay on the
//! derived lanes (finite, inside the joined graph's bounds) and keep moving.

use glam::Vec3;
use sr_ai::roads::{LaneConfig, LaneFollower, LaneGraph};

#[test]
fn cars_follow_lanes_on_city_roads() {
    let packs = std::env::var("SR1_PACKFILES").ok().and_then(|d| sr_formats::vpp::PackSet::open_dir(d).ok());
    let loose = std::env::var("SR1_LOOSE").ok();
    if packs.is_none() && loose.is_none() {
        println!("SR1_PACKFILES / SR1_LOOSE not set; skipping");
        return;
    }
    let read = |f: &str| -> Option<Vec<u8>> {
        match (&packs, &loose) {
            (Some(p), _) => p.read(f).ok(),
            (None, Some(d)) => std::fs::read(std::path::Path::new(d).join(f)).ok(),
            _ => None,
        }
    };
    let mut graphs = Vec::new();
    for n in 1..=6 {
        let Some(data) = read(&format!("sr_chunk{n:02}.bbchunk_xbox2")) else { continue };
        if let Ok(g) = LaneGraph::from_chunk_with(&data, LaneConfig::default()) {
            graphs.push(g);
        }
    }
    assert!(!graphs.is_empty(), "no lane graphs built");
    let g = LaneGraph::join(graphs, 2.0);
    println!("lane graph: {} nodes, {} edges, {} components", g.nodes.len(), g.edges.len(), g.connected_components());
    let centre = g.nodes.iter().fold(Vec3::ZERO, |a, n| a + n.position) / g.nodes.len().max(1) as f32;
    let spawns = g.spawn_points(centre, 0.0, 400.0);
    assert!(!spawns.is_empty(), "no spawn points");
    let mut cars: Vec<LaneFollower> = spawns.iter().step_by((spawns.len() / 24).max(1)).take(24)
        .filter_map(|s| LaneFollower::new(&g, *s)).collect();
    let start: Vec<Vec3> = cars.iter().map(|c| c.position).collect();
    let mut off = 0usize;
    let mut samples = 0usize;
    for _ in 0..600 {
        for c in cars.iter_mut() {
            c.step(&g, 0.1);
            samples += 1;
            if !c.position.is_finite() { off += 1; continue; }
            if let Some(h) = g.nearest_lane(c.position) {
                if h.distance > 1.0 { off += 1; }
            } else { off += 1; }
        }
    }
    let moved = cars.iter().zip(&start).filter(|(c, s)| c.position.distance(**s) > 20.0).count();
    println!("{} cars, off-lane samples {off}/{samples}, moved > 20 m: {moved}", cars.len());
    assert_eq!(off, 0, "followers left their lanes");
    assert!(moved * 5 >= cars.len(), "a fifth of the cars should move > 20 m (rest: short dead-end lanes)");
}
