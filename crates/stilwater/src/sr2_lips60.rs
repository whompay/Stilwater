// SPDX-License-Identifier: Apache-2.0
//! sr2lips60: SR2 lip sync / facial animation (USER s60: "NO MOUTH MOVEMENT when characters speak").
//! Retail data (VERIFIED, docs/agent_notes/sr2lips60.md): SR2 cutscene `.anim_pc` clips with flag 0x10
//! carry morph weight tracks (u32 name hash, u8 weights 0..255 at clip ticks); the character's
//! `<Morph><Filename>` bank (`<charmesh>.morph_pc`) holds the matching face targets.
//! Switch: STILWATER_SR2LIPS60 (default ON since 6903 A/B LOOKED; =0 off).

use sr_anim::sr2_anim::Sr2Morph;
use sr_character::SkinnedVertex;
use std::collections::HashMap;

/// STILWATER_SR2LIPS60 (=0 off).
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SR2LIPS60").map_or(true, |v| v.trim() != "0"))
}

/// Debug gain on the retail weights (STILWATER_SR2LIPS60_GAIN, default 1).
fn gain() -> f32 {
    static G: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *G.get_or_init(|| std::env::var("STILWATER_SR2LIPS60_GAIN").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(1.0))
}

/// One uploaded GPU chunk of LOD0 (same order as sr2_peds::upload_body pushes them).
struct Chunk {
    base: Vec<SkinnedVertex>,
    touched: bool,
}

/// Face morph state of one body: retail morph targets mapped onto the uploaded chunk vertices.
pub(crate) struct FaceRig {
    chunks: Vec<Chunk>,
    /// target hash -> (chunk, vertex in chunk, dpos, dnrm), deltas already mirrored like the mesh.
    targets: HashMap<u32, Vec<(u32, u32, [f32; 3], [f32; 3])>>,
    cur: Vec<(u32, f32)>,
    shown: Vec<(u32, f32)>,
    pub uploads: u32,
}

/// Morph bank stems for the parts of a body: NPC (single `lod0` part) = `<charmesh>.morph_pc`
/// (snpc_carlos_jail / snpc_doctor / snpc_guards hold every clip hash, VERIFIED 6900); player parts
/// `<mesh>_lod0` = `<mesh>_pc_fac.morph_pc` (cmbod_human_pc_fac 57/57 hashes, teeth *_fac 5/57).
pub(crate) fn bank_names(body: &crate::sr2_peds::CpuBody, charmesh: &str) -> Vec<(usize, String)> {
    let Some(parts) = body.lods.first() else { return Vec::new() };
    parts.iter().enumerate().filter_map(|(i, p)| {
        if p.name == "lod0" && !charmesh.is_empty() { return Some((i, charmesh.to_ascii_lowercase())); }
        p.name.strip_suffix("_lod0").map(|m| (i, format!("{}_pc_fac", m.to_ascii_lowercase())))
    }).collect()
}

/// Build the face rig of `body` (LOD0) from its morph banks. None = no bank / no matching target.
pub(crate) fn prepare(inst: &sr_formats::sr2_tables::Sr2Install, body: &crate::sr2_peds::CpuBody, banks: &[(usize, String)], mirror: bool) -> Option<FaceRig> {
    let parts = body.lods.first()?;
    let mut chunks = Vec::new();
    let mut targets: HashMap<u32, Vec<(u32, u32, [f32; 3], [f32; 3])>> = HashMap::new();
    let sx = if mirror { -1.0 } else { 1.0 };
    let mut log = Vec::new();
    for (pi, p) in parts.iter().enumerate() {
        let real = crate::sr2_peds::split_part(p, sr_render::MAX_BONES);
        // same split with each vertex position = its source index (split_part only looks at weights/joints/draws)
        let mut enc = crate::sr2_peds::CpuPart { name: p.name.clone(), verts: p.verts.clone(), indices: p.indices.clone(), draws: p.draws.clone(), uv1: p.uv1.clone(), uvd: p.uvd.clone() }; // chmat86e
        for (i, v) in enc.verts.iter_mut().enumerate() { v.position = [i as f32, 0.0, 0.0]; }
        let encs = crate::sr2_peds::split_part(&enc, sr_render::MAX_BONES);
        let c0 = chunks.len() as u32;
        // source vertex -> [(chunk, local)]
        let mut where_: HashMap<u32, Vec<(u32, u32)>> = HashMap::new();
        for (k, ((rv, _, _, _), (ev, _, _, _))) in real.iter().zip(&encs).enumerate() {
            for (j, v) in ev.iter().enumerate() { where_.entry(v.position[0] as u32).or_default().push((c0 + k as u32, j as u32)); }
            chunks.push(Chunk { base: rv.clone(), touched: false });
        }
        let Some((_, stem)) = banks.iter().find(|(i, _)| *i == pi) else { continue };
        // mission npc_<x> characters name a body-only bank (npc_carlos_jail: 8 targets, 4/57 clip hashes); the story
        // snpc_<x> bank of the same mesh holds the face targets -> use the matching bank with the most targets (GUESSED)
        let total_of = |m: &sr_formats::sr2_morph::Sr2Morph| m.part_counts.first().map_or(0, |c| c.iter().map(|&x| x as usize).sum::<usize>());
        let mut cands = vec![stem.clone()];
        if stem.starts_with("npc_") { cands.push(format!("s{stem}")); }
        let Some((stem, m)) = cands.iter().filter_map(|c| sr_formats::sr2_morph::load_sr2_morph(inst, c).ok().map(|m| (c.clone(), m))).filter(|(_, m)| total_of(m) == p.verts.len()).max_by_key(|(_, m)| m.sections.first().map_or(0, |s| s.len())) else { log.push(format!("{stem}: no bank with {} verts", p.verts.len())); continue };
        let base: Vec<usize> = m.part_counts.first().map(|pc| pc.iter().scan(0usize, |a, &c| { let b = *a; *a += c as usize; Some(b) }).collect()).unwrap_or_default();
        let mut nd = 0;
        for t in m.sections.first().into_iter().flatten() {
            let e = targets.entry(t.hash).or_default();
            for d in &t.deltas {
                let src = base.get(d.part as usize).copied().unwrap_or(usize::MAX).saturating_add(d.vertex as usize) as u32;
                for &(c, j) in where_.get(&src).map(|v| v.as_slice()).unwrap_or(&[]) {
                    e.push((c, j, [d.dpos[0] * sx, d.dpos[1], d.dpos[2]], [d.dnrm[0] * sx, d.dnrm[1], d.dnrm[2]]));
                    chunks[c as usize].touched = true;
                    nd += 1;
                }
            }
        }
        log.push(format!("{stem}: {} targets, {nd} chunk deltas", m.sections.first().map_or(0, |s| s.len())));
    }
    log::info!("sr2lips60: face rig {}: {} chunks ({} touched) {log:?}", body.name, chunks.len(), chunks.iter().filter(|c| c.touched).count());
    if targets.is_empty() { return None; }
    Some(FaceRig { chunks, targets, cur: Vec::new(), shown: Vec::new(), uploads: 0 })
}

/// Retail morph track weights (0..1, linear between keys) at clip tick `tick`.
pub(crate) fn weights_at(morphs: &[Sr2Morph], tick: f32) -> Vec<(u32, f32)> {
    let g = gain();
    morphs.iter().filter_map(|m| {
        let n = m.times.len().min(m.weights.len());
        if n == 0 { return None; }
        let k = m.times[..n].partition_point(|&t| (t as f32) <= tick);
        let w = if k == 0 { m.weights[0] as f32 } else if k >= n { m.weights[n - 1] as f32 } else {
            let (t0, t1) = (m.times[k - 1] as f32, m.times[k] as f32);
            let f = if t1 > t0 { ((tick - t0) / (t1 - t0)).clamp(0.0, 1.0) } else { 1.0 };
            m.weights[k - 1] as f32 * (1.0 - f) + m.weights[k] as f32 * f
        };
        let w = w / 255.0 * g;
        (w > 0.002).then_some((m.name_hash, w))
    }).collect()
}

impl FaceRig {
    /// Weights for this frame (empty = neutral face).
    pub(crate) fn set(&mut self, w: Vec<(u32, f32)>) { self.cur = w; }

    /// Upload the morphed touched chunks if the weights changed (> 0.5/255).
    pub(crate) fn upload(&mut self, renderer: &sr_render::Renderer, models: &[&sr_render::GpuModel]) {
        let same = self.cur.len() == self.shown.len() && self.cur.iter().zip(&self.shown).all(|(a, b)| a.0 == b.0 && (a.1 - b.1).abs() < 0.002);
        if same { return; }
        let mut verts: Vec<Vec<SkinnedVertex>> = self.chunks.iter().map(|c| if c.touched { c.base.clone() } else { Vec::new() }).collect();
        for &(h, w) in &self.cur {
            let Some(ds) = self.targets.get(&h) else { continue };
            for &(c, j, dp, dn) in ds {
                let Some(v) = verts.get_mut(c as usize).and_then(|v| v.get_mut(j as usize)) else { continue };
                for k in 0..3 { v.position[k] += w * dp[k]; v.normal[k] += w * dn[k]; }
            }
        }
        for (ci, (c, v)) in self.chunks.iter().zip(verts.iter_mut()).enumerate() {
            if !c.touched { continue; }
            let Some(m) = models.get(ci) else { continue };
            if m.vertex_count() as usize != v.len() { continue; }
            for x in v.iter_mut() {
                let n = x.normal;
                let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-6);
                x.normal = [n[0] / l, n[1] / l, n[2] / l];
            }
            if renderer.write_model_vertices(m, 0, bytemuck::cast_slice(v)) { self.uploads += 1; }
        }
        self.shown = self.cur.clone();
    }
}

// ---- sr2lips60: in-mission voice lines (no per-line retail curves known): retail talking curves looped (GUESSED timing)
static TALK: std::sync::Mutex<Option<HashMap<String, (f32, f32)>>> = std::sync::Mutex::new(None);

/// A mission voice line starts for `speaker` (script character name) lasting `dur` s.
pub(crate) fn speak(speaker: &str, dur: f32) {
    if !on() || speaker.is_empty() { return; }
    if let Ok(mut g) = TALK.lock() { g.get_or_insert_with(HashMap::new).insert(speaker.to_ascii_lowercase(), (0.0, dur.max(0.5))); }
    log::info!("sr2lips60: mission line for {speaker} ({dur:.1} s)");
}

/// Retail talking clip (tssp01_01_CARL_3: Carlos talks for 11.8 s) morph tracks + ticks, loaded once.
fn talk_clip() -> Option<&'static (Vec<Sr2Morph>, f32, f32)> {
    static C: std::sync::OnceLock<Option<(Vec<Sr2Morph>, f32, f32)>> = std::sync::OnceLock::new();
    C.get_or_init(|| {
        let inst = sr_formats::sr2_tables::Sr2Install::find_default()?;
        let a = sr_anim::sr2_anim::Sr2Anim::parse(&inst.read("tssp01_01_CARL_3.anim_pc")?).ok()?;
        // loop only the stretch where the face is busy (summed weight > 1.5)
        let busy: Vec<f32> = (0..a.ticks).map(|k| k as f32).filter(|&k| weights_at(&a.morphs, k).iter().map(|x| x.1).sum::<f32>() > 1.5).collect();
        let (lo, hi) = (busy.first().copied().unwrap_or(0.0), busy.last().copied().unwrap_or(a.ticks as f32));
        log::info!("sr2lips60: mission talk curves tssp01_01_CARL_3 ({} tracks, {} ticks, busy ticks {lo}..{hi})", a.morphs.len(), a.ticks);
        Some((a.morphs, lo, (hi - lo).max(30.0)))
    }).as_ref()
}

/// Retail blink pair (eyes shut at weight ~.6-.9 in TSSP01 CARL_15, LOOKED a_38/a_39).
const BLINK: [u32; 2] = [0xbdaa_ccdf, 0x47a5_f1bc];

/// Per-NPC idle face state in missions.
#[derive(Default)]
pub(crate) struct MissionFace {
    blink_in: f32,
    blink_t: f32,
    seed: u32,
}

impl MissionFace {
    /// Weights this frame for `name`: talking curves while a line plays, else idle blinks every
    /// 1..4 s (retail <Min_Blink>1000 / <Max_Blink>4000 ms in the snpc _cha.xtbl; blink length 0.2 s GUESSED).
    pub(crate) fn weights(&mut self, name: &str, dt: f32) -> Vec<(u32, f32)> {
        let key = name.to_ascii_lowercase();
        let talk = TALK.lock().ok().and_then(|mut g| {
            let m = g.as_mut()?;
            let e = m.get_mut(&key)?;
            e.0 += dt;
            let r = *e;
            if r.0 >= r.1 { m.remove(&key); return None; }
            Some(r)
        });
        if let Some((t, dur)) = talk && let Some((morphs, lo, span)) = talk_clip() {
            let fade = ((dur - t) / 0.25).clamp(0.0, 1.0) * (t / 0.15).clamp(0.0, 1.0);
            let tick = lo + (t * 60.0) % span;
            let w: Vec<(u32, f32)> = weights_at(morphs, tick).into_iter().map(|(h, w)| (h, w * fade)).collect();
            if std::env::var("STILWATER_SR2LIPS60_DEBUG").is_ok() { log::info!("sr2lips60 dbg mission {name} t {t:.2}/{dur:.1} active {} max {:.2}", w.len(), w.iter().fold(0.0f32, |a, x| a.max(x.1))); }
            return w;
        }
        if self.seed == 0 { self.seed = sr_formats::sr2_charmesh::sr2_name_crc(&key) | 1; self.blink_in = 1.0 + (self.seed % 3000) as f32 / 1000.0; }
        self.blink_in -= dt;
        if self.blink_in <= 0.0 {
            self.seed ^= self.seed << 13; self.seed ^= self.seed >> 17; self.seed ^= self.seed << 5;
            self.blink_in = 1.0 + (self.seed % 3000) as f32 / 1000.0;
            self.blink_t = 0.2;
        }
        if self.blink_t > 0.0 {
            self.blink_t -= dt;
            let w = 1.0 - ((self.blink_t - 0.1).abs() / 0.1).clamp(0.0, 1.0);
            return BLINK.iter().map(|&h| (h, w * 0.9)).collect();
        }
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashSet};

    /// sr2lips60: which morph banks hold the hashes the TSSP01 clips animate.
    #[test]
    fn sr2lips60_probe() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("sr2lips60: no SR2 install"); return };
        // clip -> morph hashes
        let mut by_actor: BTreeMap<String, HashSet<u32>> = BTreeMap::new();
        for v in &inst.vpps {
            for e in &v.entries {
                let l = e.name.to_ascii_lowercase();
                if !(l.starts_with("tssp01_0") && l.ends_with(".anim_pc")) { continue; }
                let Ok(d) = v.read(e) else { continue };
                let Ok(a) = sr_anim::sr2_anim::Sr2Anim::parse(&d) else { continue };
                if a.morphs.is_empty() { continue; }
                let actor = l.split('_').nth(2).unwrap_or("?").to_string();
                let s = by_actor.entry(actor).or_default();
                for m in &a.morphs { if m.weights.iter().any(|&w| w > 0) { s.insert(m.name_hash); } }
            }
        }
        for (k, s) in &by_actor { println!("sr2lips60 clips actor {k}: {} active hashes", s.len()); }
        let all: HashSet<u32> = by_actor.values().flatten().copied().collect();
        // banks
        let mut banks = Vec::new();
        for v in &inst.vpps {
            for e in &v.entries {
                let l = e.name.to_ascii_lowercase();
                if l.ends_with(".morph_pc") && (l.contains("carlos_jail") || l.contains("doctor") || l.contains("guards") || l.starts_with("cmbod_human") || l.starts_with("cmhead") || l.contains("teeth") || l.contains("eyeball") || l.contains("tongue")) {
                    banks.push((e.name.clone(), v.path.as_ref().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string()).unwrap_or_default()));
                }
            }
        }
        banks.sort();
        banks.dedup();
        for (b, vpp) in &banks {
            let Some(d) = inst.read(b) else { continue };
            match sr_formats::sr2_morph::parse_sr2_morph(&d) {
                Ok(m) => {
                    let hs: HashSet<u32> = m.hashes().into_iter().collect();
                    let per: Vec<String> = by_actor.iter().map(|(k, s)| format!("{k}:{}/{}", s.intersection(&hs).count(), s.len())).collect();
                    let maxd = m.sections.first().map_or(0.0f32, |s| s.iter().flat_map(|t| t.deltas.iter()).map(|d| d.dpos.iter().fold(0.0f32, |a, x| a.max(x.abs()))).fold(0.0, f32::max));
                    println!("sr2lips60 bank {b} ({vpp}): {} targets, parts {:?}, clip-hash hits {} / {} {per:?}, max|d| {maxd:.4}", hs.len(), m.part_counts.first(), hs.intersection(&all).count(), all.len());
                }
                Err(e) => println!("sr2lips60 bank {b}: {e}"),
            }
        }
        for mesh in ["snpc_Carlos_Jail", "snpc_doctor", "snpc_guards", "cmbod_human"] {
            if let (Some(c), Some(g)) = (inst.read(&format!("{mesh}.cmesh_pc")), inst.read(&format!("{mesh}.g_cmesh_pc"))) && let Ok(m) = sr_formats::sr2_charmesh::parse_sr2_charmesh(&c, &g) {
                println!("sr2lips60 cmesh {mesh}: LOD0 verts {} lods {}", m.lods.first().map_or(0, |l| l.vertices.len()), m.lods.len());
            }
        }
        // name guesses for the hashes
        let mut names = Vec::new();
        for base in ["jaw", "jaw_open", "mouth", "mouth_open", "lips", "blink", "blink_l", "blink_r", "smile", "frown", "brow", "phoneme", "aa", "ee", "oo", "mbp", "fv", "l", "th", "ch", "o", "u", "ah", "eh", "ih", "w", "r", "s"] {
            for f in [base.to_string(), format!("{base} l"), format!("{base} r"), format!("face {base}"), format!("fac_{base}"), format!("ph_{base}"), format!("phoneme {base}")] { names.push(f); }
        }
        let known: Vec<String> = names.into_iter().filter(|n| all.contains(&sr_formats::sr2_charmesh::sr2_name_crc(n))).collect();
        println!("sr2lips60 hash names guessed: {known:?}");
        let mut v: Vec<u32> = all.iter().copied().collect();
        v.sort();
        println!("sr2lips60 all clip hashes: {:08x?}", v);
    }

    /// sr2lips60: in-mission lip sync data? phoneme bank hashes vs NPC banks, install file types, exe strings.
    #[test]
    fn sr2lips60_probe2() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { return };
        let bank = |n: &str| inst.read(&format!("{n}.morph_pc")).and_then(|d| sr_formats::sr2_morph::parse_sr2_morph(&d).ok()).map(|m| m.hashes()).unwrap_or_default();
        let ph = bank("cmbod_human_pc_phonemes");
        let fac = bank("cmbod_human_pc_fac");
        let carl = bank("snpc_carlos_jail");
        println!("sr2lips60 phonemes {:08x?}", ph);
        println!("sr2lips60 phonemes in fac {} in carlos {}; carlos-only (not fac) {:08x?}", ph.iter().filter(|h| fac.contains(h)).count(), ph.iter().filter(|h| carl.contains(h)).count(), carl.iter().filter(|h| !fac.contains(h)).collect::<Vec<_>>());
        let mut ext: std::collections::BTreeMap<String, usize> = Default::default();
        for v in &inst.vpps { for e in &v.entries {
            let l = e.name.to_ascii_lowercase();
            *ext.entry(l.rsplit('.').next().unwrap_or("").to_string()).or_default() += 1;
            if l.contains("lip") || l.contains("phon") || l.contains("visem") || l.contains("facefx") || l.contains("mouth") { println!("sr2lips60 file {} ({} B)", e.name, e.size); }
        } }
        println!("sr2lips60 exts {ext:?}");
        for exe in ["SR2_pc.exe", "sr2_pc.exe"] {
            let Ok(d) = std::fs::read(inst.dir.join(exe)) else { continue };
            let mut cur = Vec::new();
            let mut hits = Vec::new();
            for &b in &d { if (0x20..0x7f).contains(&b) { cur.push(b); } else { if cur.len() >= 5 { let s = String::from_utf8_lossy(&cur).to_string(); let l = s.to_ascii_lowercase(); if ["lip", "phonem", "visem", "mouth", "jaw", "blink", "facial", "morph"].iter().any(|k| l.contains(k)) { hits.push(s); } } cur.clear(); } }
            hits.sort(); hits.dedup();
            println!("sr2lips60 exe {exe}: {} strings {:?}", hits.len(), hits.iter().take(150).collect::<Vec<_>>());
        }
    }

    /// sr2lips60: dump the in-game lip sync data (creation_lipsync_animations.xtbl, *_PHON_* clips) + decode PHON clips.
    #[test]
    fn sr2lips60_probe3() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { return };
        let out = std::path::PathBuf::from("../../_engine_scratch/s60/sr2lips60");
        std::fs::create_dir_all(&out).ok();
        let ph = inst.read("cmbod_human_pc_phonemes.morph_pc").and_then(|d| sr_formats::sr2_morph::parse_sr2_morph(&d).ok()).map(|m| m.hashes()).unwrap_or_default();
        for v in &inst.vpps { for e in &v.entries {
            let l = e.name.to_ascii_lowercase();
            if l == "creation_lipsync_animations.xtbl" || l.contains("_phon_") || l.contains("lipsync") || l == "persona.xtbl" || l == "dialogue.xtbl" {
                let Ok(d) = v.read(e) else { continue };
                std::fs::write(out.join(&e.name), &d).ok();
                if l.ends_with(".anim_pc") && let Ok(a) = sr_anim::sr2_anim::Sr2Anim::parse(&d) {
                    let hs: Vec<String> = a.morphs.iter().map(|m| format!("{:08x}{}:{}k max{}", m.name_hash, if ph.contains(&m.name_hash) { "P" } else { "" }, m.times.len(), m.weights.iter().max().unwrap_or(&0))).collect();
                    println!("sr2lips60 phon {} flags {:#x} ticks {} tracks {} morphs {hs:?}", e.name, a.flags, a.ticks, a.tracks.len());
                }
            }
        } }
        println!("sr2lips60 probe3 dumped to {}", out.display());
    }
}
