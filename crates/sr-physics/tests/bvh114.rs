// SPDX-License-Identifier: Apache-2.0
//! stab114: raw parry3d 0.25.3 Bvh fuzz, driven exactly like rapier 0.30 BroadPhaseBvh::update
//! (removes first, insert_or_update_partially with a 0.01 m change margin, optimize_incremental, refit, bvtt traverse).
//! Factors: NaN AABBs, many identical AABBs, far teleports, removal bursts, index reuse.
use rapier3d::na::Point3;
use rapier3d::parry::bounding_volume::Aabb;
use rapier3d::parry::partitioning::{Bvh, BvhWorkspace};
use std::panic::{catch_unwind, AssertUnwindSafe};

thread_local! { static LOC: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) }; }
fn hook() { std::panic::set_hook(Box::new(|i| { let l = i.location().map(|l| format!("{}:{}", l.file().rsplit(['/', '\\']).next().unwrap_or(""), l.line())).unwrap_or_default(); LOC.with(|c| *c.borrow_mut() = l); })); }

thread_local! { static TRACE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> f32 { self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); ((self.0 >> 40) as f32) / (1u64 << 24) as f32 }
    fn below(&mut self, n: usize) -> usize { ((self.next() * n as f32) as usize).min(n.saturating_sub(1)) }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Factors { pub fix114: bool, pub fix113: bool, pub drain: bool, pub inv: bool, pub inf: bool, pub big: bool, pub nan: bool, pub dup: bool, pub far: bool, pub burst: bool, pub reuse: bool }

fn aabb_at(c: [f32; 3], h: f32) -> Aabb { Aabb::new(Point3::new(c[0] - h, c[1] - h, c[2] - h), Point3::new(c[0] + h, c[1] + h, c[2] + h)) }

/// Returns Err(description) on the first panic / inconsistency.
pub fn run(seed: u64, frames: usize, f: Factors) -> Result<(), String> {
    let mut rng = Lcg(seed);
    let mut tree = Bvh::new();
    let mut ws = BvhWorkspace::default();
    let mut live: Vec<(u32, [f32; 3], f32)> = Vec::new();
    let mut free: Vec<u32> = Vec::new();
    let mut next = 0u32;
    let mut prev_live = 0usize;
    for frame in 0..frames {
        let mut removed: Vec<u32> = Vec::new();
        let mut modified: Vec<(u32, Aabb)> = Vec::new();
        // removals
        let nrem = if f.drain && rng.next() < 0.1 { live.len().saturating_sub(rng.below(3)) } else if f.burst && rng.next() < 0.1 { live.len() * 3 / 4 } else { rng.below(3) };
        let quiet = f.drain && rng.next() < 0.5; // drain: some frames insert nothing (the world sits nearly empty)
        for _ in 0..nrem.min(live.len()) {
            let k = rng.below(live.len());
            let (id, _, _) = live.swap_remove(k);
            removed.push(id);
            if f.reuse { free.push(id); }
        }
        // inserts
        let nins = if quiet { 0 } else { 1 + rng.below(if live.len() < 20 { 12 } else { 4 }) };
        let base = [rng.next() * 500.0, 0.0, rng.next() * 500.0];
        for _ in 0..nins {
            let id = if f.reuse { free.pop().unwrap_or_else(|| { next += 1; next - 1 }) } else { next += 1; next - 1 };
            let c = if f.dup && rng.next() < 0.5 { base } else { [rng.next() * 500.0, rng.next() * 20.0, rng.next() * 500.0] };
            let h = 0.3 + rng.next() * 3.0;
            live.push((id, c, h));
            modified.push((id, aabb_at(c, h)));
        }
        // updates: small moves, far teleports, NaN
        for e in live.iter_mut() {
            let r = rng.next();
            if r < 0.3 {
                e.1[0] += (rng.next() - 0.5) * 0.5; e.1[2] += (rng.next() - 0.5) * 0.5;
                modified.push((e.0, aabb_at(e.1, e.2)));
            } else if f.far && r < 0.33 {
                e.1 = [rng.next() * 5000.0, 0.0, rng.next() * 5000.0];
                modified.push((e.0, aabb_at(e.1, e.2)));
            } else if f.inv && r < 0.335 {
                e.2 = -1.0; // marker: inverted infinite AABB (Aabb::new_invalid, an empty shape)
                modified.push((e.0, Aabb::new_invalid()));
            } else if f.inf && r < 0.335 {
                modified.push((e.0, Aabb::new(Point3::new(f32::NEG_INFINITY, -1.0, f32::NEG_INFINITY), Point3::new(f32::INFINITY, 1.0, f32::INFINITY))));
            } else if f.big && r < 0.335 {
                e.1 = [3.0e38, 0.0, -3.0e38];
                modified.push((e.0, aabb_at(e.1, e.2)));
            } else if f.nan && r < 0.335 {
                e.1 = [f32::NAN, f32::NAN, f32::NAN];
                modified.push((e.0, aabb_at(e.1, e.2)));
            } else if f.nan && r < 0.34 && !e.1[0].is_finite() {
                e.1 = [rng.next() * 500.0, 0.0, rng.next() * 500.0]; // NaN body gets a finite position back
                modified.push((e.0, aabb_at(e.1, e.2)));
            }
        }
        // fix114 = sr_physics STILWATER_BVH114 rule (fresh broad phase when the leaves go from > 1 to <= 1);
        // fix113 = the s113 rule (fresh broad phase after >= 8 removals in one step)
        if (f.fix114 && live.len() <= 1 && prev_live > 1) || (f.fix113 && removed.len() >= 8) {
            tree = Bvh::new();
            ws = BvhWorkspace::default();
            removed.clear();
            modified = live.iter().map(|e| (e.0, aabb_at(e.1, e.2))).collect();
        }
        prev_live = live.len();
        if TRACE.with(|t| t.get()) { eprintln!("bvh114 trace frame {frame}: live {} removed {} modified {} quiet {quiet} leaf_count {} nodes? reachable {}", live.len(), removed.len(), modified.len(), tree.leaf_count(), if tree.is_empty() { 0 } else { tree.reachable_leaf_count(0) }); }
        let res = catch_unwind(AssertUnwindSafe(|| {
            for id in &removed { tree.remove(*id); }
            for (id, a) in &modified { tree.insert_or_update_partially(*a, *id, 0.01); }
            tree.optimize_incremental(&mut ws);
            tree.refit(&mut ws);
            let mut n = 0usize;
            tree.traverse_bvtt_single_tree::<true>(&mut ws, &mut |_a, _b| n += 1);
        }));
        if let Err(e) = res {
            let msg = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
            let msg = format!("{msg} @ {}", LOC.with(|l| l.borrow().clone()));
            return Err(format!("seed {seed} frame {frame} panic: {msg} (live {}, removed {}, modified {})", live.len(), removed.len(), modified.len()));
        }
        for (id, _, _) in &live {
            if tree.leaf_node(*id).is_none() { return Err(format!("seed {seed} frame {frame}: live leaf {id} missing")); }
        }
        if !live.is_empty() && tree.reachable_leaf_count(0) as usize != live.len() {
            return Err(format!("seed {seed} frame {frame}: reachable {} != live {}", tree.reachable_leaf_count(0), live.len()));
        }
    }
    Ok(())
}

fn sweep(f: Factors, seeds: u64, frames: usize) -> (u64, Option<String>) {
    let mut fails = 0;
    let mut first = None;
    for s in 1..=seeds {
        if let Err(e) = run(s, frames, f) { fails += 1; if first.is_none() { first = Some(e); } }
    }
    (fails, first)
}

/// Diagnostic (ignored: the 'drain' case aborts the process with a stack overflow on parry 0.25.3).
#[test]
#[ignore]
fn bvh114_factor_sweep() {
    hook(); // quiet: failures are collected (location kept)
    let seeds: u64 = std::env::var("BVH114_SEEDS").ok().and_then(|v| v.parse().ok()).unwrap_or(40);
    let frames: usize = std::env::var("BVH114_FRAMES").ok().and_then(|v| v.parse().ok()).unwrap_or(400);
    let base = Factors { reuse: true, ..Default::default() };
    let cases = [
        ("plain", base),
        ("burst", Factors { burst: true, ..base }),
        ("far", Factors { far: true, ..base }),
        ("dup", Factors { dup: true, ..base }),
        ("nan", Factors { nan: true, ..base }),
        ("burst+far+dup", Factors { burst: true, far: true, dup: true, ..base }),
        ("drain", Factors { drain: true, ..base }),
        ("inv", Factors { inv: true, ..base }),
        ("inf", Factors { inf: true, ..base }),
        ("big", Factors { big: true, ..base }),
        ("all", Factors { burst: true, far: true, dup: true, nan: true, ..base }),
    ];
    for (name, f) in cases {
        let (n, first) = sweep(f, seeds, frames);
        println!("bvh114 {name:14}: {n}/{seeds} seeds fail; first: {first:?}");
    }
}

#[test]
#[ignore]
fn bvh114_nan_tally() {
    hook();
    let seeds: u64 = std::env::var("BVH114_SEEDS").ok().and_then(|v| v.parse().ok()).unwrap_or(200);
    let mut tally: std::collections::BTreeMap<String, u32> = Default::default();
    for s in 1..=seeds {
        if let Err(e) = run(s, 400, Factors { nan: true, reuse: true, ..Default::default() }) {
            let k = e.split(" panic: ").nth(1).map(|m| { let at = m.rsplit(" @ ").next().unwrap_or(""); let what = if m.contains("key not present") { "key not present" } else if m.contains("index out of bounds") { "index out of bounds" } else { "other" }; format!("{what} @ {at}") }).unwrap_or_else(|| e.split(": ").last().unwrap_or("").chars().filter(|c| !c.is_ascii_digit()).collect());
            *tally.entry(k).or_default() += 1;
        }
    }
    println!("bvh114 nan tally over {seeds} seeds: {tally:?}");
}

/// stab114: one rapier-style broad-phase update on a raw Bvh.
fn bp_step(tree: &mut Bvh, ws: &mut BvhWorkspace, removed: &[u32], modified: &[(u32, Aabb)]) {
    for id in removed { tree.remove(*id); }
    for (id, a) in modified { tree.insert_or_update_partially(*a, *id, 0.01); }
    tree.optimize_incremental(ws);
    tree.refit(ws);
    tree.traverse_bvtt_single_tree::<true>(ws, &mut |_a, _b| {});
}

/// stab114: minimal case. `n` leaves, then remove all but `keep` in ONE update (a far teleport drops every chunk),
/// then `after` more updates that insert one leaf each. BVH114_MIN_N / _KEEP / _AFTER / _SKIP (extra empty updates before the drop).
#[test]
#[ignore]
fn bvh114_min() {
    let n: u32 = std::env::var("BVH114_MIN_N").ok().and_then(|v| v.parse().ok()).unwrap_or(8);
    let keep: u32 = std::env::var("BVH114_MIN_KEEP").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
    let after: u32 = std::env::var("BVH114_MIN_AFTER").ok().and_then(|v| v.parse().ok()).unwrap_or(4);
    let skip: u32 = std::env::var("BVH114_MIN_SKIP").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut tree = Bvh::new();
    let mut ws = BvhWorkspace::default();
    let off: u32 = std::env::var("BVH114_MIN_OFF").ok().and_then(|v| v.parse().ok()).unwrap_or(0); // leaf ids start here
    let ins: Vec<(u32, Aabb)> = (0..n).map(|i| (off + i, aabb_at([i as f32 * 10.0, 0.0, (i % 3) as f32 * 7.0], 1.0))).collect();
    bp_step(&mut tree, &mut ws, &[], &ins);
    for _ in 0..skip { bp_step(&mut tree, &mut ws, &[], &[]); }
    let rem: Vec<u32> = (keep..n).map(|i| off + i).collect();
    println!("bvh114 min: {n} leaves, removing {} in one update (keep {keep})", rem.len());
    // BVH114_MIN_MOVE=1: the kept leaf(s) also move in the drop update (the car teleported with the player)
    let mv: Vec<(u32, Aabb)> = if std::env::var("BVH114_MIN_MOVE").is_ok_and(|v| v != "0") { (0..keep).map(|i| (off + i, aabb_at([900.0 + i as f32, 0.0, 900.0], 1.0))).collect() } else { vec![] };
    bp_step(&mut tree, &mut ws, &rem, &mv);
    println!("bvh114 min: drop update ok, leaf_count {}", tree.leaf_count());
    for k in 0..after {
        let id = off + 100 + k;
        bp_step(&mut tree, &mut ws, &[], &[(id, aabb_at([k as f32 * 3.0, 0.0, 5.0], 1.0))]);
        let want = keep + k + 1;
        println!("bvh114 min: insert update {k} ok, leaf_count {} reachable {} (real leaves {want}){}", tree.leaf_count(), tree.reachable_leaf_count(0), if tree.leaf_count() != want { " CORRUPT" } else { "" });
    }
}

#[test]
#[ignore]
fn bvh114_seed() {
    hook();
    let seed: u64 = std::env::var("BVH114_SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
    TRACE.with(|t| t.set(std::env::var("BVH114_TRACE").is_ok()));
    let fix114 = std::env::var("BVH114_FIX").is_ok_and(|v| v == "114");
    let fix113 = std::env::var("BVH114_FIX").is_ok_and(|v| v == "113");
    let r = run(seed, 400, Factors { drain: true, reuse: true, fix114, fix113, ..Default::default() });
    println!("bvh114 seed {seed}: {r:?}");
}

/// stab114: the same failure through sr_physics::PhysicsWorld (rapier 0.30.1 BroadPhaseBvh), the game's shape: a few
/// static colliders around the player, then ONE step in which all but one of them are removed (in-car teleport: the
/// chunks and traffic boxes go, only the car body stays), then new chunks stream in. On a step where parry's
/// optimize_incremental does its root pass (every other step) the 1-leaf tree with orphan nodes gets a self-looping
/// root -> next insert panics at bvh_insert.rs:314 'key not present' or refit recurses forever (stack overflow).
/// Both step parities are run. Passes with STILWATER_BVH114 on (default); STILWATER_BVH114=0 reproduces the crash.
/// Only 5 removals in the drop step = below the bvh113 threshold (8), so STILWATER_BVH113 does not hide it.
#[test]
fn bvh114_world_drop_to_one() {
    let quad = |x: f32, z: f32| -> (Vec<[f32; 3]>, Vec<[u32; 3]>) {
        (vec![[x - 20.0, 0.0, z - 20.0], [x + 20.0, 0.0, z - 20.0], [x + 20.0, 0.0, z + 20.0], [x - 20.0, 0.0, z + 20.0]], vec![[0, 1, 2], [0, 2, 3]])
    };
    for parity in 0..2 {
        for keep_last in [false, true] {
            let mut w = sr_physics::PhysicsWorld::new();
            for i in 0..6 {
                let (v, t) = quad(800.0 + i as f32 * 60.0, 300.0 + (i % 2) as f32 * 60.0);
                w.add_static_mesh(&format!("c{i}"), &v, &t).expect("mesh");
            }
            w.step(1.0 / 60.0);
            for _ in 0..parity { w.step(1.0 / 60.0); }
            let keep = if keep_last { 5 } else { 0 };
            for i in (0..6).filter(|i| *i != keep) { w.remove_static(&format!("c{i}")); }
            w.step(1.0 / 60.0);
            for k in 0..6 {
                let (v, t) = quad(1500.0 + k as f32 * 50.0, 900.0);
                w.add_static_mesh(&format!("n{k}"), &v, &t).expect("mesh");
                w.step(1.0 / 60.0);
            }
            let hit = w.raycast_static(glam::Vec3::new(1500.0, 50.0, 900.0), glam::Vec3::NEG_Y, 200.0);
            assert!(hit.is_some(), "parity {parity} keep_last {keep_last}: no ground after the drop");
            println!("bvh114 world parity {parity} keep_last {keep_last}: ok ({} statics)", w.static_count());
        }
    }
}

/// stab114: the BVH114 rule covers every 'drain' fuzz case (raw Bvh, rapier's update order): 100 seeds x 400 updates
/// with drops to 0-2 leaves, removal bursts, far teleports, identical AABBs. Without the rule nearly every seed
/// overflows the stack (see bvh114_seed, BVH114_FIX unset / =113).
#[test]
fn bvh114_drain_fuzz_fixed() {
    hook();
    for s in 1..=100 {
        let f = Factors { drain: true, burst: true, far: true, dup: true, reuse: true, fix114: true, ..Default::default() };
        if let Err(e) = run(s, 400, f) { panic!("bvh114 fix rule failed: {e}"); }
    }
    println!("bvh114 drain fuzz with the BVH114 rule: 100/100 seeds ok");
}
