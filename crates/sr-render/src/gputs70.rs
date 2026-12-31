// SPDX-License-Identifier: Apache-2.0
//! perfgpu70: GPU timestamps per frame section (STILWATER_GPUTS70=1, needs TIMESTAMP_QUERY).
//! Markers (empty compute passes with a beginning-of-pass timestamp):
//! 0 frame start, 1-3 after sun cascade 0/1/2, 4 main encoder start, 5 after world pass, 6 after post, 7 after overlay.
//! Every ~120 read frames logs 'gputs70 avg ms: c0 .. c1 .. c2 .. gap .. world .. post .. overlay .. total ..' (+ command counts).
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

pub(crate) const N: u32 = 8;
const SLOTS: usize = 4;
const NAMES: [&str; 7] = ["c0", "c1", "c2", "gap", "world", "post", "overlay"];

pub(crate) fn on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_GPUTS70").as_deref() == Ok("1"))
}

pub(crate) fn features(adapter: &wgpu::Adapter) -> wgpu::Features {
    if on() { adapter.features() & wgpu::Features::TIMESTAMP_QUERY } else { wgpu::Features::empty() }
}

/// perfgpu70: last averaged GPU ms [shadow (3 cascades), world, post, overlay, total] (0 until the first window is read).
static LAST: Mutex<[f32; 5]> = Mutex::new([0.0; 5]);
pub fn last_gpu_ms() -> [f32; 5] { *LAST.lock().unwrap() }

struct Acc { sum: [f64; 8], n: u32, cmds: [u64; 8] }

pub(crate) struct GpuTs70 {
    qs: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    read: Vec<(wgpu::Buffer, Arc<AtomicU8>)>, // 0 free, 1 copy recorded, 2 map pending, 3 ready
    period: f32,
    acc: Mutex<Acc>,
}

impl GpuTs70 {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Self> {
        if !on() { return None; }
        if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) { log::warn!("gputs70: TIMESTAMP_QUERY unsupported"); return None; }
        let qs = device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("gputs70"), ty: wgpu::QueryType::Timestamp, count: N });
        let size = N as u64 * 8;
        let resolve = device.create_buffer(&wgpu::BufferDescriptor { label: Some("gputs70 resolve"), size, usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false });
        let read = (0..SLOTS).map(|_| (device.create_buffer(&wgpu::BufferDescriptor { label: Some("gputs70 read"), size, usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false }), Arc::new(AtomicU8::new(0)))).collect();
        log::info!("gputs70: GPU timestamps on (period {} ns)", queue.get_timestamp_period());
        Some(Self { qs, resolve, read, period: queue.get_timestamp_period(), acc: Mutex::new(Acc { sum: [0.0; 8], n: 0, cmds: [0; 8] }) })
    }

    pub(crate) fn mark(&self, enc: &mut wgpu::CommandEncoder, i: u32) {
        let _ = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("gputs70"),
            timestamp_writes: Some(wgpu::ComputePassTimestampWrites { query_set: &self.qs, beginning_of_pass_write_index: Some(i), end_of_pass_write_index: None }),
        });
    }

    /// Last marker + resolve + copy into a free read slot (skipped when all slots are busy).
    pub(crate) fn finish(&self, enc: &mut wgpu::CommandEncoder) {
        self.mark(enc, N - 1);
        if let Some((buf, st)) = self.read.iter().find(|s| s.1.load(Ordering::Acquire) == 0) {
            enc.resolve_query_set(&self.qs, 0..N, &self.resolve, 0);
            enc.copy_buffer_to_buffer(&self.resolve, 0, buf, 0, N as u64 * 8);
            st.store(1, Ordering::Release);
        }
    }

    /// After queue.submit: map the slots copied this frame; read finished ones.
    pub(crate) fn after_submit(&self, device: &wgpu::Device) {
        for (buf, st) in &self.read {
            if st.load(Ordering::Acquire) == 1 {
                st.store(2, Ordering::Release);
                let s2 = st.clone();
                buf.slice(..).map_async(wgpu::MapMode::Read, move |r| s2.store(if r.is_ok() { 3 } else { 0 }, Ordering::Release));
            }
        }
        let _ = device.poll(wgpu::PollType::Poll);
        for (buf, st) in &self.read {
            if st.load(Ordering::Acquire) != 3 { continue; }
            let t: Vec<u64> = { let v = buf.slice(..).get_mapped_range(); v.chunks_exact(8).map(|c| u64::from_le_bytes(c.try_into().unwrap())).collect() };
            buf.unmap();
            st.store(0, Ordering::Release);
            let ms = |a: u64, b: u64| (b.saturating_sub(a) as f64) * self.period as f64 / 1.0e6;
            let mut a = self.acc.lock().unwrap();
            // cascades that were not drawn (shadows off / sun down) leave stale stamps: clamp each step to >= previous
            let mut tt = t.clone();
            for i in 1..N as usize { if tt[i] < tt[i - 1] || tt[i] > tt[N as usize - 1] { tt[i] = tt[i - 1]; } }
            for i in 0..7 { a.sum[i] += ms(tt[i], tt[i + 1]); }
            a.sum[7] += ms(tt[0], tt[7]);
            let c = crate::last_cmds();
            for i in 0..8 { a.cmds[i] += c[i] as u64; }
            a.n += 1;
            if a.n >= 120 {
                let n = a.n as f64;
                let avg: Vec<f32> = a.sum.iter().map(|s| (s / n) as f32).collect();
                let mut line = String::new();
                for i in 0..7 { line += &format!(" {} {:.2}", NAMES[i], avg[i]); }
                let cm: Vec<u64> = a.cmds.iter().map(|v| v / a.n as u64).collect();
                let ph = if crate::gfx70::ab70_on() { if crate::gfx70::ab70_b() { " AB=B" } else { " AB=A" } } else { "" };
                crate::gfx70::ab70_set(crate::gfx70::ab70_on() && !crate::gfx70::ab70_b()); // perfgpu70: flip A/B each window
                log::info!("gputs70{ph} avg ms:{line} total {:.2} ({} frames) | cmds wmesh {} wtex {} wnrm {} wdraw {} einst {} etex {} edraw {} shdraw {}", avg[7], a.n, cm[0], cm[1], cm[2], cm[3], cm[4], cm[5], cm[6], cm[7]);
                log::info!("{}{ph}", cpu71_take()); // perf71: CPU split of the same window
                *LAST.lock().unwrap() = [avg[0] + avg[1] + avg[2], avg[4], avg[5], avg[6], avg[7]];
                a.sum = [0.0; 8];
                a.cmds = [0; 8];
                a.n = 0;
            }
        }
    }
}

/// perf71: CPU split of the renderer per frame, averaged: [prep(entities), acquire, cull(globals+cull+bucket), shadow record,
/// main record, post+overlay record, finish, join, submit, present(wait), render total, draws, tris(k), frames]. With GPU
/// stamps the line is printed together with the gputs70 line (same window, A/B phase), else every 240 frames.
static CPU71: Mutex<([f64; 13], u32)> = Mutex::new(([0.0; 13], 0));
pub(crate) fn cpu71(with_gpu: bool, st: &crate::FrameStats) {
    if !on() { return; }
    let r = crate::last_cpu_ms();
    let e = crate::last_enc_ms();
    let cull = crate::CULL71.with(|c| c.get());
    let v = [r[0], r[1], cull, e[0], e[1], e[2], e[3], e[4], r[3], r[4], r.iter().sum::<f32>(), st.draw_calls as f32, st.triangles as f32 / 1000.0];
    let n = {
        let mut a = CPU71.lock().unwrap();
        for i in 0..13 { a.0[i] += v[i] as f64; }
        a.1 += 1;
        a.1
    };
    if !with_gpu && n >= 240 { log::info!("{}", cpu71_take()); }
}
/// perf71: shadow diag sums [bundle tris c0..c2, per-draw-culled tris c0..c2].
static SH71: Mutex<[f64; 6]> = Mutex::new([0.0; 6]);
pub(crate) fn sh71_add(ci: usize, bundle_tris: u32, draw_tris: u32) {
    if ci > 2 { return; }
    let mut s = SH71.lock().unwrap();
    s[ci] += bundle_tris as f64;
    s[3 + ci] += draw_tris as f64;
}
/// perf71: the averaged CPU line since the last call (resets).
pub(crate) fn cpu71_take() -> String {
    let mut a = CPU71.lock().unwrap();
    let n = a.1.max(1) as f64;
    let sh = { let mut s = SH71.lock().unwrap(); let v = *s; *s = [0.0; 6]; v };
    let x: Vec<f64> = a.0.iter().map(|s| s / n).collect();
    let line = format!("cpu71 avg ms: prep {:.2} acquire {:.2} cull {:.2} shadow {:.2} main {:.2} post {:.2} finish {:.2} join {:.2} submit {:.2} present {:.2} | render {:.2} ({} frames) draws {:.0} ktris {:.0}",
        x[0], x[1], x[2], x[3], x[4], x[5], x[6], x[7], x[8], x[9], x[10], a.1, x[11], x[12])
        + &format!(" | sh71 ktris bundle/drawcull c0 {:.0}/{:.0} c1 {:.0}/{:.0} c2 {:.0}/{:.0}", sh[0] / n / 1e3, sh[3] / n / 1e3, sh[1] / n / 1e3, sh[4] / n / 1e3, sh[2] / n / 1e3, sh[5] / n / 1e3);
    *a = ([0.0; 13], 0);
    line
}
