//! render15: staged (cross-frame) uploads for streamed world chunks.
//!
//! A whole chunk upload used to take 100-500 ms on the main thread (vertex
//! packing + 50 MB of buffer writes + ~300 textures), i.e. one 2-5 fps frame
//! each time a chunk streamed in. The split:
//! - [`prepare_mesh`] (loader thread): pack vertices, lay indices out in draw
//!   state order. No GPU.
//! - [`Renderer::begin_mesh_upload`] (main): create the GPU buffers (empty).
//! - [`Renderer::step_mesh_upload`] (main, every frame): write at most
//!   `budget` bytes. Returns true when all bytes are written.
//! - [`Renderer::finish_mesh_upload`] (main): resolve draws against the
//!   texture cache (textures must be resident by then) -> [`GpuMesh`].
//! - Textures: [`Renderer::begin_texture_upload`] / [`Renderer::step_texture_upload`]
//!   write one mip level per step until the budget is spent.
//! Nothing is visible until `finish_mesh_upload`, so no half-uploaded chunk is drawn.

use crate::{DrawRange, GpuMesh, GpuTexture, MeshData, Renderer, TextureData, Vertex};
use glam::Vec3;
use std::sync::{Arc, Weak};

/// perf24: staging belt chunk; steps up to BELT_MAX_STEP bytes use the belt
/// (larger, blocking uploads keep queue.write_buffer).
const BELT_CHUNK: u64 = 4 << 20;
const BELT_MAX_STEP: usize = 4 << 20;

/// mem148 BELTTRIM148 (#259, default OFF since 14150, =1 on): the staging belt never frees a chunk
/// (every 4 MB mapped upload buffer it ever made stays = process private commit). Drop the whole belt once it
/// has not been used for BELT_IDLE148_MS; the next upload makes a fresh one.
pub(crate) fn belttrim148_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_BELTTRIM148").is_ok_and(|v| v.trim() == "1")) // mem148 14150: no private drop measured -> default OFF
}
const BELT_IDLE148_MS: u64 = 2000;
static BELT_USE148: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static BELT_BYTES148: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
fn belt_now148() -> u64 {
    static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    T0.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}
/// mem148: mark a belt use (bytes written through it since the last trim, for the log).
fn belt_mark148(bytes: u64) {
    BELT_USE148.store(belt_now148(), std::sync::atomic::Ordering::Relaxed);
    BELT_BYTES148.fetch_add(bytes, std::sync::atomic::Ordering::Relaxed);
}
/// mem148: process private commit in MB (Windows; 0 elsewhere), for the trim log.
pub fn private_mb148() -> f64 {
    #[cfg(windows)]
    #[allow(non_snake_case)]
    unsafe {
        #[repr(C)]
        struct Pm { cb: u32, pf: u32, a: usize, b: usize, c: usize, d: usize, e: usize, f: usize, g: usize, h: usize, PrivateUsage: usize }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentProcess() -> isize;
            fn K32GetProcessMemoryInfo(p: isize, c: *mut Pm, cb: u32) -> i32;
        }
        let mut m: Pm = std::mem::zeroed();
        m.cb = std::mem::size_of::<Pm>() as u32;
        if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut m, m.cb) != 0 {
            return m.PrivateUsage as f64 / 1048576.0;
        }
    }
    0.0
}

/// perf24: STILWATER_PERF24_BELT=0 = old queue.write_buffer path (A/B).
fn belt_on() -> bool { // world175: probe below
    belt_on24()
}

/// world175 #314 probe (log only, for uploads > 15 ms): was the main thread working (user / kernel time) or waiting, how much private
/// commit appeared (= a new GPU memory block), and what the allocator holds now.
#[derive(Clone, Copy)]
pub(crate) struct Probe175 { t: std::time::Instant, mb: f64, user: u64, kern: u64 }
impl Probe175 {
    fn times() -> (u64, u64) {
        #[cfg(windows)]
        unsafe {
            #[link(name = "kernel32")]
            unsafe extern "system" {
                fn GetCurrentThread() -> isize;
                fn GetThreadTimes(h: isize, c: *mut u64, e: *mut u64, k: *mut u64, u: *mut u64) -> i32;
            }
            let (mut c, mut e, mut k, mut u) = (0u64, 0u64, 0u64, 0u64);
            if GetThreadTimes(GetCurrentThread(), &mut c, &mut e, &mut k, &mut u) != 0 { return (u, k); }
        }
        (0, 0)
    }
    pub(crate) fn start() -> Option<Self> {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ON.get_or_init(|| std::env::var("STILWATER_UPROBE175").is_ok_and(|v| matches!(v.trim(), "1" | "2"))) { return None; }
        let (user, kern) = Self::times();
        Some(Self { mb: private_mb148(), user, kern, t: std::time::Instant::now() })
    }
    pub(crate) fn end(self, device: &wgpu::Device, what: &str, name: &str) {
        let ms = self.t.elapsed().as_secs_f32() * 1000.0;
        if ms < 15.0 { return; }
        let (u, k) = Self::times();
        let mb = private_mb148();
        let r = device.generate_allocator_report();
        let (al, re, bl) = r.map_or((0, 0, 0), |r| (r.total_allocated_bytes >> 20, r.total_reserved_bytes >> 20, r.blocks.len()));
        log::warn!("uprobe175: {what} {name} {ms:.1} ms (thread user {:.0} kernel {:.0} ms) private {:+.0} MB | gpu allocated {al} reserved {re} MB in {bl} blocks | {}", (u - self.user) as f64 / 1e4, (k - self.kern) as f64 / 1e4, mb - self.mb, crate::upring176::blocks(device));
    }
}
fn belt_on24() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_PERF24_BELT").as_deref() != Ok("0"))
}

/// perf24: textures through the belt = opt-in STILWATER_PERF24_TEXBELT=1 (tex16_2405: it made
/// w.tex / traffic.recv spikes WORSE, 33-44 ms; big levels exceed the chunk -> fresh allocations).
fn tex_belt_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_PERF24_TEXBELT").as_deref() == Ok("1"))
}

/// Fixed per-texture cost charged to the byte budget (create + bind group).
const TEXTURE_OVERHEAD: usize = 32 * 1024;

/// CPU-ready mesh: packed vertex bytes, indices in draw-state order.
pub struct PreparedMesh {
    pub name: String,
    vertex: Vec<u8>,
    index: Vec<u8>,
    /// Draws in the original order (layers follow their base), `first_index`
    /// rebased into `index`.
    draws: Vec<DrawRange>,
    min: Vec3,
    max: Vec3,
    triangles: usize,
}

impl PreparedMesh {
    /// Bytes still to send to the GPU.
    pub fn bytes(&self) -> usize {
        self.vertex.len() + self.index.len()
    }
}

/// Pack a (sanitized) mesh on a worker thread. None = nothing drawable.
pub fn prepare_mesh(mesh: &MeshData) -> Option<PreparedMesh> {
    if mesh.indices.is_empty() || mesh.positions.is_empty() {
        return None;
    }
    let n = mesh.positions.len();
    let mut verts: Vec<Vertex> = Vec::with_capacity(n);
    verts.extend((0..n).map(|i| Vertex {
        pos: mesh.positions[i],
        normal: mesh.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]),
        uv: mesh.uvs.get(i).copied().unwrap_or([0.0, 0.0]),
        uv1: mesh.uvs1.get(i).copied().unwrap_or([0.0, 0.0]),
        uv2: mesh.uvs2.get(i).copied().unwrap_or([0.0, 0.0]),
    }));
    let vertex: Vec<u8> = bytemuck::cast_slice(&verts).to_vec();
    drop(verts);
    // Index layout grouped like the renderer's draw sort (kind, texture, normal),
    // so same-state draws are contiguous and merge into one call per frame.
    let mut order: Vec<usize> = (0..mesh.draws.len())
        .filter(|&i| {
            let d = &mesh.draws[i];
            d.index_count > 0 && (d.first_index as usize + d.index_count as usize) <= mesh.indices.len()
        })
        .collect();
    let key = |i: &usize| {
        let d = &mesh.draws[*i];
        if crate::sloppy93_on() && d.kind == crate::DrawKind::Blend { return (d.kind, None, None); } // sloppy93: blend draws keep material order
        (d.kind, d.texture.as_deref().map(str::to_ascii_lowercase), d.normal.as_deref().map(str::to_ascii_lowercase))
    };
    order.sort_by_cached_key(key);
    let total: usize = order.iter().map(|&i| mesh.draws[i].index_count as usize).sum();
    let mut idx: Vec<u32> = Vec::with_capacity(total);
    let mut draws: Vec<Vec<DrawRange>> = vec![Vec::new(); mesh.draws.len()];
    let cell77 = cluster77_m(); // sr1qa77
    for &i in &order {
        let d = &mesh.draws[i];
        let a = d.first_index as usize;
        let src = &mesh.indices[a..a + d.index_count as usize];
        if cell77 > 0.0 && d.kind == crate::DrawKind::Opaque && d.alpha != Some(crate::AlphaMode::Blend) && src.len() >= 3 * CLUSTER77_MIN_TRIS {
            draws[i] = cluster77(d, src, &mesh.positions, cell77, &mut idx);
            continue;
        }
        let mut nd = d.clone();
        nd.first_index = idx.len() as u32;
        idx.extend_from_slice(src);
        draws[i] = vec![nd];
    }
    let (min, max) = mesh.bounds();
    Some(PreparedMesh {
        name: mesh.name.clone(),
        vertex,
        index: bytemuck::cast_slice(&idx).to_vec(),
        draws: draws.into_iter().flatten().collect(),
        min,
        max,
        triangles: mesh.indices.len() / 3,
    })
}

/// sr1qa77 CLUSTER77: big opaque draws (one material over a whole chunk) are split into spatial clusters
/// (triangles sorted into CELL m grid cells, small neighbours merged) with their own bounds, so the per-draw
/// frustum cull and the per-cascade shadow cull (SHSPLIT72 direct path) skip off-screen parts. Visible
/// neighbours stay contiguous in the index buffer and merge back into one draw call (render14 merge_runs).
/// STILWATER_CLUSTER77=<cell m> (0 = old whole draws).
fn cluster77_m() -> f32 {
    static V: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_CLUSTER77").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(CLUSTER77_DEFAULT))
}
const CLUSTER77_DEFAULT: f32 = 32.0; // sr1qa77: default ON (9662: GPU 4.7 -> 3.9 ms at 718,32, shots identical); =0 old
const CLUSTER77_MIN_TRIS: usize = 1024;
/// Smallest cluster (triangles) before neighbours are merged into it.
const CLUSTER77_MERGE_TRIS: usize = 512;

fn cluster77(d: &DrawRange, src: &[u32], pos: &[[f32; 3]], cell: f32, idx: &mut Vec<u32>) -> Vec<DrawRange> {
    let p = |i: u32| Vec3::from(pos.get(i as usize).copied().unwrap_or([0.0; 3]));
    let ntri = src.len() / 3;
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for &i in src { let v = p(i); lo = lo.min(v); hi = hi.max(v); }
    let whole = |idx: &mut Vec<u32>| { let mut nd = d.clone(); nd.first_index = idx.len() as u32; idx.extend_from_slice(src); vec![nd] };
    if !(hi - lo).is_finite() || (hi - lo).max_element() < 2.0 * cell { return whole(idx); }
    // Cell key per triangle (centroid), x-major then z then y.
    let key = |t: usize| -> (i32, i32, i32) {
        let c = (p(src[3 * t]) + p(src[3 * t + 1]) + p(src[3 * t + 2])) / 3.0;
        let q = ((c - lo) / cell).floor();
        (q.x as i32, q.z as i32, q.y as i32)
    };
    let mut tris: Vec<((i32, i32, i32), usize)> = (0..ntri).map(|t| (key(t), t)).collect();
    tris.sort_by_key(|&(k, t)| (k, t));
    let mut out: Vec<DrawRange> = Vec::new();
    let mut s = 0usize;
    while s < tris.len() {
        let mut e = s + 1;
        while e < tris.len() && tris[e].0 == tris[s].0 { e += 1; }
        // merge following cells while this cluster is small
        while e < tris.len() && e - s < CLUSTER77_MERGE_TRIS {
            let k = tris[e].0;
            while e < tris.len() && tris[e].0 == k { e += 1; }
        }
        let first = idx.len() as u32;
        let (mut a, mut b) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for &(_, t) in &tris[s..e] {
            for j in 0..3 { let i = src[3 * t + j]; idx.push(i); let v = p(i); a = a.min(v); b = b.max(v); }
        }
        // pad tiny clusters (a piece of a big surface must not hit the small-detail distance cull)
        let c = (a + b) * 0.5;
        let h = ((b - a) * 0.5).max(Vec3::splat(2.5));
        let mut nd = d.clone();
        nd.first_index = first;
        nd.index_count = idx.len() as u32 - first;
        nd.bounds = Some(((c - h).to_array(), (c + h).to_array()));
        out.push(nd);
        s = e;
    }
    CLUSTER77_N.fetch_add(out.len() as u32, std::sync::atomic::Ordering::Relaxed);
    out
}
pub(crate) static CLUSTER77_N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0); // sr1qa77 diag

/// A mesh being written to the GPU over several frames.
pub struct MeshUpload {
    prepared: PreparedMesh,
    vertex: wgpu::Buffer,
    index: wgpu::Buffer,
    v_at: usize,
    i_at: usize,
    /// perf39: Some = the mesh lives in a shared pool block (byte bases of its ranges + binding info).
    placed: Option<crate::pool39::Placed>,
}

impl MeshUpload {
    pub fn name(&self) -> &str {
        &self.prepared.name
    }
    pub fn done(&self) -> bool {
        self.v_at >= self.prepared.vertex.len() && self.i_at >= self.prepared.index.len()
    }
}

/// A texture being written level by level.
pub struct TextureUpload {
    data: TextureData,
    texture: Option<wgpu::Texture>,
    level: usize,
    /// perf24: rows (block rows for BC) of `level` already written.
    row: u32,
}

impl TextureUpload {
    pub fn name(&self) -> &str {
        &self.data.name
    }
}

fn padded(n: usize) -> u64 {
    (n.max(4) as u64).div_ceil(wgpu::COPY_BUFFER_ALIGNMENT) * wgpu::COPY_BUFFER_ALIGNMENT
}

impl Renderer {
    /// Create the (empty) GPU buffers for a prepared mesh.
    pub fn begin_mesh_upload(&mut self, prepared: PreparedMesh) -> MeshUpload {
        // perf39: sub-allocate from the shared blocks (STILWATER_PERF39_POOL=0 = own buffers).
        if crate::pool39::pool_on()
            && let Some(pl) = self.pool39.place(&self.device, prepared.vertex.len(), prepared.index.len(), size_of::<crate::Vertex>())
        {
            let (vertex, index) = (pl.vbuf.clone(), pl.ibuf.clone());
            return MeshUpload { prepared, vertex, index, v_at: 0, i_at: 0, placed: Some(pl) };
        }
        let mk = |n: usize, usage: wgpu::BufferUsages| {
            self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(&prepared.name),
                size: padded(n),
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let vertex = mk(prepared.vertex.len(), wgpu::BufferUsages::VERTEX);
        let index = mk(prepared.index.len(), wgpu::BufferUsages::INDEX);
        MeshUpload { prepared, vertex, index, v_at: 0, i_at: 0, placed: None }
    }

    /// Write up to `budget` bytes (decremented). True when all bytes are sent.
    pub fn step_mesh_upload(&mut self, up: &mut MeshUpload, budget: &mut usize) -> bool {
        // perf24: bounded steps go through a reused staging belt (queue.write_buffer made a
        // fresh staging allocation per call: sporadic 35-100 ms frames while driving).
        let use_belt = belt_on() && *budget <= BELT_MAX_STEP;
        let mut enc: Option<wgpu::CommandEncoder> = None;
        let t0 = std::time::Instant::now();
        let mut sent = 0usize;
        let (vb, ib) = up.placed.as_ref().map_or((0, 0), |p| (p.v_byte, p.i_byte)); // perf39: pool bases
        for (src, buf, at, base) in [
            (&up.prepared.vertex, &up.vertex, &mut up.v_at, vb),
            (&up.prepared.index, &up.index, &mut up.i_at, ib),
        ] {
            while *at < src.len() && *budget > 0 {
                // Whole multiples of 4 bytes (COPY_BUFFER_ALIGNMENT); the
                // sources are u32/f32 arrays so their lengths are too.
                let n = (*budget).max(4096).min(src.len() - *at) & !3;
                let n = if n == 0 { src.len() - *at } else { n };
                match (use_belt, wgpu::BufferSize::new(n as u64)) {
                    _ if crate::upring176::on() => self.upload_buffer176(buf, base + *at as u64, &src[*at..*at + n]), // world176 #314
                    (true, Some(size)) if n % 4 == 0 => {
                        let device = self.device.clone();
                        let belt = self.upload_belt.get_or_insert_with(|| wgpu::util::StagingBelt::new(device, BELT_CHUNK));
                        let e = enc.get_or_insert_with(|| self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("perf24 upload") }));
                        belt.write_buffer(e, buf, base + *at as u64, size).slice(..).copy_from_slice(&src[*at..*at + n]);
                        belt_mark148(n as u64); // mem148
                    }
                    _ => self.queue.write_buffer(buf, base + *at as u64, &src[*at..*at + n]),
                }
                *at += n;
                sent += n;
                *budget = budget.saturating_sub(n);
            }
        }
        if let Some(e) = enc
            && let Some(belt) = self.upload_belt.as_mut()
        {
            belt.finish();
            self.queue.submit(Some(e.finish()));
            belt.recall();
        }
        let ms = t0.elapsed().as_secs_f32() * 1000.0;
        if ms > 8.0 {
            log::warn!("perf24: mesh upload step {} {:.1} MB took {ms:.1} ms (belt {use_belt})", up.prepared.name, sent as f32 / 1048576.0);
        }
        up.done()
    }

    /// Resolve draws (textures must be resident now) and hand out the mesh.
    pub fn finish_mesh_upload(&mut self, up: MeshUpload) -> Option<GpuMesh> {
        let MeshUpload { prepared: p, vertex, index, placed, .. } = up;
        let mut draws = self.resolve_draws(&p.name, &p.draws, p.min, p.max);
        if draws.is_empty() {
            return None;
        }
        draws.sort_by_key(|d| if crate::sloppy93_on() && d.kind == crate::DrawKind::Blend { (d.kind, 0, 0) } else { (d.kind, Arc::as_ptr(&d.texture) as usize, Arc::as_ptr(&d.normal) as usize) }); // sloppy93
        // perf39: pooled -> draws index the shared buffer (first + offset, base_vertex in the draw call).
        let (block, base_vertex, alloc) = match placed {
            Some(pl) => {
                for d in draws.iter_mut() { d.first += pl.first_index; }
                (pl.block, pl.base_vertex, Some(pl.alloc))
            }
            None => (crate::pool39::unique_id(), 0, None),
        };
        Some(GpuMesh { vertex, index, draws, min: p.min, max: p.max, triangles: p.triangles, bytes: p.vertex.len() + p.index.len(), block, base_vertex, _alloc: alloc, shbundle: Default::default() }) // perf40
    }

    /// Start a texture upload. A live cached texture of the same name is
    /// returned at once (`Ok`), like [`Renderer::upload_texture`].
    pub fn begin_texture_upload(&mut self, data: TextureData) -> Result<Arc<GpuTexture>, TextureUpload> {
        let key = crate::texture_key(&data.name);
        if let Some(t) = self.textures.get(&key).and_then(Weak::upgrade) {
            return Ok(t);
        }
        if !crate::texture_valid(&data, self.bc_supported) {
            return Ok(self.upload_texture(&data)); // checker path, tiny
        }
        Err(TextureUpload { data, texture: None, level: 0, row: 0 })
    }

    /// world176 #314: an overlay (HUD) texture in pieces over several frames; the old one stays on screen until the last piece is in.
    pub fn begin_overlay_upload176(&self, data: TextureData) -> TextureUpload {
        TextureUpload { data, texture: None, level: 0, row: 0 }
    }
    /// About `budget` bytes. True = done, the texture is in use now.
    pub fn step_overlay_upload176(&mut self, up: &mut TextureUpload, budget: usize) -> bool {
        if !crate::texture_valid(&up.data, self.bc_supported) {
            self.upload_overlay_texture(&up.data);
            return true;
        }
        if up.texture.is_none() {
            up.texture = Some(crate::new_gpu_texture(&self.device, &up.data));
            return false; // creating it is this frame's work
        }
        let Some(tex) = up.texture.as_ref() else { return false };
        let ring = if crate::upring176::on() { self.upring176.lock().ok().and_then(|mut r| r.write_band(&self.device, &self.queue, tex, &up.data, up.level, up.row, budget)) } else { None };
        match ring.or_else(|| write_level_band(&self.queue, tex, &up.data, up.level, up.row, budget)) {
            Some((rows, _, false)) => up.row += rows,
            Some((_, _, true)) => { up.level += 1; up.row = 0; }
            None => { crate::write_texture_level(&self.queue, tex, &up.data, up.level); up.level += 1; up.row = 0; }
        }
        if up.level < up.data.levels.len() { return false; }
        if let Some(t) = up.texture.take() { self.finish_overlay176(t, &up.data); }
        true
    }

    /// Write mip levels while `budget` lasts (at least one level per call).
    /// Returns the texture (now in the cache) when complete.
    pub fn step_texture_upload(&mut self, up: &mut TextureUpload, budget: &mut usize) -> Option<Arc<GpuTexture>> {
        // Another upload of the same name may have finished meanwhile.
        let key = crate::texture_key(&up.data.name);
        if let Some(t) = self.textures.get(&key).and_then(Weak::upgrade) {
            return Some(t);
        }
        let (t175, l175) = (std::time::Instant::now(), up.level); // world175: timing split (log only, > 8 ms)
        if up.texture.is_none() {
            up.texture = Some(crate::new_gpu_texture(&self.device, &up.data));
            *budget = budget.saturating_sub(TEXTURE_OVERHEAD);
        }
        let c175 = t175.elapsed().as_secs_f32() * 1000.0; // world175
        let p175 = Probe175::start(); // world175
        // Smallest levels first is pointless; write from level 0, at least one.
        let mut wrote = false;
        let mut enc = tex_belt_on().then(|| self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("perf24 tex") })); // perf24
        while up.level < up.data.levels.len() && (*budget > 0 || !wrote) {
            let tex = up.texture.as_ref().unwrap();
            if crate::upring176::on() && let Ok(mut r) = self.upring176.lock() // world176 #314
                && let Some(n) = r.write_band(&self.device, &self.queue, tex, &up.data, up.level, up.row, *budget)
            {
                *budget = budget.saturating_sub(n.1);
                up.row += n.0;
                if n.2 { up.level += 1; up.row = 0; }
                wrote = true;
                continue;
            }
            let via_belt = up.row == 0 && match enc.as_mut() { Some(e) => self.belt_texture_level(e, tex, &up.data, up.level), None => false }; // perf24
            if via_belt {
                *budget = budget.saturating_sub(up.data.levels[up.level].len());
                up.level += 1;
            } else if let Some(n) = write_level_band(&self.queue, tex, &up.data, up.level, up.row, *budget) {
                // perf24: a big level goes up in row bands of ~budget bytes (one 16 MB
                // queue.write_texture = one 16 MB staging allocation = 80-130 ms w.tex frames).
                *budget = budget.saturating_sub(n.1);
                up.row += n.0;
                if n.2 {
                    up.level += 1;
                    up.row = 0;
                }
            } else {
                crate::write_texture_level(&self.queue, tex, &up.data, up.level);
                *budget = budget.saturating_sub(up.data.levels[up.level].len());
                up.level += 1;
                up.row = 0;
            }
            wrote = true;
        }
        if let Some(e) = enc {
            self.belt_submit(e); // perf24
        }
        let w175 = t175.elapsed().as_secs_f32() * 1000.0; // world175
        if let Some(p) = p175 { p.end(&self.device, "texstep write", &up.data.name); }
        if w175 > 8.0 { log::warn!("world175 texstep {} {}x{} {:?} create {c175:.1} write {:.1} ms (levels {l175}..{}, row {})", up.data.name, up.data.width, up.data.height, up.data.format, w175 - c175, up.level, up.row); }
        if up.level < up.data.levels.len() {
            return None;
        }
        let texture = up.texture.take().unwrap();
        let t = crate::finish_texture(&self.device, &self.texture_layout, crate::samp176::own(&self.sampler), texture, &up.data);
        self.textures.insert(key, Arc::downgrade(&t));
        self.tex_epoch = self.tex_epoch.wrapping_add(1); // tex29
        Some(t)
    }
}

/// perf24: write rows `row..` of mip `level` (at most ~`budget` bytes, at least one row).
/// Returns (rows written, bytes, level complete); None = data not row-addressable (caller
/// writes the whole level).
fn write_level_band(queue: &wgpu::Queue, tex: &wgpu::Texture, data: &TextureData, level: usize, row: u32, budget: usize) -> Option<(u32, usize, bool)> {
    let bytes = data.levels.get(level)?;
    let (w, h) = crate::level_dims(data, level as u32);
    let unit = data.format.unit_bytes() as u32;
    let block = data.format.is_block();
    let (pw, bpr, rows, rh) = if block { (w.div_ceil(4) * 4, w.div_ceil(4) * unit, h.div_ceil(4), 4) } else { (w, w * unit, h, 1) };
    if bpr == 0 || rows == 0 || row >= rows || bytes.len() != bpr as usize * rows as usize {
        return None;
    }
    let band = ((budget.max(64 * 1024) / bpr as usize) as u32).clamp(1, rows - row);
    let a = row as usize * bpr as usize;
    let b = (row + band) as usize * bpr as usize;
    queue.write_texture(
        wgpu::TexelCopyTextureInfo { texture: tex, mip_level: level as u32, origin: wgpu::Origin3d { x: 0, y: row * rh, z: 0 }, aspect: wgpu::TextureAspect::All },
        &bytes[a..b],
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bpr), rows_per_image: None },
        wgpu::Extent3d { width: pw, height: band * rh, depth_or_array_layers: 1 },
    );
    Some((band, b - a, row + band >= rows))
}

impl Renderer {
    /// mem148 HEAP148 diag (STILWATER_HEAP148=1): every 5 s the wgpu allocator report (sub-allocated GPU memory by label).
    pub(crate) fn gpu_report148(&self) {
        { // world176 diag
            static P: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            static L: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            if *P.get_or_init(|| std::env::var("STILWATER_UPROBE175").is_ok_and(|v| v.trim() == "2")) && belt_now148() >= L.load(std::sync::atomic::Ordering::Relaxed) + 500 {
                L.store(belt_now148(), std::sync::atomic::Ordering::Relaxed);
                log::info!("upmem176: {}", crate::upring176::blocks(&self.device));
            }
        }
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ON.get_or_init(|| std::env::var("STILWATER_HEAP148").is_ok_and(|v| v.trim() == "1")) {
            return;
        }
        static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let now = belt_now148();
        if now.saturating_sub(LAST.load(std::sync::atomic::Ordering::Relaxed)) < 5000 {
            return;
        }
        LAST.store(now, std::sync::atomic::Ordering::Relaxed);
        let Some(r) = self.device.generate_allocator_report() else {
            log::info!("gpu148: no allocator report");
            return;
        };
        let mut by: std::collections::HashMap<String, (u64, u32)> = std::collections::HashMap::new();
        for a in &r.allocations {
            let k: String = a.name.chars().take(14).collect();
            let e = by.entry(k).or_default();
            e.0 += a.size;
            e.1 += 1;
        }
        let mut v: Vec<_> = by.into_iter().collect();
        v.sort_by(|a, b| b.1.0.cmp(&a.1.0));
        let mut s = format!(
            "gpu148 allocator: allocated {:.0} MB reserved {:.0} MB in {} blocks, {} allocations | private {:.0} MB |",
            r.total_allocated_bytes as f64 / 1048576.0,
            r.total_reserved_bytes as f64 / 1048576.0,
            r.blocks.len(),
            r.allocations.len(),
            private_mb148()
        );
        for (k, (b, n)) in v.iter().take(12) {
            s += &format!(" '{k}'={:.0}MB/{n}", *b as f64 / 1048576.0);
        }
        log::info!("{s}");
    }

    /// mem148 BELTTRIM148: once a frame (apply70): drop the staging belt after BELT_IDLE148_MS without use.
    pub(crate) fn belt_trim148(&mut self) {
        if self.upload_belt.is_none() || !belttrim148_on() {
            return;
        }
        let idle = belt_now148().saturating_sub(BELT_USE148.load(std::sync::atomic::Ordering::Relaxed));
        if idle < BELT_IDLE148_MS {
            return;
        }
        let _ = self.device.poll(wgpu::PollType::Poll);
        let a = private_mb148();
        self.upload_belt = None;
        let _ = self.device.poll(wgpu::PollType::Poll);
        let b = private_mb148();
        let mb = BELT_BYTES148.swap(0, std::sync::atomic::Ordering::Relaxed) as f64 / 1048576.0;
        log::info!("belttrim148: staging belt dropped after {idle} ms idle ({mb:.0} MB went through it), proc private {a:.0} -> {b:.0} MB");
    }

    /// perf24: finish the belt's writes recorded in `enc` and submit them.
    fn belt_submit(&mut self, enc: wgpu::CommandEncoder) {
        match self.upload_belt.as_mut() {
            Some(belt) => {
                belt.finish();
                self.queue.submit(Some(enc.finish()));
                belt.recall();
                // load63: let finished staging chunks map back (non-blocking). Without a poll during a long
                // load frame the belt never reclaims a chunk and allocates a fresh mapped buffer per 4 MB.
                static POLL63: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
                if *POLL63.get_or_init(|| std::env::var("STILWATER_LOAD63").map_or(true, |v| v.trim() != "0")) { let _ = self.device.poll(wgpu::PollType::Poll); }
            }
            None => {
                self.queue.submit(Some(enc.finish()));
            }
        }
    }

    /// perf24: copy one mip level through the reused staging belt (rows padded to 256
    /// bytes). false = not written (caller falls back to queue.write_texture).
    fn belt_texture_level(&mut self, enc: &mut wgpu::CommandEncoder, tex: &wgpu::Texture, data: &TextureData, level: usize) -> bool {
        let Some(bytes) = data.levels.get(level) else { return false };
        let (w, h) = crate::level_dims(data, level as u32);
        let unit = data.format.unit_bytes() as u32;
        let (pw, ph, bpr, rows) = if data.format.is_block() {
            (w.div_ceil(4) * 4, h.div_ceil(4) * 4, w.div_ceil(4) * unit, h.div_ceil(4))
        } else {
            (w, h, w * unit, h)
        };
        if bpr == 0 || rows == 0 || bytes.len() != (bpr as usize) * (rows as usize) {
            return false;
        }
        let pbpr = bpr.div_ceil(256) * 256;
        let (Some(size), Some(align)) = (wgpu::BufferSize::new(pbpr as u64 * rows as u64), wgpu::BufferSize::new(256)) else { return false };
        let device = self.device.clone();
        let belt = self.upload_belt.get_or_insert_with(|| wgpu::util::StagingBelt::new(device, BELT_CHUNK));
        let slice = belt.allocate(size, align);
        belt_mark148(size.get()); // mem148
        {
            let mut view = slice.get_mapped_range_mut();
            if pbpr == bpr {
                view.slice(..).copy_from_slice(bytes);
            } else {
                let (p, b) = (pbpr as usize, bpr as usize);
                for r in 0..rows as usize {
                    view.slice(r * p..r * p + b).copy_from_slice(&bytes[r * b..(r + 1) * b]);
                }
            }
        }
        enc.copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo { buffer: slice.buffer(), layout: wgpu::TexelCopyBufferLayout { offset: slice.offset(), bytes_per_row: Some(pbpr), rows_per_image: None } },
            wgpu::TexelCopyTextureInfo { texture: tex, mip_level: level as u32, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::Extent3d { width: pw, height: ph, depth_or_array_layers: 1 },
        );
        true
    }

    /// perf24: whole-texture upload through the belt (Renderer::upload_texture). None = use the
    /// old path (belt off / data the checker path handles).
    pub(crate) fn belt_create_texture(&mut self, data: &TextureData) -> Option<Arc<GpuTexture>> {
        if crate::upring176::on() && crate::texture_valid(data, self.bc_supported) { // world176 #314
            let texture = crate::new_gpu_texture(&self.device, data);
            for level in 0..data.levels.len() {
                let mut row = 0;
                loop {
                    let n = self.upring176.lock().ok().and_then(|mut r| r.write_band(&self.device, &self.queue, &texture, data, level, row, usize::MAX));
                    match n { Some((_, _, true)) => break, Some((k, _, false)) => row += k, None => { crate::write_texture_level(&self.queue, &texture, data, level); break; } }
                }
            }
            return Some(crate::finish_texture(&self.device, &self.texture_layout, crate::samp176::own(&self.sampler), texture, data));
        }
        if !tex_belt_on() || !crate::texture_valid(data, self.bc_supported) {
            return None;
        }
        let t0 = std::time::Instant::now(); // perf147 TEXT147: split timing (log only, > 8 ms)
        let texture = crate::new_gpu_texture(&self.device, data);
        let t1 = t0.elapsed().as_secs_f32() * 1000.0;
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("perf24 tex") });
        for level in 0..data.levels.len() {
            if !self.belt_texture_level(&mut enc, &texture, data, level) {
                crate::write_texture_level(&self.queue, &texture, data, level);
            }
        }
        let t2 = t0.elapsed().as_secs_f32() * 1000.0;
        self.belt_submit(enc);
        let t3 = t0.elapsed().as_secs_f32() * 1000.0;
        let out = crate::finish_texture(&self.device, &self.texture_layout, crate::samp176::own(&self.sampler), texture, data);
        let t4 = t0.elapsed().as_secs_f32() * 1000.0;
        if t4 > 8.0 {
            log::warn!("perf147 TEXT147: belt texture {} split create {:.1} levels {:.1} submit+poll {:.1} view+bind {:.1} ms", data.name, t1, t2 - t1, t3 - t2, t4 - t3);
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DrawKind, MeshData};

    fn mesh() -> MeshData {
        MeshData {
            name: "t".into(),
            positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]],
            indices: vec![0, 1, 2, 1, 3, 2, 0, 2, 3],
            draws: vec![
                DrawRange { first_index: 0, index_count: 3, texture: Some("b.tga".into()), ..Default::default() },
                DrawRange { first_index: 3, index_count: 3, texture: Some("a.tga".into()), ..Default::default() },
                DrawRange { first_index: 6, index_count: 3, texture: Some("B.TGA".into()), kind: DrawKind::Opaque, ..Default::default() },
                DrawRange { first_index: 6, index_count: 99, texture: Some("bad".into()), ..Default::default() },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn prepared_sizes_and_order() {
        let p = prepare_mesh(&mesh()).unwrap();
        assert_eq!(p.vertex.len(), 4 * size_of::<Vertex>());
        assert_eq!(p.index.len(), 9 * 4);
        // out-of-range draw dropped, original order kept, a.tga first in the buffer,
        // the two b.tga ranges contiguous.
        assert_eq!(p.draws.len(), 3);
        assert_eq!(p.draws[1].first_index, 0);
        assert_eq!(p.draws[0].first_index, 3);
        assert_eq!(p.draws[2].first_index, 6);
        let idx: &[u32] = bytemuck::cast_slice(&p.index);
        assert_eq!(idx, &[1, 3, 2, 0, 1, 2, 0, 2, 3]);
    }

    #[test]
    fn empty_mesh_is_none() {
        assert!(prepare_mesh(&MeshData::default()).is_none());
    }
}
