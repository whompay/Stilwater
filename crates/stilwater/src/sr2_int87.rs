// SPDX-License-Identifier: Apache-2.0
//! int87: SR2 store / enterable interiors stream with the city. New file, owner int87 (session 87).
//! STILWATER_INT87=0 = old (districts + _props only -> every shop is an empty shell).
//!
//! RETAIL (VERIFIED, file lists of chunks1-4/city_load.vpp_pc + sr2_city.city_pc chunk table + chunk_pc headers):
//! - store interiors are SEPARATE city chunks, listed in sr2_city.city_pc right after their district:
//!   sr2_chunkNNN_<suffix> (cs clothing, gs guns, ls liquor, ms music, tt/tat tattoo, mec, pwn, sl, js, nc, gas, bar, ...),
//!   e.g. Sloppy Seconds = sr2_chunk116_cs (bounds game x 513..534 y -3.9..1.6 z -467..-445), plus a few interior chunks
//!   sr2_int*shop* / *store* / brass knuckles and the mall interiors sr2_ug_chunk158/159_mall*.
//! - sr2_map built its districts from sr2_chunkNNN_al only and streamed <stem>, <stem>_al, <stem>_props -> no sub-chunk ever loaded.
//! - chunk_pc header @212: game bbox min xyz, max xyz (same field the district _al bounds come from).
//! GUESSED: which sub-chunks are the default (free-roam) state: alternates (alt*, semibroken, crack02, crib2/3, crib_avg/pimp,
//! terminal02, *empty*, cutscene/mission sets) are left out; retail picks states via city_chunk_swap / crib upgrades.
use glam::Vec2;
use std::sync::Mutex;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_INT87").map_or(true, |v| v.trim() != "0"))
}
fn envf(k: &str, d: f32) -> f32 { std::env::var(k).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(d) }
/// stream radius (m, from the bbox edge) and synchronous-install radius
pub(crate) fn radius() -> f32 { envf("STILWATER_INT87_R", 140.) }
pub(crate) fn sync_r() -> f32 { envf("STILWATER_INT87_SYNC", 12.) } // 11142: 45 m sync installs hitched (sr2_chunk104_fin 689 ms); farther ones go to stream86 workers }

#[derive(Clone, Debug)]
#[allow(dead_code)] // ymin/ymax: kept for a later vertical test (stacked interiors)
pub(crate) struct Int87 { pub name: String, pub min: Vec2, pub max: Vec2, pub ymin: f32, pub ymax: f32 }

static INDEX87: Mutex<Option<Vec<Int87>>> = Mutex::new(None);
static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static FRESH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// default free-roam interior chunk? (stem lowercase)
/// court101: STILWATER_LBBY101=0 = old (lobby chunks not streamed).
fn lbby101() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_LBBY101").map_or(true, |v| v.trim() != "0"))
}
pub(crate) fn keep(s: &str) -> bool {
    if s.ends_with("_al") || s.ends_with("_ml") || s.ends_with("_props") { return false; }
    const ALT: [&str; 14] = ["alt", "semibroken", "crack02", "crib2", "crib3", "crib_avg", "crib_pimp", "terminal02", "empty", "cut", "tp15", "riot", "blowup", "blackout"];
    if ALT.iter().any(|a| s.contains(a)) { return false; }
    if let Some(r) = s.strip_prefix("sr2_chunk") {
        let b = r.as_bytes();
        return b.len() > 4 && b[..3].iter().all(|c| c.is_ascii_digit()) && b[3] == b'_';
    }
    if let Some(r) = s.strip_prefix("sr2_int") {
        // court101 (LBBY101, default ON, =0 old): the courthouse ground floor is its own chunk sr2_intdtmiscourt_lbby (RETAIL VERIFIED:
        // listed in sr2_city.city_pc's chunk table, referenced by no mission/cutscene script = streamed with the city). Without it the
        // tss02 courthouse had no ground floor / lobby walls (player on the city ground under the building, upper floors floating).
        if lbby101() && r.ends_with("_lbby") { return true; }
        return !r.contains("mis") && ["shop", "store", "shp", "brassknuck", "gasstation"].iter().any(|k| r.contains(k));
    }
    if let Some(r) = s.strip_prefix("sr2_ug_") { return r.contains("mall"); }
    false
}

/// game-space bbox of a chunk_pc -> engine (x mirrored)
pub(crate) fn bounds(cpu: &[u8]) -> Option<(Vec2, Vec2, f32, f32)> {
    let b = cpu.get(212..236)?;
    let f = |i: usize| f32::from_le_bytes(b[i..i + 4].try_into().unwrap());
    let ok = (0..6).all(|i| f(i * 4).is_finite() && f(i * 4).abs() < 1.0e5);
    ok.then(|| (Vec2::new(-f(12), f(8)), Vec2::new(-f(0), f(20)), f(4), f(16)))
}

fn build() -> Vec<Int87> {
    let t = std::time::Instant::now();
    let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { log::warn!("int87: no SR2 install"); return Vec::new() };
    let mut stems: Vec<String> = Vec::new();
    for v in &inst.vpps { for e in &v.entries { let n = e.name.to_ascii_lowercase(); if let Some(s) = n.strip_suffix(".g_chunk_pc") && keep(s) && !stems.iter().any(|x| x == s) { stems.push(s.to_string()); } } }
    let mut out = Vec::new();
    for s in stems {
        let Some(cpu) = inst.read(&format!("{s}.chunk_pc")) else { log::info!("int87: {s}: no chunk_pc"); continue };
        let Some((mut min, mut max, ymin, ymax)) = bounds(&cpu) else { log::info!("int87: {s}: bad bounds"); continue };
        if (max - min).max_element() > 600. { // a few stray far instances widen the header bbox (sr2_chunk072_ls 1809 m): use its _al LOD bbox
            match inst.read(&format!("{s}_al.chunk_pc")).as_deref().and_then(bounds) {
                Some((a, b, _, _)) if (b - a).max_element() < 600. => { log::info!("int87: {s}: bbox {:.0} m -> _al bbox", (max - min).max_element()); min = a - Vec2::splat(15.); max = b + Vec2::splat(15.); }
                _ => { log::info!("int87: {s}: bbox {:.0} m too big - skipped", (max - min).max_element()); continue; }
            }
        }
        out.push(Int87 { name: s, min, max, ymin, ymax });
    }
    log::info!("int87: {} interior chunks indexed in {} ms: {:?}", out.len(), t.elapsed().as_millis(), out.iter().map(|i| format!("{} ({:.0} {:.0})", i.name, (i.min.x + i.max.x) * 0.5, (i.min.y + i.max.y) * 0.5)).collect::<Vec<_>>());
    out
}

/// start the background index (first call); true exactly once when the index became ready (re-run the stream pass)
pub(crate) fn poll_ready() -> bool {
    if !on() { return false; }
    if !STARTED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        let _ = std::thread::Builder::new().name("int87 index".into()).spawn(|| {
            let v = build();
            *INDEX87.lock().unwrap_or_else(|e| e.into_inner()) = Some(v);
            FRESH.store(true, std::sync::atomic::Ordering::Relaxed);
        });
    }
    FRESH.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// interior chunks whose bbox is within radius() of p (engine xz), nearest first: (stem, distance to the bbox)
pub(crate) fn want(p: Vec2) -> Vec<(String, f32)> {
    if !on() { return Vec::new(); }
    let g = INDEX87.lock().unwrap_or_else(|e| e.into_inner());
    let Some(v) = g.as_ref() else { return Vec::new() };
    let r = radius();
    let mut w: Vec<(String, f32)> = v.iter().filter_map(|i| { let d = (i.min - p).max(p - i.max).max(Vec2::ZERO).length(); (d < r).then(|| (i.name.clone(), d)) }).collect();
    w.sort_by(|a, b| a.1.total_cmp(&b.1));
    w
}

/// grade90: the indexed interior chunk whose bbox holds p (engine space; xz inside, y within the chunk's height range +-3 m).
pub(crate) fn inside90(p: glam::Vec3) -> Option<String> { // grade90
    let g = INDEX87.lock().unwrap_or_else(|e| e.into_inner());
    g.as_ref()?.iter().find(|i| p.x > i.min.x && p.x < i.max.x && p.z > i.min.y && p.z < i.max.y && p.y > i.ymin - 3.0 && p.y < i.ymax + 3.0).map(|i| i.name.clone())
}

#[cfg(test)]
mod tests {
    /// int87: every candidate interior chunk + bounds + overlap with other candidates (alternates share a bbox)
    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn int87_probe() {
        let inst = sr_formats::sr2_tables::Sr2Install::find_default().expect("SR2");
        let mut all = Vec::new();
        for v in &inst.vpps { for e in &v.entries { let n = e.name.to_ascii_lowercase(); if let Some(s) = n.strip_suffix(".g_chunk_pc") { let b = s.strip_prefix("sr2_chunk").is_some_and(|r| r.len() == 3 || (r.len() == 6 && r.ends_with("_al"))); if !b && !all.contains(&s.to_string()) { all.push(s.to_string()); } } } }
        all.sort();
        for s in &all {
            let cpu = inst.read(&format!("{s}.chunk_pc"));
            let bb = cpu.as_deref().and_then(super::bounds);
            println!("int87p {s} keep {} cpu {} bounds {:?}", super::keep(s), cpu.as_ref().map_or(0, |c| c.len()), bb.map(|(a, b, y0, y1)| (a.x as i32, a.y as i32, b.x as i32, b.y as i32, y0 as i32, y1 as i32)));
        }
    }
}
