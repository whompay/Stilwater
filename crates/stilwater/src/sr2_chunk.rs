// SPDX-License-Identifier: Apache-2.0
//! Static shared-buffer meshes in SR2 PC version 121 city chunks.
use anyhow::{Context, Result, ensure};
use glam::{Affine3A, Mat3, Vec3};
use sr_formats::sr2_material::{Sr2Material, Sr2TexSlot};
use sr_render::{AlphaMode, DecalParams, DrawKind};
use sr_render::{DrawRange, MeshData};
use std::collections::{BTreeMap, HashMap};

struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}
impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(n).context("chunk offset overflow")?;
        let bytes = self
            .bytes
            .get(self.pos..end)
            .context("truncated chunk section")?;
        self.pos = end;
        Ok(bytes)
    }
    fn align(&mut self, n: usize) -> Result<()> {
        self.take(self.pos.next_multiple_of(n) - self.pos)?;
        Ok(())
    }
    fn count(&mut self) -> Result<usize> {
        Ok(word(self.take(4)?, 0))
    }
}
fn word(b: &[u8], i: usize) -> usize {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as usize
}
fn short(b: &[u8], i: usize) -> usize {
    u16::from_le_bytes(b[i..i + 2].try_into().unwrap()) as usize
}
fn vector(b: &[u8], i: usize) -> Vec3 {
    Vec3::new(
        f32::from_bits(word(b, i) as u32),
        f32::from_bits(word(b, i + 4) as u32),
        f32::from_bits(word(b, i + 8) as u32),
    )
}

pub struct CityChunk {
    pub mesh: MeshData,
    pub colors: HashMap<String, DiffuseColor>,
    pub collision_vertices: Vec<[f32; 3]>,
    pub collision_triangles: Vec<[u32; 3]>,
}

/// Material-specific diffuse variants. Two-tone shaders use bitmap alpha to mix the two colors.
pub struct DiffuseColor {
    pub source: String,
    pub low: [f32; 3],
    pub high: [f32; 3],
    pub gain: f32,
}
impl DiffuseColor {
    pub fn apply(&self, pixels: &mut [u8]) {
        for p in pixels.chunks_exact_mut(4) {
            let mask = p[3] as f32 / 255. * self.gain;
            for i in 0..3 {
                let tint = self.low[i] + mask * (self.high[i] - self.low[i]);
                p[i] = (p[i] as f32 * self.gain * tint).round().clamp(0., 255.) as u8;
            }
        }
    }
}

/// UV multipliers from the first packed vertex constant (c24 in the PC effects).
fn uv_scales(m: &Sr2Material) -> [[f32; 2]; 3] {
    let unit = [1.; 2];
    let pair = |i: usize| m.consts_a.get(i..i + 2).map_or(unit, |p| [p[0], p[1]]);
    let uses = |names: &[&str]| {
        names
            .iter()
            .any(|n| sr_hash::volition_crc(n.as_bytes()) == m.shader)
    };
    if uses(&[
        "bb-standard_s",
        "bb-standard-ns_s",
        "bb-blend1_s",
        "bb-blend1-ns_s",
        "bb-tod-window1_s",
    ]) {
        [unit, pair(0), pair(2)]
    } else if uses(&["sr2-twotonediffusedecal_s", "bb-simpledecal1_s"]) {
        [
            if uses(&["sr2-twotonediffusedecal_s"]) {
                pair(0)
            } else {
                unit
            },
            pair(2),
            unit,
        ]
    } else if uses(&[
        "bb-floatingdecal1_s",
        "bb-simplediffusedecal_s",
        "bb-blend2_s",
        "bb-blend2-ns_s",
    ]) {
        [unit, pair(0), unit]
    } else {
        [unit; 3]
    }
}

fn material_draws(
    m: &Sr2Material,
    names: &[String],
    first: u32,
    count: u32,
    colors: &mut HashMap<String, DiffuseColor>,
) -> Vec<DrawRange> {
    let shader = |name: &str| sr_hash::volition_crc(name.as_bytes()) == m.shader;
    let slot = |i: usize| match m.slots.get(i)?.as_ref()? {
        Sr2TexSlot::Index(i) => names
            .get((*i & 0xffff) as usize)
            .filter(|n| !n.starts_with("missing") && n.as_str() != "flat-normalmap.tgn")
            .map(|n| crate::sr2_assets::key(n)),
        _ => None,
    };
    let value = |i: usize| m.consts_b.get(i).copied().unwrap_or(1.);
    let rgb = |i| [value(i), value(i + 1), value(i + 2)];
    if std::env::var_os("STILWATER_MAT69").is_some() { // move69: material dump (window glass probe), log only
        let names69: Vec<String> = (0..m.slots.len()).map(|i| slot(i).unwrap_or_else(|| "-".into())).collect();
        if names69.iter().any(|n| n.contains("ref") || n.ends_with("_gl.tga") || n.contains("glass")) {
            println!("mat69 shader {:08x} tris {} slots {:?} a {:?} b {:?}", m.shader, count / 3, names69, m.consts_a, m.consts_b);
        }
    }
    #[cfg(test)]
    crate::sr2_look89::note89(m, first, count, (0..m.slots.len()).map(|i| slot(i).unwrap_or_else(|| "-".into())).collect()); // look89: probe (tests only)
    #[cfg(test)]
    crate::sr2_city84::note_mat84(m.shader, count as usize / 3, (0..m.slots.len()).map(|i| slot(i).unwrap_or_else(|| "-".into())).collect()); // city84: probe (tests only)
    #[cfg(test)]
    crate::sr2_sky85::note85(m.shader, count as usize / 3, (0..m.slots.len()).map(|i| slot(i).unwrap_or_else(|| "-".into())).collect(), &m.consts_b); // sky85: probe (tests only)
    let reversed = shader("bb-simplediffusedecal_s");
    let diffuse = slot(usize::from(reversed));
    #[cfg(test)]
    if diffuse.as_deref().is_some_and(|d| d.contains("shadowcircle")) { // docks77: probe (tests only)
        let names77: Vec<String> = (0..m.slots.len()).map(|i| slot(i).unwrap_or_else(|| "-".into())).collect();
        println!("docks77m shader {:08x} tris {} slots {names77:?} a {:?} b {:?}", m.shader, count / 3, m.consts_a, m.consts_b);
        SHADER77.with(|v| v.borrow_mut().push(m.shader));
    }
    // docks77: retail sr2-simplediffuse1_s + genshadowcircle.tga = fake blob-shadow card (multiply-style, no alpha). sr2_chunk140 has a
    // 6-tri plane of it over the whole tss01 docks at y 0 (1.3 m above the deck): drawn Opaque it was the black 'void' (job 9684/9685).
    // No multiply draw kind -> not drawn (GUESSED: loses the small blob shadow). STILWATER_DOCKS77=0 old.
    if docks77_on() && shader("sr2-simplediffuse1_s") && diffuse.as_deref().is_some_and(|d| d.contains("genshadowcircle")) {
        return Vec::new();
    }
    // water78: retail 'wave_killer_gradient.tga' (sr2-simplediffuse1_s) = wave-simulation helper strips at y 0 along the shores
    // (sr2_chunk128: 32 tris, 6 m above the sea): drawn as world geometry it was a flat grey slab over the canal (9769 l_wk_02).
    if crate::sr2_water78::wavek_on() && diffuse.as_deref().is_some_and(|d| d.contains("wave_killer")) {
        return Vec::new();
    }
    // slab86b: retail material with shader crc 0x20557887 and NO texture slots (name not in our shader list) is only used by a few huge
    // untextured low-poly helper models (sr2_chunk146 inst 215: 12 tris, 479 x 450 x 268 m box over downtown, instance flags 0x5000)
    // = never drawn by retail (GUESSED: occluder / visibility volume). Drawn untextured it was the dark plate floating in the sky
    // above the downtown skyline from the tss01 boat (far ring, job 10781). STILWATER_SLAB86=0 old.
    if slab86_on() && m.shader == SLAB86_SHADER && !m.slots.iter().any(|x| x.is_some()) {
        return Vec::new();
    }
    if shader("stencilshadow_cpu_s")
        || diffuse
            .as_deref()
            .is_some_and(|s| s.starts_with("sr2:proxy01_"))
    {
        return Vec::new();
    }
    let draw = |kind, texture| DrawRange {
        first_index: first,
        index_count: count,
        kind,
        texture,
        ..Default::default()
    };
    let decal = |kind, texture, opacity: f32, standalone| {
        let mut d = draw(kind, texture);
        d.decal = Some(DecalParams {
            opacity: opacity.clamp(0., 1.),
            clamp: false,
            standalone,
            edge90: 0, // deco90
        });
        d
    };
    // white87: retail bb-floatingdecal1_s PS (fxo VERIFIED): rgb = Decal_Map * c25 (consts b[4..7] = decal colour), alpha = tex.a * c25.w * c24.y.
    // Ours ignored c25: the 'white_flat.tga' colour decals (Sloppy Seconds facade: pale-blue painted shapes b[4..6] 0.27 0.39 0.50) were
    // drawn WHITE at 35 % = the pale flat panels on the facade (user87 shot). STILWATER_WHITE87=0 old.
    if crate::sr2_white87::on() && shader("bb-floatingdecal1_s") {
        let mut tex = diffuse;
        tint87(&mut tex, rgb(4), colors);
        return vec![decal(DrawKind::Decal1, tex, value(1) * value(7).clamp(0., 1.), true)];
    }
    if shader("bb-floatingdecal1_s") {
        return vec![decal(DrawKind::Decal1, diffuse, value(1), true)];
    }
    // white87: retail sr2-simplesign_s (crc 0x1da08480, name VERIFIED from common.vpp_pc fxo list) was not in our shader list -> drawn as
    // a plain opaque Diffuse_Map. Its Diffuse is mostly 'white_flat.tga' with the colour in c25 = consts b[4..7] (PS VERIFIED:
    // albedo = Diffuse*c25, lerp Decal_Map_1*c26 (b[8..11]) by a*c26.w*c24.x (uv0 GUESSED Decal0), lerp Decal_Map_2 by a*c24.y on TEXCOORD1)
    // = 329 draws / 362k tris of WHITE untextured boxes city-wide (store fittings, poles, sign boxes). STILWATER_WHITE87=0 old.
    if crate::sr2_white87::on() && m.shader == crate::sr2_white87::SIMPLESIGN {
        let mut base = draw(DrawKind::Opaque, diffuse);
        tint87(&mut base.texture, rgb(4), colors);
        if crate::sr2_look89::deco90() && base.texture.is_none() { base.texture = Some(crate::sr2_look89::flat90(rgb(4))); } // deco90: empty Diffuse slot = c25 colour, not the grey checker
        let mut out = vec![base];
        if let Some(t) = slot(1).filter(|n| !n.contains("missing")) {
            let mut t = Some(t);
            tint87(&mut t, rgb(8), colors);
            out.push(decal(DrawKind::Decal0, t, value(0) * value(11), false));
        }
        if let Some(t) = slot(2).filter(|n| !n.contains("missing")) {
            out.push(decal(DrawKind::Decal1, Some(t), value(1), false));
        }
        return out;
    }
    // perf71: bb-glass1/2/3 = see-through tinted glass (tint = consts b[0..3]; the reflection map is slot 2 in
    // glass1/2 and slot 0 in glass3). Was: drawn OPAQUE with slot 0 as diffuse = the reflection photo
    // (refgenericinside: 'flat outdoor image' in the prison windows) or a fake-interior wall. Alpha GUESSED.
    // The renderer turns '<rgba71 r g b a>' into a 1x1 texture. STILWATER_GLASS71=0 = old.
    if glass71_on() && (shader("bb-glass1_s") || shader("bb-glass2_s") || shader("bb-glass3_s")) {
        let t = (if crate::sr2_look89::deco90() && !shader("bb-glass3_s") { crate::sr2_look89::glass_rgb90(rgb(0), value(6)) } else { rgb(0) }).map(|v| (v.clamp(0., 1.) * 255.).round() as u8); // deco90: glass_rgb90
        let a90 = if crate::sr2_look89::deco90() && !shader("bb-glass3_s") { crate::sr2_look89::glass_alpha90(value(6)) } else { glass71_alpha() }; // deco90: retail c25.z opacity
        let mut out = vec![draw(DrawKind::Blend, Some(format!("<rgba71 {} {} {} {}>", t[0], t[1], t[2], a90)))];
        if !shader("bb-glass3_s") {
            for i in 0..2 {
                // glass overlays with alpha (wire mesh, dirt, bottle labels); not the fake-interior / wall maps
                if crate::sr2_sloppy93::on() && value(4 + i) < 0.1 { continue; } // sloppy93: retail glass1 PS weights Decal_Map_1/2 by c25.x/c25.y (b[4]/b[5]); Sloppy Seconds storefront tat_glass_gl b[4]=0.05 was drawn at full = pale smudge
                if let Some(tex) = slot(i).filter(|n| { let n = n.to_ascii_lowercase(); n.ends_with("_gl.tga") || n.ends_with("_a.tga") || n.contains("glass") || n.contains("stain")
                    || (crate::sr2_look89::deco90() && i == 0 && value(4) >= 0.5 && !["spec", "ref", "chgrun", "cube"].iter().any(|k| n.contains(k)) && crate::sr2_assets::known90(&n)) }) { // deco90: Decal_Map_1 = bottle labels (c25.x opacity)
                    out.push(draw(DrawKind::Blend, Some(tex)));
                }
            }
        }
        return out;
    }
    // world86e ARCH86: retail sr2-arch_light_s (arch_lighting_dsspot.tga light-pool cards) = additive glow x the retail time-of-day
    // ramp (fxo PS VERIFIED: rgb = tex*c24 * ramp(c8.y; c25.z, c25.w, c26.x, invert c26.y) * (0.5 + 0.5 c25.y), alpha = tex.a*c24.a*c25.x).
    // Drawn Opaque they were the white 'egg' cards (city84 #2). Here: standalone DrawKind::Night layer (global win85 ramp; GUESSED blend ONE,ONE).
    if crate::sr2_world86::arch86() && shader("sr2-arch_light_s") {
        let inv = value(9) > 0.5;
        let k = (0.5 + 0.5 * value(5)).clamp(0.0, 1.0) * (value(3) * value(4)).clamp(0.0, 1.0) * crate::sr2_world86::arch86_g();
        let c = rgb(0).map(|v| (v.clamp(0.0, 1.0) * k).clamp(0.0, 1.0));
        crate::sr2_world86::note_arch86(&diffuse, &m.consts_b, inv, count / 3);
        if inv || c.iter().cloned().fold(0.0f32, f32::max) < 0.01 { return Vec::new(); }
        return vec![DrawRange { first_index: first, index_count: count, kind: DrawKind::Night, texture: diffuse, night: Some(c.map(|v| v + 5.0)), ..Default::default() }];
    }
    let terrain = shader("bb-terrain1_s");
    let blend1 = shader("bb-blend1_s") || shader("bb-blend1-ns_s");
    let blend2 = shader("bb-blend2_s") || shader("bb-blend2-ns_s");
    let standard =
        shader("bb-standard_s") || shader("bb-standard-ns_s") || shader("bb-tod-window1_s");
    let two = shader("sr2-twotonediffusedecal_s") || shader("sr-twotonediffuse_s");
    let simple_decal = shader("bb-simpledecal1_s");
    let mut base = draw(DrawKind::Opaque, diffuse);
    if crate::sr2_look89::deco90() && base.texture.as_deref().is_some_and(|n| !crate::sr2_assets::known90(n)) { base.texture = None; } // deco90: bitmap in no retail peg -> flat tint below
    base.normal = (0..m.slots.len())
        .filter_map(slot)
        .find(|n| n.ends_with(".tgn"));
    if two
        || terrain
        || blend1
        || blend2
        || base.texture.as_deref().is_some_and(|n| {
            [
                "_co.tga", "_dt.tga", "_rb.tga", "_ma.tga", "_wo.tga", "_gv.tga",
            ]
            .iter()
            .any(|suffix| n.ends_with(suffix))
        })
    {
        base.alpha = Some(AlphaMode::Opaque);
    }
    if shader("bb-water1_s") || shader("sr2-water3_s") {
        base.kind = DrawKind::Water;
        if crate::sr2_water78::mat_on() { // water78: SR2 water material with the retail sr2: maps (was the SR1 default, never resident)
            let s78: Vec<Option<String>> = (0..m.slots.len()).map(|i| slot(i)).collect();
            base.water = Some(Box::new(crate::sr2_water78::material(shader("bb-water1_s"), &s78, &m.consts_a, &m.consts_b)));
        }
    }
    #[cfg(test)]
    if base.kind == DrawKind::Water || ["water", "ocean", "wave"].iter().any(|k| (0..m.slots.len()).filter_map(slot).any(|n| n.to_ascii_lowercase().contains(k))) { // water78: probe (tests only)
        let names78: Vec<String> = (0..m.slots.len()).map(|i| slot(i).unwrap_or_else(|| "-".into())).collect();
        println!("water78m shader {:08x} kind {:?} first {first} tris {} flags {:08x} unk {:?} {} slots {names78:?} a {:?} b {:?} hi {:?}", m.shader, base.kind, count / 3, m.flags, m.unk, m.unk_i, m.consts_a, m.consts_b, m.range_hi);
    }
    let tinted = |tex: &mut Option<String>,
                  low: [f32; 3],
                  high: [f32; 3],
                  gain: f32,
                  colors: &mut HashMap<String, DiffuseColor>| {
        if low == [1.; 3] && high == low && gain == 1. {
            return;
        }
        if let Some(source) = tex {
            let key = format!(
                "{}@{:x?}{:x?}{:x}",
                source,
                low.map(f32::to_bits),
                high.map(f32::to_bits),
                gain.to_bits()
            );
            colors.entry(key.clone()).or_insert_with(|| DiffuseColor {
                source: source.clone(),
                low,
                high,
                gain,
            });
            *source = key;
        }
    };
    if two {
        tinted(&mut base.texture, rgb(4), rgb(8), value(1), colors);
    } else if standard
        || simple_decal
        || terrain
        || blend1
        || blend2
        || shader("bb-simple1_s")
        || shader("bb-simple2_s")
        || shader("bb-simple3_s")
    {
        tinted(&mut base.texture, rgb(0), rgb(0), 1., colors);
    } else if reversed {
        tinted(&mut base.texture, rgb(4), rgb(4), 1., colors);
    }
    // deco90: empty Diffuse slot (bb-chrome1 / bb-standard(-ns) with only decals / sr2-bink1 screens / carpaint in interiors) drew the
    // grey '<missing>' checker = the user's 'untextured objects'. Retail: default texture x material tint (GUESSED white default).
    if crate::sr2_look89::deco90() && base.texture.is_none() && base.kind == DrawKind::Opaque {
        let c = if shader("sr2-bink1_s") { [0.05; 3] } else if two || reversed { rgb(4) } else { rgb(0) };
        base.texture = Some(crate::sr2_look89::flat90(c));
    }
    let mut out = vec![base];
    if terrain || blend2 {
        if let (Some(second), Some(mask)) = (slot(1), slot(2)) {
            let mut layer = draw(
                if terrain {
                    DrawKind::Terrain
                } else {
                    DrawKind::Terrain0
                },
                Some(second),
            );
            layer.normal = Some(mask);
            tinted(&mut layer.texture, rgb(4), rgb(4), 1., colors);
            out.push(layer);
        }
    }
    let mut detail = |kind, index, opacity| {
        if let Some(tex) = slot(index) {
            let mut d = decal(kind, Some(tex), value(opacity), false);
            if crate::sr2_look89::deco90() && let Some(p) = d.decal.as_mut() { p.edge90 = crate::sr2_look89::edge90(&m.extra, index); } // deco90: retail sampler CLAMP
            out.push(d);
        }
    };
    if standard {
        detail(DrawKind::Decal1, 1, 5);
        detail(DrawKind::Decal2, 2, 6);
    }
    if blend1 {
        detail(DrawKind::Decal1, 2, 9);
        detail(DrawKind::Decal2, 3, 10);
    }
    if blend2 {
        detail(DrawKind::Decal1, 3, 9);
    }
    if simple_decal {
        detail(DrawKind::Decal1, 3, 13);
    }
    if two && shader("sr2-twotonediffusedecal_s") {
        detail(DrawKind::Decal1, 3, 2);
    }
    if reversed {
        detail(DrawKind::Decal1, 0, 0);
    }
    out
}

/// white87: constant-colour tint of a diffuse key (same DiffuseColor key scheme as material_draws' `tinted`, gain 1).
fn tint87(tex: &mut Option<String>, c: [f32; 3], colors: &mut HashMap<String, DiffuseColor>) {
    if c == [1.; 3] { return; }
    if let Some(source) = tex {
        let key = format!("{}@{:x?}{:x?}{:x}", source, c.map(f32::to_bits), c.map(f32::to_bits), 1f32.to_bits());
        colors.entry(key.clone()).or_insert_with(|| DiffuseColor { source: source.clone(), low: c, high: c, gain: 1. });
        *source = key;
    }
}

/// docks77: STILWATER_DOCKS77=0 = old (tss01 docks blob-shadow plane drawn opaque, <stem>_props companion chunks not streamed).
pub(crate) fn docks77_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_DOCKS77").map_or(true, |v| v.trim() != "0") /* coord77: default ON, 9687 deck visible */)
}

#[cfg(test)]
thread_local! { pub(crate) static SHADER77: std::cell::RefCell<Vec<u32>> = const { std::cell::RefCell::new(Vec::new()) }; } // docks77: probe

/// perf71: STILWATER_GLASS71=0 = old opaque glass, =1 = see-through glass in every chunk.
/// perf72: default (unset) = see-through glass in interior chunks only (sr2_int*: VERIFIED job 8820 tss01 holding-area
/// window, out/s72/perf72/cmp_window_75.jpg); city chunks keep the old path until a city glass pane is checked.
fn glass71_on() -> bool {
    static V: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    match *V.get_or_init(|| match std::env::var("STILWATER_GLASS71").as_deref() { Ok("1") => Some(true), Ok("0") => Some(false), _ => None }) {
        Some(v) => v,
        None => INTERIOR72.with(|c| c.get()),
    }
}
thread_local! {
    /// perf72: the chunk being decoded on this thread is an interior (sr2_int*).
    static INTERIOR72: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
/// perf71: glass opacity 0..255 (STILWATER_GLASS71_ALPHA, default 90 = 35 %, GUESSED).
fn glass71_alpha() -> u8 {
    static V: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_GLASS71_ALPHA").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(90))
}

fn collision(r: &mut Cursor<'_>) -> Result<(Vec<[f32; 3]>, Vec<[u32; 3]>)> {
    let n = r.count()?;
    let verts = r
        .take(n * 12)?
        .chunks_exact(12)
        .map(|v| {
            let p = vector(v, 0);
            [-p.x, p.y, p.z]
        })
        .collect::<Vec<_>>();
    let n = r.count()?;
    let starts = r.take(n * 3)?;
    let count = r.count()?;
    let faces = r.take(count * 4)?;
    let n = r.count()?;
    r.take(n * 12)?;
    let mut tris = Vec::with_capacity(count);
    // Each non-empty 24-bit entry starts the run of faces whose lowest vertex is that
    // table index. Two seven-bit positive deltas encode the other two vertices.
    let mut end = count;
    for (base, b) in starts.chunks_exact(3).enumerate().rev() {
        let first = u32::from_le_bytes([b[0], b[1], b[2], 0]) as usize;
        if first == 0xffffff {
            continue;
        }
        ensure!(first <= end, "invalid collision face range");
        for f in faces[first * 4..end * 4].chunks_exact(4) {
            let bits = word(f, 0);
            let second = base + ((bits >> 2) & 127);
            let third = second + ((bits >> 9) & 127);
            ensure!(third < verts.len(), "collision vertex outside chunk");
            let (a, b, c) = (base as u32, second as u32, third as u32);
            tris.push(if bits & (1 << 30) == 0 {
                [a, c, b]
            } else {
                [a, b, c]
            });
        }
        end = first;
    }
    ensure!(end == 0, "unreferenced collision face range");
    Ok((verts, tris))
}

pub fn decode(cpu: &[u8], gpu: &[u8], name: &str) -> Result<CityChunk> {
    decode_skip(cpu, gpu, name, &std::collections::HashSet::new())
}

/// sr2story55: `decode` without the instances in `skip` (cutscene 'Level Object Hide').
pub fn decode_skip(cpu: &[u8], gpu: &[u8], name: &str, skip: &std::collections::HashSet<usize>) -> Result<CityChunk> {
    decode_filter(cpu, gpu, name, skip, None)
}

/// door61: only the instances in `only` (a door leaf split out of its chunk; collision fields = the whole chunk's).
pub fn decode_only(cpu: &[u8], gpu: &[u8], name: &str, only: &std::collections::HashSet<usize>) -> Result<CityChunk> {
    decode_filter(cpu, gpu, name, &std::collections::HashSet::new(), Some(only))
}

/// slab86b: helper-volume shader (see material_draws); STILWATER_SLAB86=0 = drawn (old).
const SLAB86_SHADER: u32 = 0x2055_7887;
fn slab86_on() -> bool { static K: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *K.get_or_init(|| { let v = std::env::var("STILWATER_SLAB86").map_or(true, |v| v.trim() != "0"); log::info!("slab86b: helper-volume material {:#010x} not drawn {v} (STILWATER_SLAB86=0 old)", SLAB86_SHADER); v }) }
/// slab86b: probe log of planar low-poly instances in the mid/far ring decodes (STILWATER_SLAB86_LOG=1).
fn slab86_log() -> bool { static K: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *K.get_or_init(|| std::env::var("STILWATER_SLAB86_LOG").is_ok_and(|v| v == "1")) }
fn decode_filter(cpu: &[u8], gpu: &[u8], name: &str, skip: &std::collections::HashSet<usize>, only: Option<&std::collections::HashSet<usize>>) -> Result<CityChunk> { // door61: + only
    INTERIOR72.with(|c| c.set(name.to_ascii_lowercase().rsplit(['/', '\\']).next().unwrap_or("").starts_with("sr2_int"))); // perf72
    if crate::sr2_look89::deco90() && crate::sr2_int87::keep(name.to_ascii_lowercase().rsplit(['/', '\\']).next().unwrap_or("").trim_end_matches(".chunk_pc")) { INTERIOR72.with(|c| c.set(true)); } // deco90: int87 store sub-chunks (sr2_chunkNNN_<x>) get the see-through interior glass too
    let mut r = Cursor { bytes: cpu, pos: 0 };
    let header = r.take(256)?;
    ensure!(
        word(header, 0) == 0xbbcaca12 && word(header, 4) == 121,
        "unsupported SR2 chunk"
    );
    let n = r.count()?;
    r.take(n * 4)?;
    let mut textures = Vec::new();
    for _ in 0..n {
        let len = cpu[r.pos..]
            .iter()
            .position(|&x| x == 0)
            .context("unterminated texture name")?;
        textures
            .push(String::from_utf8_lossy(r.take(len + 1)?.split_last().unwrap().1).to_lowercase());
    }
    r.align(16)?;
    let counts = r.take(32)?;
    let models = word(counts, 0);
    r.take(models * 24)?;
    r.align(16)?;
    let instances = r.take(word(counts, 4) * 96)?;
    for (at, size) in [(12, 100), (16, 52)] {
        r.align(16)?;
        r.take(word(counts, at) * size)?;
    }
    r.align(16)?;
    let (collision_vertices, collision_triangles) = collision(&mut r)?;
    r.align(16)?;
    let mopp = r.count()?;
    r.align(16)?;
    r.take(mopp)?;
    r.align(4)?;
    r.take(24)?;
    r.align(16)?;
    let headers = r.take(word(counts, 8) * 20)?;
    let mut g = Cursor { bytes: gpu, pos: 0 };
    let mut banks = Vec::new();
    let mut phys = Vec::new();
    let mut index_count = 0;
    for h in headers.chunks_exact(20) {
        for bank in r.take(short(h, 2) * 16)?.chunks_exact(16) {
            let (stride, count) = (short(bank, 2), word(bank, 4));
            if short(h, 0) == 7 {
                phys.push((count, word(h, 4)));
                continue;
            }
            ensure!(
                stride >= 12 && stride >= 12 + 2 * bank[0] as usize + 4 * bank[1] as usize,
                "invalid vertex stride"
            );
            #[cfg(test)]
            crate::sr2_city84::note_bank84(stride, bank[0], bank[1], g.bytes.get(g.pos..g.pos + stride).unwrap_or(&[])); // city84: probe (tests only)
            banks.push((
                g.take(stride * count)?,
                stride,
                12 + 2 * bank[0] as usize,
                bank[1],
            ));
            g.align(16)?;
            index_count = word(h, 4);
        }
    }
    let indices = g.take(index_count * 2)?;
    r.align(16)?;
    for (v, i) in phys {
        r.take(v * 12)?;
        r.align(16)?;
        r.take(i * 2)?;
        r.align(16)?;
    }
    let block = sr_formats::sr2_material::parse_material_block(cpu, r.pos)?;
    r.pos = block.end;
    for &(_, _, n, _) in &block.bindings {
        r.take(n as usize * 4)?;
    }
    let uv_scales: Vec<_> = block.materials.iter().map(uv_scales).collect();
    let mut batches = Vec::new();
    for _ in 0..models {
        let model = r.take(40)?;
        r.align(16)?;
        let mut lengths = [0; 2];
        for (j, len) in lengths.iter_mut().enumerate() {
            if word(model, 32 + 4 * j) != 0 {
                *len = short(r.take(12)?, 2);
                r.align(16)?;
            }
        }
        batches.push(r.take(lengths[0] * 16)?);
        r.take(lengths[1] * 16)?;
    }
    let mut mesh = MeshData {
        name: name.into(),
        ..Default::default()
    };
    let mut groups: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
    let min85 = crate::sr2_boat85::MIN85.with(|c| c.get()); // boat85: mid-ring decode drops instances smaller than this (m)
    for (k, obj) in instances.chunks_exact(96).enumerate() {
        if skip.contains(&k) || only.is_some_and(|o| !o.contains(&k)) { continue; } // sr2story55 (door61: + only)
        let mut mark85 = (min85 > 0.).then(|| (mesh.positions.len(), Vec::<(usize, usize)>::new())); // boat85
        if slab86_log() { // slab86b: probe - every instance using the helper-volume shader or instance flag 0x4000 (any ring)
            let uses = batches.get(word(obj, 88)).map(|d| d.chunks_exact(16).filter(|b| short(b, 14) < block.materials.len()).map(|b| block.materials[short(b, 14)].shader).collect::<Vec<_>>()).unwrap_or_default();
            if word(obj, 92) & 0x4000 != 0 || uses.contains(&SLAB86_SHADER) {
                let sm: Vec<String> = block.materials.iter().filter(|m| m.shader == SLAB86_SHADER).map(|m| format!("slots {} a {:?} b {:?} flags {:#x} unk {:?}", m.slots.len(), m.consts_a, m.consts_b, m.flags, m.unk)).collect();
                log::info!("slab86b: pop {name} inst {k} model {} iflags {:#x} pos {:.0} {:.0} {:.0} shaders {:08x?} mat {:?}", word(obj, 88), word(obj, 92), -vector(obj, 0).x, vector(obj, 0).y, vector(obj, 0).z, uses, sm);
            }
        }
        let transform = Affine3A::from_mat3_translation(
            Mat3::from_cols(vector(obj, 12), vector(obj, 24), vector(obj, 36)),
            vector(obj, 0),
        );
        let Some(draws) = batches.get(word(obj, 88)) else {
            continue;
        };
        if let Some((px, pz, pr)) = crate::sr2_white87::probe() && glam::Vec2::new(-vector(obj, 0).x - px, vector(obj, 0).z - pz).length() < pr { // white87: probe log
            let mats: Vec<String> = draws.chunks_exact(16).filter(|d| short(d, 14) < block.materials.len()).map(|d| { let m = &block.materials[short(d, 14)]; let tx = m.slots.iter().map(|s| match s { Some(Sr2TexSlot::Index(i)) => textures.get((*i & 0xffff) as usize).cloned().unwrap_or_else(|| format!("#{i}")), Some(_) => "?".into(), None => "-".into() }).collect::<Vec<_>>().join("+"); format!("m{} {} f{:x} n{} [{tx}] b{:?}", short(d, 14), crate::sr2_white87::shader_name(m.shader), m.flags, short(d, 12), m.consts_b.iter().take(8).map(|v| (v * 100.).round() / 100.).collect::<Vec<_>>()) }).collect();
            log::info!("white87: {name} inst {k} model {} iflags {:#x} pos {:.1} {:.1} {:.1} draws {mats:?}", word(obj, 88), word(obj, 92), -vector(obj, 0).x, vector(obj, 0).y, vector(obj, 0).z);
        }
        for draw in draws.chunks_exact(16) {
            // Non-render batches use 0xffff and address a different vertex stream.
            if short(draw, 14) >= block.materials.len() {
                continue;
            }
            let Some(&(data, stride, uv_offset, uv_count)) = banks.get(word(draw, 0)) else {
                continue;
            };
            let (start, count) = (word(draw, 4), short(draw, 12));
            let Some(strip) = indices.get(start * 2..(start + count) * 2) else {
                continue;
            };
            let Some(max) = strip.chunks_exact(2).map(|b| short(b, 0)).max() else {
                continue;
            };
            let base = word(draw, 8);
            let Some(verts) = data.get(base * stride..(base + max + 1) * stride) else {
                continue;
            };
            let first = mesh.positions.len() as u32;
            for v in verts.chunks_exact(stride) {
                let p = transform.transform_point3(vector(v, 0));
                mesh.positions.push([-p.x, p.y, p.z]);
                let normal = if uv_offset >= 16 {
                    let packed =
                        Vec3::new(v[12] as f32, v[13] as f32, v[14] as f32) - Vec3::splat(127.);
                    transform.transform_vector3(packed).normalize_or(Vec3::Y)
                } else {
                    Vec3::Y
                };
                mesh.normals.push([-normal.x, normal.y, normal.z]);
                // Retail PC vertex shaders unpack signed short UVs with 1 / 1024.
                let scales = uv_scales[short(draw, 14)];
                let uv = |set: usize| {
                    if set >= uv_count as usize {
                        return [0.; 2];
                    }
                    let at = uv_offset + 4 * set;
                    [
                        short(v, at) as i16 as f32 / 1024. * scales[set][0],
                        short(v, at + 2) as i16 as f32 / 1024. * scales[set][1],
                    ]
                };
                mesh.uvs.push(uv(0));
                mesh.uvs1.push(uv(1));
                mesh.uvs2.push(uv(2));
            }
            if let Some((_, lens)) = mark85.as_mut() { let m = short(draw, 14); if !lens.iter().any(|x| x.0 == m) { lens.push((m, groups.get(&m).map_or(0, |v| v.len()))); } } // boat85
            let out = groups.entry(short(draw, 14)).or_default();
            for i in 2..count {
                let a = short(strip, 2 * i - 4) as u32 + first;
                let b = short(strip, 2 * i - 2) as u32 + first;
                let c = short(strip, 2 * i) as u32 + first;
                if a != b && b != c && a != c {
                    out.extend(if i % 2 == 0 { [a, c, b] } else { [a, b, c] });
                }
            }
        }
        if let Some((p0, lens)) = mark85 && p0 < mesh.positions.len() { // boat85: small instance (prop) -> not drawn at range
            let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            for p in &mesh.positions[p0..] { lo = lo.min(Vec3::from(*p)); hi = hi.max(Vec3::from(*p)); }
            // stream86: a big flat low-poly sheet (<= 8 tris, < 0.6 m thick, > 1500 m2) far away = retail helper geometry that never
            // shows (sky/ground cards, shadow/occluder sheets): drawn as a floating dark slab over the skyline in the FAR ring (10747)
            let ntri: usize = lens.iter().map(|&(m, l)| groups.get(&m).map_or(0, |v| v.len().saturating_sub(l)) / 3).sum();
            let ext = hi - lo; let (thin, a2) = { let mut e = [ext.x, ext.y, ext.z]; e.sort_by(|a, b| a.total_cmp(b)); (e[0], e[1] * e[2]) };
            let sheet86 = ntri <= 8 && thin < 0.6 && a2 > 1500.;
            if sheet86 { log::info!("stream86: {name} inst {k} model {} flat sheet {ntri} tris {:.0}x{:.0}x{:.0} m at y {:.0}..{:.0} (x {:.0} z {:.0}) mats {:?} -> not drawn at range", word(obj, 88), ext.x, ext.y, ext.z, lo.y, hi.y, (lo.x + hi.x) * 0.5, (lo.z + hi.z) * 0.5, lens.iter().map(|x| format!("{:08x}", block.materials[x.0].shader)).collect::<Vec<_>>()); }
            if slab86_log() && (ntri <= 64 || hi.y > 100.) && (hi - lo).max_element() >= min85 && !sheet86 { // slab86b: probe - planar low-poly instances kept at range (any tilt)
                let tris: Vec<[Vec3; 3]> = lens.iter().flat_map(|&(m, l)| groups.get(&m).map(|v| v[l.min(v.len())..].chunks_exact(3).map(|t| [Vec3::from(mesh.positions[t[0] as usize]), Vec3::from(mesh.positions[t[1] as usize]), Vec3::from(mesh.positions[t[2] as usize])]).collect::<Vec<_>>()).unwrap_or_default()).collect();
                let area: f32 = tris.iter().map(|t| (t[1] - t[0]).cross(t[2] - t[0]).length() * 0.5).sum();
                if let Some(big) = tris.iter().max_by(|a, b| (a[1] - a[0]).cross(a[2] - a[0]).length().total_cmp(&(b[1] - b[0]).cross(b[2] - b[0]).length())) {
                    let n = (big[1] - big[0]).cross(big[2] - big[0]).normalize_or_zero();
                    let dev = mesh.positions[p0..].iter().map(|p| (Vec3::from(*p) - big[0]).dot(n).abs()).fold(0f32, f32::max);
                    if (area > 600. && dev < 2.0) || hi.y > 100. {
                        let mats: Vec<String> = lens.iter().map(|x| { let m = &block.materials[x.0]; let tx = m.slots.iter().flatten().filter_map(|s| if let Sr2TexSlot::Index(i) = s { textures.get((*i & 0xffff) as usize).cloned() } else { None }).collect::<Vec<_>>().join("+"); format!("{:08x}/f{:x}/{tx}", m.shader, m.flags) }).collect();
                        log::info!("slab86b: {name} inst {k} model {} iflags {:#x} plane {ntri} tris area {area:.0} m2 dev {dev:.2} n {:.2} {:.2} {:.2} lo {:.0} {:.0} {:.0} hi {:.0} {:.0} {:.0} mats {mats:?}", word(obj, 88), word(obj, 92), n.x, n.y, n.z, lo.x, lo.y, lo.z, hi.x, hi.y, hi.z);
                    }
                }
            }
            if (hi - lo).max_element() < min85 || sheet86 {
                mesh.positions.truncate(p0); mesh.normals.truncate(p0); mesh.uvs.truncate(p0); mesh.uvs1.truncate(p0); mesh.uvs2.truncate(p0);
                for (m, l) in lens { if let Some(v) = groups.get_mut(&m) { v.truncate(l); } }
            }
        }
    }
    if crate::sr2_flicker95::on() && crate::sr2_white87::on() { // flicker95: retail simplesign wall paint is coplanar with its wall -> z-fight flicker; lift it 3 mm
        let n95 = crate::sr2_flicker95::lift_signs(&mut mesh.positions, &mesh.normals, &groups, |m| block.materials[m].shader == crate::sr2_white87::SIMPLESIGN);
        if n95 > 0 { log::debug!("flicker95: {name}: {n95} simplesign vertices lifted"); }
    }
    let mut colors = HashMap::new();
    for (mat, indices) in groups {
        if indices.is_empty() {
            continue;
        }
        if std::env::var_os("STILWATER_MAT69").is_some() && [0xedfab65bu32, 0xefbc0802, 0xee7e6235].contains(&block.materials[mat].shader) { // perf72: where is this glass
            let p = indices.first().and_then(|&i| mesh.positions.get(i as usize)).copied().unwrap_or_default();
            println!("mat72 glass {:08x} chunk {name} tris {} at {:.1} {:.1} {:.1}", block.materials[mat].shader, indices.len() / 3, p[0], p[1], p[2]);
        }
        let mut draws = material_draws(
            &block.materials[mat],
            &textures,
            mesh.indices.len() as u32,
            indices.len() as u32,
            &mut colors,
        );
        if !draws.is_empty() { let g = crate::sr2_sky85::glow85(&block.materials[mat], &textures, mesh.indices.len() as u32, indices.len() as u32, &mut colors); draws.extend(g); } // sky85: retail tod-window lit-window layers
        if !draws.is_empty() {
            mesh.draws.extend(draws);
            mesh.indices.extend(indices);
        }
    }
    mesh.sanitize();
    Ok(CityChunk {
        colors,
        mesh,
        collision_vertices,
        collision_triangles,
    })
}
