// SPDX-License-Identifier: Apache-2.0
//! face16: cutscene facial animation / lip sync driven by the retail per-clip
//! morph-target curves.
//!
//! Data (VERIFIED, incoming/s15-cs_morphcurve): a cutscene `.anim_xbox2` with
//! flag 16 carries an aux block of records `{target hash, keys (tick, w/255)}`;
//! the hashes are the target hashes of the actor's `.morph_xbox2` bank. Each
//! frame we sample the curves of the actor's current clip at its clip time and
//! rewrite the touched vertex range of the matching part on the GPU
//! (`Renderer::write_model_vertices`). Positions only (normals unchanged).
//!
//! Env: `STILWATER_FACES=0` disables, `STILWATER_FACE_GAIN=<f>` scales weights
//! (debug), `STILWATER_FACE_DEBUG=1` logs the strongest weight per actor ~1/s.

use crate::entities::GpuChar;
use glam::Vec3;
use sr_render::{GpuModel, Renderer};
use std::collections::HashMap;

/// Actors further than this from the cutscene camera keep their base face (not visible).
pub const FACE_CULL_M: f32 = 30.0;

const STRIDE: usize = 52; // sr_render::SkinVertex / sr_character::SkinnedVertex

/// Morph targets of one character part, restricted to the vertex range they touch.
#[derive(Clone)]
pub struct PartFace {
    part: usize,
    /// Part mesh name + vertex count (to re-base the targets on another body with the same mesh).
    mesh: String,
    verts: usize,
    lo: u32,
    /// Bind vertices `lo..=hi` (52-byte layout) = the zero-weight state.
    base: Vec<u8>,
    /// target hash -> (vertex index, engine-space position delta).
    targets: HashMap<u32, Vec<(u32, Vec3)>>,
}

/// All morph banks of one preset that match its parts.
pub struct FaceRig {
    parts: Vec<PartFace>,
}

impl FaceRig {
    pub fn target_count(&self) -> usize {
        self.parts.iter().map(|p| p.targets.len()).sum()
    }
    fn has(&self, hash: u32) -> bool {
        self.parts.iter().any(|p| p.targets.contains_key(&hash))
    }
    /// scene17: coverage logs.
    pub fn has_target(&self, hash: u32) -> bool {
        self.has(hash)
    }

    /// The same targets re-based on `ch` (the gameplay player body: creator face shape kept).
    fn rebase(&self, ch: &sr_character::Character) -> FaceRig {
        let mut parts = Vec::new();
        for pf in &self.parts {
            let Some((j, part)) = ch.parts.iter().enumerate().find(|(_, p)| p.mesh.eq_ignore_ascii_case(&pf.mesh) && (p.vertices.len() == pf.verts || (p.vertices.len() > pf.verts && !p.decal_uv.is_empty()/* app143: tattooed body = extra vertices at the end */))) else { continue };
            let hi = pf.lo as usize + pf.base.len() / STRIDE - 1;
            let base: Vec<u8> = bytemuck::cast_slice(&part.vertices[pf.lo as usize..=hi]).to_vec();
            parts.push(PartFace { part: j, base, ..pf.clone() });
        }
        FaceRig { parts }
    }
}

pub fn enabled() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(enabled_raw146); } enabled_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn enabled_raw146() -> bool {
    std::env::var("STILWATER_FACES").map_or(true, |v| v != "0")
}

fn stem(mesh: &str) -> String {
    let l = mesh.trim().to_ascii_lowercase();
    match l.rsplit_once('.') {
        Some((s, _)) => s.to_owned(),
        None => l,
    }
}

/// Build the face rig of a loaded character (loader thread). `None` = no bank matches.
pub fn build(assets: &sr_character::Assets, ch: &sr_character::Character) -> Option<FaceRig> {
    let mut parts = Vec::new();
    for (pi, part) in ch.parts.iter().enumerate() {
        let s = stem(&part.mesh);
        let n = part.vertices.len();
        let mut targets: HashMap<u32, Vec<(u32, Vec3)>> = HashMap::new();
        let mut banks = Vec::new();
        for cand in [format!("{s}.morph_xbox2"), format!("{s}_pc.morph_xbox2"), format!("{s}_facial.morph_xbox2"), format!("{s}_pc_facial.morph_xbox2")] {
            if !assets.exists(&cand) {
                continue;
            }
            let Ok(bytes) = assets.read(&cand) else { continue };
            let m = match sr_morph::MorphFile::parse(&bytes) {
                Ok(m) => m,
                Err(e) => {
                    log::warn!("face16: {cand}: {e}");
                    continue;
                }
            };
            if m.part_vertex_counts.first().is_none_or(|&c| c as usize != n) {
                log::info!("face16: {cand} vertex count {:?} != part {} ({n}) - skipped", m.part_vertex_counts.first(), part.mesh);
                continue;
            }
            let Some(sec) = m.sections.first() else { continue };
            for t in &sec.targets {
                let list = targets.entry(t.name_hash).or_default();
                for row in &t.rows {
                    // Game (left-handed) -> engine: mirror X, as assemble.rs build_part.
                    let d = Vec3::new(-row.delta.position.x, row.delta.position.y, row.delta.position.z);
                    for r in &row.remaps {
                        if r.part_id == 0 && (r.vertex_index as usize) < n {
                            list.push((r.vertex_index as u32, d));
                        }
                    }
                }
            }
            banks.push(cand);
        }
        targets.retain(|_, v| !v.is_empty());
        if targets.is_empty() {
            continue;
        }
        let lo = targets.values().flatten().map(|x| x.0).min().unwrap_or(0);
        let hi = targets.values().flatten().map(|x| x.0).max().unwrap_or(0);
        let base: Vec<u8> = bytemuck::cast_slice(&part.vertices[lo as usize..=hi as usize]).to_vec();
        log::info!("face16: {} part {pi} {}: banks {banks:?}, {} targets, vertices {lo}..={hi}", ch.name, part.mesh, targets.len());
        parts.push(PartFace { part: pi, mesh: part.mesh.clone(), verts: n, lo, base, targets });
    }
    (!parts.is_empty()).then_some(FaceRig { parts })
}

/// Sample every non-static aux curve of `anim` at clip time `lt` (s): (hash, weight).
pub fn curve_weights(anim: &sr_anim::Anim, lt: f32, out: &mut Vec<(u32, f32)>) {
    out.clear();
    let Some(aux) = &anim.aux else { return };
    let tick = lt.max(0.0) * sr_anim::TICKS_PER_SECOND;
    for r in &aux.records {
        let k = &r.keys;
        if k.is_empty() || k.iter().all(|x| x.1 == 0.0) {
            continue;
        }
        let w = match k.iter().position(|x| x.0 as f32 > tick) {
            None => k[k.len() - 1].1,
            Some(0) => k[0].1,
            Some(j) => {
                let (t0, w0) = (k[j - 1].0 as f32, k[j - 1].1);
                let (t1, w1) = (k[j].0 as f32, k[j].1);
                let f = if t1 > t0 { ((tick - t0) / (t1 - t0)).clamp(0.0, 1.0) } else { 1.0 };
                w0 + (w1 - w0) * f
            }
        };
        out.push((r.target_hash, w));
    }
}

/// Per-cutscene face state (owned by `Cutscene`).
#[derive(Default)]
pub struct FaceState {
    /// preset key -> rig.
    pub rigs: HashMap<String, FaceRig>,
    /// Per actor this frame: (clip key, clip time) of the authored clip, set by `pose`.
    pub actor_clip: Vec<Option<(String, f32)>>,
    /// model address -> quantized weights last written (empty = base).
    written: HashMap<usize, Vec<(u32, u8)>>,
    logged: std::collections::HashSet<String>,
    scratch: Vec<(u32, f32)>,
    last_debug: Option<std::time::Instant>,
    /// (player body address, rig re-based on it).
    player_rig: Option<(usize, FaceRig)>,
}

/// The GPU model drawing part `part` of `body`. scene17: exact part index (s16-face_review #2): upload_char
/// pushes one model per part that `Renderer::upload_skinned` accepts (vertices + indices non-empty, finite
/// positions), so count the accepted parts before `part` instead of guessing from vertex counts.
fn model_for_part(body: &GpuChar, part: usize) -> Option<&GpuModel> {
    let uploaded = |pt: &sr_character::Part| !pt.vertices.is_empty() && !pt.indices.is_empty() && pt.vertices.iter().all(|v| v.position.iter().all(|x| x.is_finite()));
    let pt = body.ch.parts.get(part)?;
    if !uploaded(pt) {
        return None;
    }
    let j = body.ch.parts[..part].iter().filter(|p| uploaded(p)).count();
    let m = body.models.get(j)?;
    (m.vertex_count() as usize == pt.vertices.len()).then_some(m)
}

impl FaceState {
    /// Apply this frame's weights. `actors[i]` = (preset key, body, skip, drawn with the gameplay player body).
    pub fn apply(&mut self, renderer: &Renderer, clips: &HashMap<String, sr_anim::Anim>, actors: &[(String, Option<&GpuChar>, bool, bool)]) {
        if !enabled() {
            return;
        }
        let gain: f32 = std::env::var("STILWATER_FACE_GAIN").ok().and_then(|v| v.parse().ok()).unwrap_or(1.0);
        let dbg_env = std::env::var("STILWATER_FACE_DEBUG").unwrap_or_default();
        let debug = dbg_env == "2" || (!dbg_env.is_empty() && self.last_debug.is_none_or(|t| t.elapsed().as_secs_f32() > 1.0));
        if debug {
            self.last_debug = Some(std::time::Instant::now());
        }
        let mut seen: Vec<usize> = Vec::new();
        for (i, (preset, body, skip, is_pb)) in actors.iter().enumerate() {
            let (Some(body), false) = (body, *skip) else { continue };
            if *is_pb {
                let addr = *body as *const GpuChar as usize;
                if self.player_rig.as_ref().is_none_or(|x| x.0 != addr) && let Some(r) = self.rigs.get(preset) {
                    let rb = r.rebase(&body.ch);
                    log::info!("face16: player body rig: {} of {} parts re-based", rb.parts.len(), r.parts.len());
                    self.player_rig = Some((addr, rb));
                }
            }
            let rig = if *is_pb { self.player_rig.as_ref().map(|x| &x.1) } else { self.rigs.get(preset) };
            let Some(rig) = rig else { continue };
            let Some(Some((clip, lt))) = self.actor_clip.get(i) else { continue };
            let Some(anim) = clips.get(clip) else { continue };
            let mut w = std::mem::take(&mut self.scratch);
            curve_weights(anim, *lt, &mut w);
            if self.logged.insert(clip.clone()) && !w.is_empty() {
                let hit = w.iter().filter(|(h, _)| rig.has(*h)).count();
                log::info!("face16: {preset} clip {clip}: {} animated curves, {hit} match the bank", w.len());
            }
            if debug && let Some((h, x)) = w.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1)) {
                log::info!("face16 dbg: actor {i} {preset} {clip} lt {lt:.2} max {h:08x} = {x:.2}");
            }
            for pf in &rig.parts {
                let Some(model) = model_for_part(body, pf.part) else { continue };
                let addr = model as *const GpuModel as usize;
                if seen.contains(&addr) {
                    continue; // shared preset: the first speaking actor wins this frame
                }
                let q: Vec<(u32, u8)> = w
                    .iter()
                    .filter(|(h, x)| *x > 0.0 && pf.targets.contains_key(h))
                    .map(|(h, x)| (*h, ((x * gain).clamp(0.0, 4.0) * 63.75).round() as u8))
                    .filter(|x| x.1 > 0)
                    .collect();
                if q.is_empty() && !self.written.contains_key(&addr) {
                    continue;
                }
                seen.push(addr);
                if self.written.get(&addr) == Some(&q) {
                    continue;
                }
                let mut bytes = pf.base.clone();
                for (h, qw) in &q {
                    let wt = *qw as f32 / 63.75;
                    for (v, d) in &pf.targets[h] {
                        let o = (*v - pf.lo) as usize * STRIDE;
                        for c in 0..3 {
                            let at = o + c * 4;
                            let Some(b) = bytes.get_mut(at..at + 4) else { continue };
                            let x = f32::from_ne_bytes([b[0], b[1], b[2], b[3]]) + d[c] * wt;
                            b.copy_from_slice(&x.to_ne_bytes());
                        }
                    }
                }
                if debug {
                    let moved: f32 = q.iter().map(|(h, qw)| pf.targets[h].iter().map(|x| x.1.length()).fold(0.0, f32::max) * (*qw as f32 / 63.75)).fold(0.0, f32::max);
                    log::info!("face16 dbg: actor {i} {preset} part {} write {} verts, {} targets, max delta {:.4} m", pf.part, pf.base.len() / STRIDE, q.len(), moved);
                }
                if renderer.write_model_vertices(model, pf.lo, &bytes) {
                    if q.is_empty() {
                        self.written.remove(&addr);
                    } else {
                        self.written.insert(addr, q);
                    }
                }
            }
            self.scratch = w;
        }
        // Models written last frame but not driven now: back to the base face.
        let stale: Vec<usize> = self.written.keys().copied().filter(|a| !seen.contains(a)).collect();
        if !stale.is_empty() {
            for (preset, body, _, is_pb) in actors {
                let rig = if *is_pb { self.player_rig.as_ref().map(|x| &x.1) } else { self.rigs.get(preset) };
                let (Some(body), Some(rig)) = (body, rig) else { continue };
                for pf in &rig.parts {
                    let Some(model) = model_for_part(body, pf.part) else { continue };
                    let addr = model as *const GpuModel as usize;
                    if stale.contains(&addr) && self.written.contains_key(&addr) && renderer.write_model_vertices(model, pf.lo, &pf.base) {
                        self.written.remove(&addr);
                    }
                }
            }
        }
    }
}

/// Debug close-up for face screenshots: `STILWATER_FACE_CAM=<actor>[,dist m[,yaw offset deg]]`
/// puts the camera `dist` in front of the actor's Head bone, looking at it.
pub fn debug_camera(c: &super::Cutscene, cam: &mut sr_render::FlyCamera, player_body: Option<&GpuChar>) {
    let Ok(v) = std::env::var("STILWATER_FACE_CAM") else { return };
    let mut it = v.split(',');
    let name = it.next().unwrap_or("").trim();
    let dist: f32 = it.next().and_then(|x| x.trim().parse().ok()).unwrap_or(0.6);
    let yaw: f32 = it.next().and_then(|x| x.trim().parse().ok()).unwrap_or(0.0);
    let Some((head, t)) = c.actor_head(name, player_body) else {
        log::warn!("face16: STILWATER_FACE_CAM: no posed actor {name:?}");
        return;
    };
    let f = t.z_axis.truncate();
    let f = Vec3::new(f.x, 0.0, f.z).normalize_or_zero();
    let f = glam::Quat::from_rotation_y(yaw.to_radians()) * f;
    cam.pos = head + f * dist + Vec3::new(0.0, 0.03, 0.0);
    cam.look_at(head);
    cam.fov_y_deg = 40.0;
    log::info!("face16: close-up on {name} head {head:?} from {:?}", cam.pos);
}

#[cfg(test)]
mod tests {
    #[test]
    fn stem_strips_extension() {
        assert_eq!(super::stem("TS_B_M_Julius.cmesh_xbox2"), "ts_b_m_julius");
    }
}
