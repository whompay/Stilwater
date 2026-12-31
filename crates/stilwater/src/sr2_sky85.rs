// SPDX-License-Identifier: Apache-2.0
//! sky85 (session 85): distant SR2 skyline in cutscenes / at night. STILWATER_SKY85 (see notes docs/agent_notes/sky85.md).

#[cfg(test)]
thread_local! {
    /// sky85 probe: (shader crc, slot names, consts_b, tris) of every time-of-day window material seen while decoding.
    pub(crate) static TOD85: std::cell::RefCell<Vec<(u32, Vec<String>, Vec<f32>, usize, bool)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// sky85 probe: true while decoding an _al LOD.
    pub(crate) static AL85: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
#[cfg(test)]
pub(crate) fn note85(shader: u32, tris: usize, slots: Vec<String>, b: &[f32]) {
    let tod = ["bb-tod-window1_s", "bb-tod-window2_s", "bb-tod-window3_s", "bb-tod-window4_s", "sr2-simple-tod-window3_s", "sr2-illumscroll1_s"]
        .iter().any(|n| sr_hash::volition_crc(n.as_bytes()) == shader);
    let al = AL85.with(|a| a.get());
    if tod || al { TOD85.with(|v| v.borrow_mut().push((shader, slots, b.to_vec(), tris, al))); }
}

/// sky85: full-detail chunk streaming radius (m). STILWATER_SKY85_NEAR overrides (QA); was 310.
pub(crate) fn near85() -> f32 {
    static K: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *K.get_or_init(|| std::env::var("STILWATER_SKY85_NEAR").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(310.))
}

/// sky85: master switch STILWATER_SKY85 (default ON, =0 old look).
pub(crate) fn on() -> bool {
    static K: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *K.get_or_init(|| { let v = std::env::var("STILWATER_SKY85").map_or(true, |v| v.trim() != "0"); log::info!("sky85: on {v}"); v })
}

/// sky85: retail lit-window layers of the SR2 time-of-day window shaders (bb-tod-window1/3/4, sr2-simple-tod-window3).
/// Retail PS (fxo bytecode, VERIFIED): k = w(time) * lum(tod_map) * c25.x; albedo = sat(diffuse*c24 + tod_map*c26*w);
/// light = mix(V_ambient_render, 2, k) (+ light buffer); fog *= 1 - k. => lit windows = the DIFFUSE texels pushed to ~2x light.
/// Here (additive DrawKind::Night layers, w = global retail ramp on the GPU):
///  A (window3/4): texture = diffuse (UV0), normal slot = tod map (UV1) baked x c25.x -> diffuse * (2*w*lum)^2.2 (fs_night, map > 1x1)
///  B (all): texture = tod map, 1x1 tint = c26 * clamp(2*c25.x) -> tod * tint * w; tint >= 2 (2 + rgb) = map on UV set 1.
pub(crate) fn glow85(m: &sr_formats::sr2_material::Sr2Material, names: &[String], first: u32, count: u32, colors: &mut std::collections::HashMap<String, crate::sr2_chunk::DiffuseColor>) -> Vec<sr_render::DrawRange> {
    let mut out = Vec::new();
    if !on() { return out; }
    let is = |n: &str| sr_hash::volition_crc(n.as_bytes()) == m.shader;
    let b = |i: usize| m.consts_b.get(i).copied().unwrap_or(0.);
    let slot = |i: usize| match m.slots.get(i)?.as_ref()? {
        sr_formats::sr2_material::Sr2TexSlot::Index(i) => names.get((*i & 0xffff) as usize).filter(|n| !n.starts_with("missing")).map(|n| crate::sr2_assets::key(n)),
        _ => None,
    };
    // (map slot, map on UV1, invert (lit by day), enabled)
    let w34 = is("bb-tod-window3_s") || is("bb-tod-window4_s");
    let (map, uv1, inv, en) = if w34 {
        (1, true, b(21) > 0.5, b(20) >= b(22))
    } else if is("sr2-simple-tod-window3_s") {
        (1, false, b(13) > 0.5, b(12) >= b(14))
    } else if is("bb-tod-window1_s") {
        (3, false, b(22) > 0.5, true)
    } else {
        return out;
    };
    if inv || !en { return out; } // day-only glows (inverted ramp) not drawn at night
    let k = b(4).clamp(0.0, 1.0); // c25.x
    let Some(tod) = slot(map) else { return out };
    let draw = |texture: String, normal: Option<String>, night: Option<[f32; 3]>| sr_render::DrawRange { first_index: first, index_count: count, kind: sr_render::DrawKind::Night, texture: Some(texture), normal, night, ..Default::default() };
    if w34 && k > 0.02 && a85() && let Some(diff) = slot(0) {
        let key = format!("{tod}@sky85k{:x}", k.to_bits());
        colors.entry(key.clone()).or_insert_with(|| crate::sr2_chunk::DiffuseColor { source: tod.clone(), low: [k; 3], high: [k; 3], gain: 1.0 });
        out.push(draw(diff, Some(key), None));
    }
    let s = (2.0 * k).clamp(0.0, 1.0);
    let c = [b(8), b(9), b(10)].map(|v| (v.clamp(0.0, 1.0) * s * g85()).clamp(0.0, 1.0));
    if c.iter().cloned().fold(0.0f32, f32::max) > 0.05 {
        out.push(draw(tod.clone(), None, Some(c.map(|v| v + if uv1 { 2.0 } else { 0.0 }))));
    }
    static N85: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N85.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if n < 4 || n % 500 == 0 { log::info!("sky85: glow #{n} {tod} k {k:.2} c {c:?} layers {} tris {}", out.len(), count / 3); }
    out
}

/// sky85: full-chunk radius around a cutscene slate (STILWATER_SKY85_CSNEAR, m; default 600 with SKY85 on, else normal play radius).
/// 600 m = the Saints Row skyline across the water from the TSSP01-02 pier as real buildings (lit windows) instead of _al ground shells.
/// 1100 m ran the GPU out of memory (job 10662). Loaded once, synchronously, when the scene starts streaming (~2.4 s extra).
pub(crate) fn cs_near85() -> Option<f32> {
    static K: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *K.get_or_init(|| std::env::var("STILWATER_SKY85_CSNEAR").ok().and_then(|v| v.trim().parse().ok()).or(on().then_some(600.)))
}
/// sky85: gamma-space scale on the lit-window tint c26 * 2*c25.x (STILWATER_SKY85_G, default 4.5; tuned by shots 10664/10665: retail
/// HDR/tone map at night not reproduced, the raw retail value left the windows nearly black).
fn g85() -> f32 {
    static K: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *K.get_or_init(|| std::env::var("STILWATER_SKY85_G").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(4.5))
}
/// sky85: layer A (diffuse boosted by the tod map, the literal retail light->2 path) - STILWATER_SKY85_A=1 (default off: too dim, signs went white, 10665).
fn a85() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(a85_raw146); } a85_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn a85_raw146() -> bool { std::env::var("STILWATER_SKY85_A").is_ok_and(|v| v.trim() == "1") }
