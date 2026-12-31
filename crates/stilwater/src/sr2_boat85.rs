// SPDX-License-Identifier: Apache-2.0
//! boat85 (session 85): MID RING of full SR2 city chunks (STILWATER_BOAT85, notes docs/agent_notes/boat85.md).
//!
//! Past the 310 m full-detail ring every district was drawn as its `_al` LOD only (retail always-loaded ground shell:
//! sr2-al-ground-* shaders, no building detail, no windows) -> the city seen from the tss01 boat looked like flat boxes.
//! Here districts between the near radius and STILWATER_BOAT85_MID (default 900 m) get their FULL chunk too, but:
//!  - read + decode + texture decode on a worker thread (no sync freeze); the main thread only uploads (1 chunk / frame),
//!  - render only (no collision), textures capped at STILWATER_BOAT85_TEX px (default 128), no normal maps,
//!  - the `_al` stays drawn until the full chunk is resident; nearest districts first, at most STILWATER_BOAT85_MAX resident.
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};

/// boat85: master switch STILWATER_BOAT85 (default ON, =0 old).
pub(crate) fn on() -> bool {
    static K: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *K.get_or_init(|| {
        let v = std::env::var("STILWATER_BOAT85").map_or(true, |v| v.trim() != "0");
        log::info!("boat85: on {v} mid {:.0} m tex {} max {} min {}", mid(), tex_max(), max_chunks(), min_size());
        v
    })
}
fn envf(k: &str, d: f32) -> f32 { std::env::var(k).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(d) }
/// boat85: mid-ring outer radius (m, distance to the district bounds). Clamped below the sky84 far ring (1200).
pub(crate) fn mid() -> f32 {
    static K: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *K.get_or_init(|| envf("STILWATER_BOAT85_MID", 900.).clamp(0., 1190.))
}
pub(crate) fn tex_max() -> usize {
    static K: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *K.get_or_init(|| envf("STILWATER_BOAT85_TEX", 128.).max(8.) as usize)
}
pub(crate) fn max_chunks() -> usize {
    static K: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *K.get_or_init(|| envf("STILWATER_BOAT85_MAX", 60.) as usize)
}
const INFLIGHT: usize = 2;
/// boat85: smallest instance (max AABB side, m) kept in mid-ring chunks (STILWATER_BOAT85_MIN, default 14; props/trees dropped).
pub(crate) fn min_size() -> f32 {
    static K: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *K.get_or_init(|| envf("STILWATER_BOAT85_MIN", 14.))
}
thread_local! {
    /// boat85: set on the worker thread only: sr2_chunk decode drops instances smaller than this (0 = keep all).
    pub(crate) static MIN85: std::cell::Cell<f32> = const { std::cell::Cell::new(0.) };
}
pub(crate) const SUFFIX: &str = "|m85";
pub(crate) fn key(stem: &str) -> String { format!("{stem}_mid85") }

struct Ready85 {
    stem: String,
    mesh: sr_render::MeshData,
    tex: Vec<sr_render::TextureData>,
    ms: f32,
}

#[derive(Default)]
pub(crate) struct Mid85 {
    tx: Option<Sender<String>>,
    rx: Option<Receiver<Result<Ready85, String>>>,
    pending: HashSet<String>,
    /// stream86: measurement - when each stem was asked for / its result arrived on the main thread
    queued86: HashMap<String, std::time::Instant>,
    got86: Option<std::time::Instant>,
    n_ok: usize,
    up_ms: f32,
    work_ms: f32,
    verts: HashMap<String, usize>,
    /// chunk being uploaded over several frames: (data, next texture, textures kept alive until the mesh is up, upload ms so far)
    cur: Option<(Ready85, usize, Vec<std::sync::Arc<sr_render::GpuTexture>>, f32)>,
}

fn worker(rq: Receiver<String>, out: Sender<Result<Ready85, String>>) {
    let Some(root) = sr_formats::sr2_vpp::find_sr2_install() else { return };
    MIN85.with(|c| c.set(min_size()));
    let archives: Vec<_> = ["city_load", "chunks1", "chunks2", "chunks3", "chunks4"].iter()
        .filter_map(|p| sr_formats::sr2_vpp::Sr2Vpp::open(root.join(format!("{p}.vpp_pc"))).ok()).collect();
    let read = |name: &str| -> Option<Vec<u8>> { archives.iter().find_map(|a| a.find(name).and_then(|e| a.read(e).ok())) };
    while let Ok(stem) = rq.recv() {
        let t0 = std::time::Instant::now();
        let r = (|| -> Option<Ready85> {
            let cpu = read(&format!("{stem}.chunk_pc"))?;
            let gpu = read(&format!("{stem}.g_chunk_pc"))?;
            let chunk = crate::sr2_chunk::decode(&cpu, &gpu, &stem).ok()?;
            let mut mesh = chunk.mesh;
            if mesh.indices.is_empty() { return None; }
            mesh.name = key(&stem);
            for d in mesh.draws.iter_mut() {
                if d.kind != sr_render::DrawKind::Night { d.normal = None; } // boat85: no normal maps at range (VRAM)
                for t in [&mut d.texture, &mut d.normal] {
                    if let Some(s) = t.as_mut() && s.starts_with("sr2:") { s.push_str(SUFFIX); }
                }
            }
            let tex = crate::sr2_assets::texture_data85(&mesh, &stem, &chunk.colors, SUFFIX, tex_max());
            Some(Ready85 { stem: stem.clone(), mesh, tex, ms: t0.elapsed().as_secs_f32() * 1000. })
        })();
        if out.send(r.ok_or(stem)).is_err() { return; }
    }
}

impl Mid85 {
    /// Ask for `stem`'s full chunk (nearest first; at most INFLIGHT outstanding).
    pub(crate) fn want(&mut self, stem: &str) {
        if self.pending.contains(stem) || self.pending.len() >= INFLIGHT { return; }
        if self.tx.is_none() {
            let (tx, rq) = channel::<String>();
            let (out, rx) = channel();
            if std::thread::Builder::new().name("boat85".into()).spawn(move || worker(rq, out)).is_err() { return; }
            self.tx = Some(tx);
            self.rx = Some(rx);
        }
        if self.tx.as_ref().is_some_and(|t| t.send(stem.to_owned()).is_ok()) { self.pending.insert(stem.to_owned()); self.queued86.insert(stem.to_owned(), std::time::Instant::now()); }
    }
    /// Upload worker results on the main thread, time-sliced: textures ~3 ms per frame, then the mesh in a frame of its own.
    /// Some(Ok((key, mesh))) = a chunk became resident, Some(Err(key)) = failed.
    pub(crate) fn poll(&mut self, renderer: &mut sr_render::Renderer) -> Option<Result<(String, sr_render::GpuMesh), String>> {
        if self.cur.is_none() {
            match self.rx.as_ref()?.try_recv().ok()? {
                Err(stem) => { self.pending.remove(&stem); log::warn!("boat85: {stem} failed"); return Some(Err(key(&stem))); }
                Ok(rd) => { self.cur = Some((rd, 0, Vec::new(), 0.)); self.got86 = Some(std::time::Instant::now()); }
            }
        }
        let (rd, next, keep, ms) = self.cur.as_mut()?;
        let t0 = std::time::Instant::now();
        if *next < rd.tex.len() {
            while *next < rd.tex.len() && t0.elapsed().as_secs_f32() < 0.003 {
                let t = &rd.tex[*next];
                keep.push(renderer.texture(&t.name).unwrap_or_else(|| renderer.upload_texture(t)));
                *next += 1;
            }
            *ms += t0.elapsed().as_secs_f32() * 1000.;
            return None;
        }
        let (rd, _, keep, tex_ms) = self.cur.take()?;
        self.pending.remove(&rd.stem);
        let g = renderer.upload_mesh(&rd.mesh);
        drop(keep);
        let ms = t0.elapsed().as_secs_f32() * 1000.;
        self.n_ok += 1; self.up_ms += ms; self.work_ms += rd.ms;
        self.verts.insert(rd.stem.clone(), rd.mesh.positions.len());
        if let Some(q) = self.queued86.remove(&rd.stem) { let now = std::time::Instant::now(); log::info!("stream86m: res {} mid old q->res {:.0} ms (q->got {:.0}, worker {:.0}, got->res {:.0}) mesh {:.1} ms tex {tex_ms:.1} ms {} verts", rd.stem, (now - q).as_secs_f32() * 1000., self.got86.map_or(0., |g| (g - q).as_secs_f32() * 1000.), rd.ms, self.got86.map_or(0., |g| (now - g).as_secs_f32() * 1000.), ms, rd.mesh.positions.len()); } // stream86: measurement
        if ms > 8. || self.n_ok <= 3 || self.n_ok % 10 == 0 {
            let (nt, tb) = renderer.texture_stats();
            log::info!("boat85: {} resident ({} verts, {} tris, {} tex) worker {:.0} ms tex upload {tex_ms:.1} ms mesh upload {:.1} ms | #{} avg worker {:.0} mesh {:.1} ms | textures {nt} = {:.0} MB",
                key(&rd.stem), rd.mesh.positions.len(), rd.mesh.indices.len() / 3, rd.tex.len(), rd.ms, ms, self.n_ok,
                self.work_ms / self.n_ok as f32, self.up_ms / self.n_ok as f32, tb as f32 / 1048576.);
        }
        match g { Some(g) => Some(Ok((key(&rd.stem), g))), None => Some(Err(key(&rd.stem))) }
    }
}
