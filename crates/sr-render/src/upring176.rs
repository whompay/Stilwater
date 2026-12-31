// SPDX-License-Identifier: Apache-2.0
//! world176 UPRING176 (#314, USER: the game stutters while the city streams in). STILWATER_UPRING176: see `on()`.
//!
//! ROOT CAUSE (read in wgpu-core 29 queue.rs / resource.rs + gpu-allocator 0.28 d3d12): every `queue.write_texture` / `queue.write_buffer`
//! makes its own upload buffer, and a placed DX12 buffer takes at least 64 KB. A 64x64 texture with 7 mips (3 KB) takes 7 x 64 KB of upload
//! memory until the GPU is done with the frame. A burst of streamed textures fills the 64-128 MB upload heap, the allocator then makes ANOTHER
//! heap on the main thread, and gives it back as soon as it is empty - so the next burst pays again.
//! Here all texture levels, bands of big levels and model buffers go tightly packed (512 bytes apart) through a few 4 MB upload buffers that
//! are made at startup and reused for ever. One command buffer per frame, sent right before the frame's own submit.
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const CHUNK: u64 = 4 << 20;
/// Chunks made at startup: 64 MB = exactly the allocator's first upload heap.
const PREWARM: usize = 16;
/// More than this is never made: wait for the GPU instead (only loading screens get here).
const MAX_CHUNKS: usize = 28;
/// Send what is recorded after this many bytes without a frame (loading screens).
const FLUSH_BYTES: u64 = 24 << 20;
/// Largest piece of one mip level.
const BAND: usize = 2 << 20;

pub(crate) fn on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_UPRING176").map_or(true, |v| v.trim() != "0")) // DEFAULT ON, =0 = old: roundtrip test byte-exact, pictures identical (18452)
}

struct Chunk { buf: wgpu::Buffer, used: u64 }

#[derive(Default)]
pub(crate) struct UpRing {
    cur: Option<Chunk>,
    /// Written, waiting for `flush`.
    full: Vec<Chunk>,
    /// Sent; the flag goes up when the GPU is done and the buffer is mapped again.
    flying: Vec<(Chunk, Arc<AtomicBool>)>,
    free: Vec<Chunk>,
    enc: Option<wgpu::CommandEncoder>,
    pending: u64,
    made: usize,
    /// One small buffer in the allocator's second upload heap: keeps that heap alive (see the module text).
    _pin: Option<wgpu::Buffer>,
    waits: u32,
}

fn new_chunk(device: &wgpu::Device) -> Chunk {
    Chunk {
        buf: device.create_buffer(&wgpu::BufferDescriptor { label: Some("upring176"), size: CHUNK, usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: true }),
        used: 0,
    }
}

/// Bytes per row in the upload buffer, rows and real bytes per row of one mip level; None = the data does not fit its size.
fn level_layout(w: u32, h: u32, unit: u32, block: bool, len: usize) -> Option<(u32, u32, u32)> {
    let (bpr, rows) = if block { (w.div_ceil(4) * unit, h.div_ceil(4)) } else { (w * unit, h) };
    if bpr == 0 || rows == 0 || len != bpr as usize * rows as usize { return None; }
    Some((bpr.div_ceil(256) * 256, rows, bpr))
}
/// Rows of the next piece.
fn band_rows(pitch: u32, left: u32, budget: usize) -> u32 {
    ((budget.clamp(64 * 1024, BAND) / pitch as usize) as u32).clamp(1, left)
}

impl UpRing {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let mut r = Self::default();
        if !on() { return r; }
        let t = std::time::Instant::now();
        r.free = (0..PREWARM).map(|_| new_chunk(device)).collect();
        r.made = PREWARM;
        r._pin = Some(device.create_buffer(&wgpu::BufferDescriptor { label: Some("upring176 pin"), size: 65536, usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false }));
        log::info!("upring176: {} x 4 MB upload buffers in {:.1} ms", PREWARM, t.elapsed().as_secs_f32() * 1000.0);
        r
    }

    /// Room for `size` bytes (<= CHUNK) at a 512 byte step, in `self.cur`; returns the offset.
    fn room(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, size: u64) -> Option<u64> {
        if size > CHUNK { return None; }
        if self.pending > FLUSH_BYTES {
            self.flush(queue);
            let _ = device.poll(wgpu::PollType::Poll);
        }
        if let Some(c) = &self.cur && c.used + size > CHUNK { self.full.extend(self.cur.take()); }
        if self.cur.is_none() {
            self.reclaim();
            if self.free.is_empty() && self.made >= MAX_CHUNKS {
                self.flush(queue);
                self.waits += 1;
                let _ = device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None });
                self.reclaim();
            }
            self.cur = Some(self.free.pop().unwrap_or_else(|| {
                self.made += 1;
                log::info!("upring176: chunk {} made ({} in use by the GPU, {} waits)", self.made, self.flying.len(), self.waits);
                new_chunk(device)
            }));
        }
        let c = self.cur.as_mut()?;
        let at = c.used;
        c.used = (at + size).next_multiple_of(512);
        self.pending += size;
        Some(at)
    }

    fn reclaim(&mut self) {
        let (done, wait): (Vec<_>, Vec<_>) = self.flying.drain(..).partition(|(_, f)| f.load(Ordering::Acquire));
        self.flying = wait;
        self.free.extend(done.into_iter().map(|(mut c, _)| { c.used = 0; c }));
    }

    /// Send the recorded copies. Must run before any submit that uses the new textures / buffers.
    pub(crate) fn flush(&mut self, queue: &wgpu::Queue) {
        let Some(enc) = self.enc.take() else { return };
        self.full.extend(self.cur.take());
        for c in &self.full { c.buf.unmap(); }
        queue.submit([enc.finish()]);
        self.pending = 0;
        for c in self.full.drain(..) {
            let f = Arc::new(AtomicBool::new(false));
            let f2 = f.clone();
            c.buf.slice(..).map_async(wgpu::MapMode::Write, move |r| if r.is_ok() { f2.store(true, Ordering::Release) });
            self.flying.push((c, f));
        }
    }

    pub(crate) fn write_buffer(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, dst: &wgpu::Buffer, off: u64, bytes: &[u8]) {
        if !on() || bytes.len() % 4 != 0 || off % 4 != 0 { queue.write_buffer(dst, off, bytes); return; }
        for (i, part) in bytes.chunks(BAND).enumerate() {
            let Some(at) = self.room(device, queue, part.len() as u64) else { return };
            let Some(c) = &self.cur else { return };
            c.buf.slice(at..at + part.len() as u64).get_mapped_range_mut().slice(..).copy_from_slice(part);
            let e = self.enc.get_or_insert_with(|| device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("upring176") }));
            e.copy_buffer_to_buffer(&c.buf, at, dst, off + (i * BAND) as u64, part.len() as u64);
        }
    }

    /// Rows `row..` of mip `level`, about `budget` bytes. (rows, bytes, level complete); None = not written.
    pub(crate) fn write_band(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, tex: &wgpu::Texture, data: &crate::TextureData, level: usize, row: u32, budget: usize) -> Option<(u32, usize, bool)> {
        let bytes = data.levels.get(level)?;
        let (w, h) = crate::level_dims(data, level as u32);
        let block = data.format.is_block();
        let (pitch, rows, bpr) = level_layout(w, h, data.format.unit_bytes() as u32, block, bytes.len())?;
        if row >= rows { return None; }
        let band = band_rows(pitch, rows - row, budget);
        let size = pitch as u64 * band as u64;
        let at = self.room(device, queue, size)?;
        let c = self.cur.as_ref()?;
        {
            let mut v = c.buf.slice(at..at + size).get_mapped_range_mut();
            let (p, b) = (pitch as usize, bpr as usize);
            for r in 0..band as usize {
                let s = (row as usize + r) * b;
                v.slice(r * p..r * p + b).copy_from_slice(&bytes[s..s + b]);
            }
        }
        let (pw, rh) = if block { (w.div_ceil(4) * 4, 4) } else { (w, 1) };
        let e = self.enc.get_or_insert_with(|| device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("upring176") }));
        e.copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo { buffer: &c.buf, layout: wgpu::TexelCopyBufferLayout { offset: at, bytes_per_row: Some(pitch), rows_per_image: None } },
            wgpu::TexelCopyTextureInfo { texture: tex, mip_level: level as u32, origin: wgpu::Origin3d { x: 0, y: row * rh, z: 0 }, aspect: wgpu::TextureAspect::All },
            wgpu::Extent3d { width: pw, height: band * rh, depth_or_array_layers: 1 },
        );
        Some((band, band as usize * bpr as usize, row + band >= rows))
    }
}

/// world176 diag (STILWATER_UPROBE175=1 on a stall, =2 also every 0.5 s): what fills every memory block, and the upload memory in total.
pub(crate) fn blocks(device: &wgpu::Device) -> String {
    let Some(r) = device.generate_allocator_report() else { return String::new() };
    let mut s = String::new();
    let (mut st, mut stn) = (0u64, 0u32);
    for b in &r.blocks {
        let mut by: std::collections::HashMap<&str, (u64, u32)> = Default::default();
        let mut used = 0;
        for a in &r.allocations[b.allocations.clone()] {
            used += a.size;
            let k = if a.name.contains("Belt") { "BELT" } else if a.name.contains("internal") { "STAGE" } else if a.name.starts_with("resv") { "RESV" } else if a.name.starts_with("upring") { "RING" } else { "res" };
            if k == "STAGE" { st += a.size; stn += 1; }
            let e = by.entry(k).or_default();
            e.0 += a.size;
            e.1 += 1;
        }
        let mut v: Vec<_> = by.into_iter().collect();
        v.sort_by_key(|e| std::cmp::Reverse(e.1.0));
        s += &format!(" [{}:{}", b.size >> 20, used >> 20);
        for (k, (n, c)) in v { s += &format!(" {k} {}/{c}", n >> 20); }
        s += "]";
    }
    format!("staging {} MB in {stn} |{s}", st >> 20)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upring176_layout() {
        // 64x64 BC1: 16 blocks of 8 bytes = 128 byte rows, 256 in the upload buffer
        assert_eq!(level_layout(64, 64, 8, true, 128 * 16), Some((256, 16, 128)));
        assert_eq!(level_layout(1, 1, 8, true, 8), Some((256, 1, 8)));
        assert_eq!(level_layout(3, 5, 4, false, 60), Some((256, 5, 12)));
        assert_eq!(level_layout(64, 64, 8, true, 77), None);
        // a 2048x2048 RGBA level goes up in pieces that fit a chunk, and every row is sent once
        let (p, rows, _) = level_layout(2048, 2048, 4, false, 2048 * 2048 * 4).unwrap();
        let (mut row, mut n) = (0, 0);
        while row < rows { let b = band_rows(p, rows - row, usize::MAX); assert!(b as u64 * p as u64 <= CHUNK); row += b; n += 1; }
        assert_eq!((row, n), (2048, 8));
    }
    /// Real GPU round trip: a band-wise texture + a buffer through the ring come back byte for byte.
    #[test]
    #[ignore = "needs a GPU"]
    fn upring176_roundtrip() {
        unsafe { std::env::set_var("STILWATER_UPRING176", "1") };
        let r = crate::Renderer::new_offscreen(64, 64, &crate::Options::default()).expect("renderer");
        let (w, h) = (1024u32, 1024u32);
        let px: Vec<u8> = (0..w * h * 4).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
        let data = crate::TextureData { name: "t176".into(), width: w, height: h, format: crate::TexFormat::Rgba8, levels: vec![px.clone()], ..crate::TextureData::checker("t176") };
        let tex = r.device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::Rgba8UnormSrgb, usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC, view_formats: &[] });
        let vb = r.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: px.len() as u64, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false });
        for _ in 0..40 { // 320 MB through at most 112 MB of chunks
            let mut ring = r.upring176.lock().unwrap();
            let mut row = 0;
            while row < h { let b = ring.write_band(&r.device, &r.queue, &tex, &data, 0, row, 300_000).unwrap(); row += b.0; }
            ring.write_buffer(&r.device, &r.queue, &vb, 0, &px);
        }
        let mk = || r.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: px.len() as u64, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        let (a, b) = (mk(), mk());
        let mut e = r.device.create_command_encoder(&Default::default());
        e.copy_buffer_to_buffer(&vb, 0, &b, 0, px.len() as u64);
        e.copy_texture_to_buffer(tex.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &a, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: None } }, tex.size());
        r.upring176.lock().unwrap().flush(&r.queue);
        r.queue.submit([e.finish()]);
        for x in [&a, &b] { x.slice(..).map_async(wgpu::MapMode::Read, |_| {}); }
        r.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None }).unwrap();
        assert!(a.slice(..).get_mapped_range()[..] == px[..], "texture bytes differ");
        assert!(b.slice(..).get_mapped_range()[..] == px[..], "buffer bytes differ");
        let ring = r.upring176.lock().unwrap();
        println!("upring176 roundtrip ok: {} chunks, {} waits", ring.made, ring.waits);
        assert!(ring.made <= MAX_CHUNKS);
    }
}
