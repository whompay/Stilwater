// SPDX-License-Identifier: Apache-2.0
//! world175 RESERVE175 (#314, USER: the game stutters while the city streams in).
//! MEASURED (scene12 18052, STILWATER_UPROBE175=1): the 30-360 ms stalls inside tiny texture uploads are the DX12 allocator making a new
//! 128 MB memory block (CreateHeap) on the main thread: private commit +128 MB each time, the thread idle. Smaller blocks = more stalls.
//! So the blocks the game will need anyway are made ONCE at startup: many 1 MB buffers fill new blocks, then all but one per block are
//! freed. The one left keeps its block alive (the allocator gives empty blocks back), the rest is free space for the city.
use std::collections::HashSet;

/// Keeps the blocks alive; lives as long as the renderer.
pub struct Reserve175 {
    _pins: Vec<wgpu::Buffer>,
}
fn mb(name: &str, def: u64) -> u64 {
    std::env::var(name).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(def)
}
const PIECE: u64 = 1 << 20;

pub(crate) fn reserve(device: &wgpu::Device) -> Option<Reserve175> {
    let (gpu, up) = (mb("STILWATER_RESERVE175", 0), mb("STILWATER_RESERVE175_UP", 192));
    if gpu == 0 {
        return None;
    }
    let t0 = std::time::Instant::now();
    let mut fill: Vec<(String, wgpu::Buffer)> = Vec::with_capacity((gpu + up) as usize);
    for (n, tag, usage) in [
        (gpu, "resv175g", wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST),
        (up, "resv175u", wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC),
    ] {
        for i in 0..n {
            let label = format!("{tag}_{i}");
            let b = device.create_buffer(&wgpu::BufferDescriptor { label: Some(&label), size: PIECE, usage, mapped_at_creation: false });
            fill.push((label, b));
            if t0.elapsed().as_secs_f32() > 6.0 {
                log::warn!("reserve175: slow GPU memory, stopped at {i} MB of {n} ({tag})");
                break;
            }
        }
    }
    let t1 = t0.elapsed().as_secs_f32() * 1000.0;
    let Some(r) = device.generate_allocator_report() else {
        log::info!("reserve175: no allocator report on this backend, nothing kept");
        return None;
    };
    // one piece per block stays: the lowest offset, so the free space is one run
    let mut keep: HashSet<String> = HashSet::new();
    for b in &r.blocks {
        if let Some(a) = r.allocations[b.allocations.clone()].iter().filter(|a| a.name.starts_with("resv175")).min_by_key(|a| a.offset) {
            keep.insert(a.name.clone());
        }
    }
    let pins: Vec<wgpu::Buffer> = fill.into_iter().filter(|(n, _)| keep.contains(n)).map(|(_, b)| b).collect();
    let _ = device.poll(wgpu::PollType::Poll);
    let after = device.generate_allocator_report();
    let (al, re, bl) = after.map_or((0, 0, 0), |r| (r.total_allocated_bytes >> 20, r.total_reserved_bytes >> 20, r.blocks.len()));
    log::info!("reserve175: {gpu} + {up} MB asked, blocks made in {t1:.0} ms (all {:.0} ms), {} kept alive | allocated {al} reserved {re} MB in {bl} blocks", t0.elapsed().as_secs_f32() * 1000.0, pins.len());
    Some(Reserve175 { _pins: pins })
}
