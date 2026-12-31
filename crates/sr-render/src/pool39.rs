// SPDX-License-Identifier: Apache-2.0
//! perf39: shared vertex/index buffer blocks for streamed world meshes.
//!
//! Every world chunk part used to own its vertex + index buffer, and the main pass draws in
//! texture order, so ~2000 of ~2400 world draws per frame re-bound a vertex AND an index buffer
//! (qa19_3891 counters). Parts are now sub-allocated from a few big blocks: draws of parts in the
//! same block share the binding (`GpuMesh::block`) and use `base_vertex` / an index offset. Same
//! triangles, same draw order -> same picture. `STILWATER_PERF39_POOL=0` = old (own buffers).
//!
//! Freed ranges are reused by later uploads; the reuse is safe because `queue.write_buffer` /
//! staging-belt copies run in queue order after the frames that read the old data.

use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Vertex units (one `Vertex`) per default block (64 MiB at 48 B).
const BLOCK_VERTS: u64 = 64 * 1024 * 1024 / 48;
/// Index units (u32) per default block (32 MiB).
const BLOCK_INDICES: u64 = 8 * 1024 * 1024;

static NEXT_ID: AtomicUsize = AtomicUsize::new(1 << 40);
/// A binding key no pool block uses (meshes with their own buffers).
pub(crate) fn unique_id() -> usize { NEXT_ID.fetch_add(1, Ordering::Relaxed) }

/// perf40: STILWATER_PERF40_BIGPOOL (default on): one 256 MiB vertex + 128 MiB index block (= the
/// downlevel max_buffer_size) instead of 64 + 32 MiB, so the whole streamed city fits one block and
/// world VB/IB rebinds drop to ~0. Same VRAM as the 4 old blocks the junction needed. =0 = old.
fn bigpool_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_PERF40_BIGPOOL").as_deref() != Ok("0"))
}

pub(crate) fn pool_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_PERF39_POOL").as_deref() != Ok("0"))
}

/// First-fit free list over `[0, size)` in units; ranges kept sorted and coalesced.
#[derive(Debug)]
pub(crate) struct FreeList { free: Vec<(u64, u64)> }

impl FreeList {
    pub(crate) fn new(size: u64) -> Self { Self { free: vec![(0, size)] } }
    pub(crate) fn alloc(&mut self, n: u64) -> Option<u64> {
        let n = n.max(1);
        let i = self.free.iter().position(|&(_, len)| len >= n)?;
        let (start, len) = self.free[i];
        if len == n { self.free.remove(i); } else { self.free[i] = (start + n, len - n); }
        Some(start)
    }
    pub(crate) fn release(&mut self, start: u64, n: u64) {
        let n = n.max(1);
        let i = self.free.partition_point(|&(s, _)| s < start);
        self.free.insert(i, (start, n));
        if i + 1 < self.free.len() && self.free[i].0 + self.free[i].1 == self.free[i + 1].0 {
            self.free[i].1 += self.free[i + 1].1;
            self.free.remove(i + 1);
        }
        if i > 0 && self.free[i - 1].0 + self.free[i - 1].1 == self.free[i].0 {
            self.free[i - 1].1 += self.free[i].1;
            self.free.remove(i);
        }
    }
    #[cfg(test)]
    fn total(&self) -> u64 { self.free.iter().map(|r| r.1).sum() }
}

struct Lists { v: FreeList, i: FreeList }

struct Block {
    id: usize,
    vbuf: wgpu::Buffer,
    ibuf: wgpu::Buffer,
    lists: Arc<Mutex<Lists>>,
}

/// One mesh's ranges in a block; frees them on drop.
pub struct Alloc {
    lists: Arc<Mutex<Lists>>,
    v: (u64, u64),
    i: (u64, u64),
}

impl Drop for Alloc {
    fn drop(&mut self) {
        if let Ok(mut l) = self.lists.lock() {
            l.v.release(self.v.0, self.v.1);
            l.i.release(self.i.0, self.i.1);
        }
    }
}

/// Where a mesh lives in the pool.
pub(crate) struct Placed {
    pub vbuf: wgpu::Buffer,
    pub ibuf: wgpu::Buffer,
    pub block: usize,
    /// Byte offsets of the mesh's vertex / index data.
    pub v_byte: u64,
    pub i_byte: u64,
    /// `base_vertex` for draws, first-index offset (in indices).
    pub base_vertex: i32,
    pub first_index: u32,
    pub alloc: Alloc,
}

#[derive(Default)]
pub(crate) struct Pool { blocks: Vec<Block> }

impl Pool {
    /// Place `vbytes` of vertices (stride `stride`) and `ibytes` of u32 indices.
    pub(crate) fn place(&mut self, device: &wgpu::Device, vbytes: usize, ibytes: usize, stride: usize) -> Option<Placed> {
        self.place_sized(device, vbytes, ibytes, stride, None)
    }

    /// perf40: `block` = Some((vertex bytes, index bytes)) per new block (entity pools: smaller blocks).
    pub(crate) fn place_sized(&mut self, device: &wgpu::Device, vbytes: usize, ibytes: usize, stride: usize, block: Option<(u64, u64)>) -> Option<Placed> {
        if stride == 0 || stride % 4 != 0 || vbytes % stride != 0 || ibytes % 4 != 0 { return None; }
        let (nv, ni) = ((vbytes / stride) as u64, (ibytes / 4) as u64);
        let try_block = |b: &Block| -> Option<(u64, u64)> {
            let mut l = b.lists.lock().ok()?;
            let v = l.v.alloc(nv)?;
            match l.i.alloc(ni) { Some(i) => Some((v, i)), None => { l.v.release(v, nv); None } }
        };
        let mut hit = None;
        for (bi, b) in self.blocks.iter().enumerate() {
            if let Some(r) = try_block(b) { hit = Some((bi, r)); break; }
        }
        if hit.is_none() {
            let max = device.limits().max_buffer_size;
            let (bv0, bi0) = if let Some((vb, ib)) = block { // perf40: entity pool
                ((vb.min(max) / stride as u64).max(1), (ib.min(max) / 4).max(1))
            } else if bigpool_on() { // perf40
                ((max.min(256 << 20) / stride as u64).max(BLOCK_VERTS), (max.min(128 << 20) / 4).max(BLOCK_INDICES))
            } else { (BLOCK_VERTS, BLOCK_INDICES) };
            let (bv, bi) = (bv0.max(nv), bi0.max(ni));
            if bv * stride as u64 > max || bi * 4 > max { return None; }
            let mk = |label: &str, size: u64, usage: wgpu::BufferUsages| device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label), size, usage: usage | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false, // dir170: + COPY_SRC (replay clip mesh readback)
            });
            let b = Block {
                id: unique_id(),
                vbuf: mk("perf39 pool vertices", bv * stride as u64, wgpu::BufferUsages::VERTEX),
                ibuf: mk("perf39 pool indices", bi * 4, wgpu::BufferUsages::INDEX),
                lists: Arc::new(Mutex::new(Lists { v: FreeList::new(bv), i: FreeList::new(bi) })),
            };
            let r = try_block(&b)?;
            self.blocks.push(b);
            log::info!("perf39 pool: block {} ({} MB vertices, {} MB indices)", self.blocks.len(), bv * stride as u64 >> 20, bi * 4 >> 20);
            hit = Some((self.blocks.len() - 1, r));
        }
        let (bi, (v, i)) = hit?;
        let b = &self.blocks[bi];
        Some(Placed {
            vbuf: b.vbuf.clone(),
            ibuf: b.ibuf.clone(),
            block: b.id,
            v_byte: v * stride as u64,
            i_byte: i * 4,
            base_vertex: i32::try_from(v).ok()?,
            first_index: u32::try_from(i).ok()?,
            alloc: Alloc { lists: b.lists.clone(), v: (v, nv), i: (i, ni) },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::FreeList;

    #[test]
    fn perf39_freelist_alloc_free_coalesce() {
        let mut f = FreeList::new(100);
        let a = f.alloc(10).unwrap();
        let b = f.alloc(20).unwrap();
        let c = f.alloc(30).unwrap();
        assert_eq!((a, b, c), (0, 10, 30));
        f.release(b, 20);
        assert_eq!(f.alloc(15), Some(10)); // first fit reuses the hole
        f.release(10, 15);
        f.release(a, 10);
        f.release(c, 30);
        assert_eq!(f.total(), 100);
        assert_eq!(f.free.len(), 1); // fully coalesced
        assert_eq!(f.alloc(101), None);
        assert_eq!(f.alloc(100), Some(0));
    }
}
