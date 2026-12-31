// SPDX-License-Identifier: Apache-2.0
//! City chunk (`.bbchunk_xbox2`) -> render mesh, via `sr-chunk`.
//! The chunk's world meshes are merged into one buffer with one draw range
//! per (material, flags) group, carrying the diffuse texture and the
//! material's normal map name, followed by its layer draws (decals on UV
//! set 1/2, terrain second layers with their blend mask).
//!
//! Material layers (measured with sr-chunk examples/chunk_materials.rs,
//! chunk_decal_uv.rs, chunk_uv_ranges.rs over the stock chunks):
//! - decal slots 0xC596A112 -> UV set 1, 0x5C9FF0A8 -> UV set 2: when a
//!   material has a real decal (not `missing*`), the matching UV set is rarely
//!   collapsed to a point (decal 1: 4% of batches vs 24% for UV2); slots with
//!   `missing-alpha.tga` often have collapsed UVs. Blending = decal alpha.
//!   Decal textures without alpha are not drawn (some shaders blend them by a
//!   mask that is not decoded: 0x6B35C63C / 0x659B238D slot 0xB2A104DF).
//! - terrain 0xC6EF4EFD: layer A 0x79A00DFF on UV0 (normal 0x2A64D843), layer B
//!   0xE0A95C45 on UV1 (= UV0 + (0, 1) in the data), mask 0x2CC5917C on UV2
//!   (0..1 over the lot; `tw_lotc_bl` / `ge_lfblend` grey noise). B is blended
//!   over A by the mask's red channel (direction GUESSED).
//! - 0xE30F5123 / 0x69737865: layers 0x12CB5C0B and 0x8BC20DB1 both on UV0
//!   (UV1 is constant), mask 0x2CC5917C on UV2.
//! - 0x3A094298 (`SUBMESH_FX`) is a plain single-texture shader (props, `_al`
//!   building atlases), drawn as a normal material; its helper volumes
//!   (`flat-green` map-boundary walls etc.) are dropped by sr-chunk.

use sr_chunk::{
    SLOT_DECAL1, SLOT_DECAL2, SLOT_NORMAL, SUBMESH_NORENDER, SUBMESH_POSITION_ONLY, SUBMESH_UV1, SUBMESH_UV2,
    SUBMESH_WATER,
};
use sr_render::{AlphaMode, DecalParams, DrawKind, DrawRange, MeshData};

const SHADER_TERRAIN: u32 = 0xC6EF_4EFD;
const SLOT_TERRAIN_A: u32 = 0x79A0_0DFF;
const SLOT_TERRAIN_B: u32 = 0xE0A9_5C45;
const SLOT_TERRAIN_A_NORMAL: u32 = 0x2A64_D843;
const SLOT_BLEND_MASK: u32 = 0x2CC5_917C;
const SHADERS_BLEND0: [u32; 2] = [0xE30F_5123, 0x6973_7865];
const SLOT_BLEND0_A: u32 = 0x12CB_5C0B;
const SLOT_BLEND0_B: u32 = 0x8BC2_0DB1;
// tex17: retail parameter names (volition_crc, matched against shaders.vpp_xbox2 strings).
const SHADER_TAGGING: u32 = 0xB9C5_8220; // bb-tagging1_s: gang tag spot overlays (no Diffuse_Map)
const SHADER_FLOATING_DECAL: u32 = 0x599F_1C05; // bb-floatingdecal1_s
const DECAL1_OPACITY: u32 = 0x671F_2F0B; // Decal_Map_1_Opacity
const DECAL2_OPACITY: u32 = 0x5E92_13CE; // Decal_Map_2_Opacity
// look54: retail lit windows / neon (night40 findings): bb-tod-window1_s / bb-tod-window2_s with
// Night_Additive_Map (*_LT, square_TL, *_ill, *_add) + Night_Additive_Color, added 19:00-07:00.
const SHADERS_TOD_WINDOW: [u32; 2] = [0x7B64_25DF, 0x7922_9B86];
const SLOT_NIGHT_ADDITIVE: u32 = 0x46AA_914E; // Night_Additive_Map
const NIGHT_ADDITIVE_COLOR: u32 = 0xFF4F_73CD; // Night_Additive_Color (rgb 0..1)

// drive127 WINSPEC127 (#118): tod-window specular slot + consts (volition_crc of the retail fxo ctab names, VERIFIED).
const SLOT_SPEC127: u32 = 0xE848_C9CA; // Specular_Map
const SPEC_COLOR127: u32 = 0xC510_59A6; // Specular_Color
const SPEC_ALPHA127: u32 = 0x73A6_2825; // Specular_Alpha
const SPEC_POWER127: u32 = 0x08CC_10EF; // Specular_Power
const SPEC_AMOUNT127: u32 = 0xCF3C_BD59; // Specular_Map_Amount
/// drive127: STILWATER_WINSPEC127=1 = tod-window sun specular (coord127: default OFF).
/// world128: layer stays default OFF (s128 sweeps 13001/13002: still no visible glint in normal views; retail = narrow sun glint only).
fn winspec127_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_WINSPEC127").as_deref() == Ok("1") /* coord127: default OFF (no visible change, unmeasured cost); =1 on */)
}
/// world128 WINSPEC128 (#118): when the layer is on (WINSPEC127=1), also the tod-window materials WITHOUT a Specular_Map
/// (Specular_Map_Amount 0, retail lerp(1, map, 0)) get it. Default ON, =0 old (map required).
fn winspec128_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_WINSPEC128").as_deref() != Ok("0"))
}

const SELF_ILLUM64: u32 = 0x9F9A_4F60; // sr1look64: Self_Illumination (retail material const)
// sr1look64: bb-standard_s, bb-standard-ns_s, 100742AD (lamp/glass *_me/_gl), 1241FCF4 (liquor-store bulbs/neon).
const SELF64_SHADERS: [u32; 4] = [0xDDC7_1DCA, 0xE5AD_A3BD, 0x1007_42AD, 0x1241_FCF4];

/// sr1look64: SELF64 retail self-illumination on world materials (STILWATER_SELF64=0 = old).
fn self64_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SELF64").as_deref() != Ok("0"))
}

/// look54: STILWATER_WIN54=0 = no lit-window night layers (old).
fn win54_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_WIN54").as_deref() != Ok("0"))
}

pub fn build(data: &[u8], name: &str) -> Result<MeshData, String> {
    build_cs123(data, name).map(|(m, cs, cam)| { let mut m = m; if let Some(c) = cs { m.append(c); } for c in cam { m.append(c); } m }) // play131: + CSCAM131 parts
}

/// play131 CSCAM131 (#169, USER s129 shots 11-13, post-tss02 cutscene tss_main_story_intro): static church objects that stand
/// between the authored cutscene cameras and the actors (ray test devcs129 cs169_occluders, job front12 13023: 'Any other
/// comments?' / Julius-arm cameras 0.6-1.8 m inside CH_DexIntWall01b's box, 'Lin?' / 'wearin blue' camera inside CH_Pillarmain04's
/// box). Each becomes its own GPU part that is skipped while a cutscene camera is inside its bounding box (world.rs chunk_meshes).
/// Retail mechanism unknown (GUESSED: retail does not show them from those cameras). STILWATER_CSCAM131=0 = old (always drawn).
/// Second pass (test cs169_occluders with STILWATER_CS169_SKIP, job front12 13032): behind them CH_DexTrim17 (0.52 m) and the
/// unnamed mesh instance 318 ('#318', no object entry; 0.61 m / 2.17 m) still filled the 'Any other comments?' / 'Lin?' frames.
const CS_CAMOBJS131: &[(&str, &str)] = &[("sr_chunk02_church", "CH_DexIntWall01b"), ("sr_chunk02_church", "CH_Pillarmain04"), ("sr_chunk02_church", "CH_DexTrim17"), ("sr_chunk02_church", "#318")];
pub fn cscam131_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // play150: those walls stood in the way only because the scene was played unturned (slate_church_main yaw 26 deg, SLATE150):
    // with SLATE150 nothing is hidden any more (STILWATER_CSCAM131=1 forces the old hides).
    *ON.get_or_init(|| match std::env::var("STILWATER_CSCAM131").as_deref() { Ok("0") => false, Ok("1") => true, _ => !crate::cutscene::slate150::on() })
}

/// coord123 CSOBJ123 (USER s123 11:33, retail video 1:03 'confirmed, it's not in this video'): static world objects retail does not
/// show in cutscenes - the telephone pole 5_utilityPoleC13 (sr_chunk05) stands right in front of the tss_intro camera at
/// pos 571 -3 290 (#90 pillar: TWINLOD122 turned the streak box into the real pole, still in the way). Like tree107 (black_gum_1),
/// mechanism in retail unknown (GUESSED: the scene's cutscene area clears it). (chunk stem, object name). STILWATER_CSOBJ123=0 = old.
const CS_OBJS123: &[(&str, &str)] = &[("sr_chunk05", "5_utilityPoleC13")];
pub fn csobj123_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CSOBJ123").as_deref() != Ok("0"))
}

/// Chunk mesh + (CSOBJ123) the meshes of its cutscene-hidden objects as a separate mesh (None = none).
/// play131: third value = CSCAM131 objects, one mesh per object (hidden while a cutscene camera is inside its box).
pub fn build_cs123(data: &[u8], name: &str) -> Result<(MeshData, Option<MeshData>, Vec<MeshData>), String> {
    let mut chunk = sr_chunk::parse(data).map_err(|e| format!("{name}: {e}"))?;
    crate::bldmod::cut(&mut chunk, name); // bldmod (USER s160): objects replaced by a custom building are not drawn
    crate::doors::extract(&mut chunk, name); // doors25: swing doors are drawn as entities, cut from the static mesh
    let tex185 = crate::mission::mover185::extract(&mut chunk, data, name); // mover185: scripted moving objects are drawn as entities
    crate::props_dyn::extract(&mut chunk, name); // world27: knockable street props are drawn as entities
    crate::props_dyn::add_textures185(name, tex185); // mover185: their textures are still needed
    crate::int54::extract(&mut chunk, name); // interior54: room shell placeholder meshes are not drawn
    proxy152(&mut chunk, name); // world152 PROXY152 (#17): church: the unnamed 0x80000 low-poly stand-ins are not drawn
    shadowocc156(&mut chunk, name); // int156 SHADOWOCC156: shadow-occluder helper objects (*ShadowOcc*) are not drawn
    al166(&mut chunk, name); // vis166 AL166 (#299): *_alNN low-detail boxes inside detailed chunks are not drawn
    void166(&mut chunk, name); // vis166 VOID166 (#302): interior black backdrop boxes (*Void*, e.g. ArenaVoid) are not drawn
    floor167(&mut chunk, name); // gunfloor167 FLOOR167 (#306): base-chunk room shells of streamed interiors (Tee'N'Ay club floor z-fight) not drawn
    floor152(&mut chunk, name); // door152 FLOOR152: flat unnamed 0x80000 stand-in floor slabs drop 3 cm (vk01 warehouse floor z-fight)
    dedupe115(&mut chunk, name); // cine115 (#17): church office z-fight (coplanar duplicate meshes)
    twinlod122(&mut chunk, name); // cine122 (#90): unnamed 0x80000 twin boxes of named static objects are not drawn
    dupdecal147(&mut chunk, name); // world147 DUPDECAL147 (#257): graffiti / decals drawn twice on coplanar duplicate triangles
    let lname = name.to_ascii_lowercase();
    let hide: Vec<usize> = if csobj123_on() {
        chunk.objects.iter().filter(|o| CS_OBJS123.iter().any(|(c, n)| lname.starts_with(&format!("{c}.")) && o.name.eq_ignore_ascii_case(n))).filter_map(|o| o.instance).collect()
    } else { Vec::new() };
    let cs = if hide.is_empty() { None } else {
        let mut c = chunk.clone();
        c.meshes.retain(|m| hide.contains(&m.instance));
        chunk.meshes.retain(|m| !hide.contains(&m.instance));
        log::info!("csobj123: {name}: {} mesh(es) of {:?} drawn only outside cutscenes", c.meshes.len(), CS_OBJS123.iter().filter(|(c, _)| lname.starts_with(&format!("{c}."))).map(|x| x.1).collect::<Vec<_>>());
        if c.meshes.is_empty() { None } else { Some(finish123(&c, name)?) }
    };
    // play131 CSCAM131: each listed object as its own mesh (cut from the chunk mesh).
    let mut cam131 = Vec::new();
    if cscam131_on() {
        /* world138 CSWALL138: ids in CS_CAMOBJS131 order (CH_DexIntWall01b = first part, world.rs CS_WALL138) */
        let mut ids: Vec<usize> = CS_CAMOBJS131.iter().filter(|(c, _)| lname.starts_with(&format!("{c}."))).flat_map(|(_, n)| chunk.objects.iter().filter(move |o| o.name.eq_ignore_ascii_case(n)).filter_map(|o| o.instance)).collect();
        ids.extend(CS_CAMOBJS131.iter().filter(|(c, _)| lname.starts_with(&format!("{c}."))).filter_map(|(_, n)| n.strip_prefix('#')?.parse::<usize>().ok())); // unnamed mesh instances
        for id in ids {
            let mut c = chunk.clone();
            c.meshes.retain(|m| m.instance == id);
            chunk.meshes.retain(|m| m.instance != id);
            if !c.meshes.is_empty() { cam131.push(finish123(&c, name)?); }
        }
        if !cam131.is_empty() { log::info!("cscam131: {name}: {} object mesh(es) hidden while a cutscene camera is inside their box", cam131.len()); }
    }
    Ok((finish123(&chunk, name)?, cs, cam131))
}

fn finish123(chunk: &sr_chunk::Chunk, name: &str) -> Result<MeshData, String> {
    let mut m = chunk.merged();
    // sr1look64: SELF64 - retail Self_Illumination (0x9F9A4F60, census tests/sr1look64_census.rs: neon_mb*,
    // shop signs, lit panels on bb-tod-window 7B6425DF si 0.1..2.0) travels as the vertex normal length
    // 4 + si (shader.wgsl surface_normal -> si64; trees keep length 2). STILWATER_SELF64=0 = old.
    if self64_on() {
        let mut sc: Vec<(usize, usize, f32)> = Vec::new();
        for s in m.submeshes.iter() {
            // tod-window (7B6425DF/79229B86) carries si 1.0 on nearly every facade/LOD window atlas: there it
            // drives the night layer (WIN54), not a lit-by-day base -> only the plain lit shaders (GUESSED list).
            let si = chunk.materials.get(s.material).filter(|mat| SELF64_SHADERS.contains(&mat.shader)).and_then(|mat| mat.consts.iter().find(|(k, _)| *k == SELF_ILLUM64)).map_or(0.0, |(_, v)| v[0]);
            if si.is_finite() && si >= 0.05 {
                sc.push((s.first_index as usize, s.index_count as usize, si.min(2.0)));
            }
        }
        static SI64_N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let before = SI64_N.fetch_add(sc.len(), std::sync::atomic::Ordering::Relaxed);
        if !sc.is_empty() && before / 200 != (before + sc.len()) / 200 { log::info!("sr1look64 SELF64: {} self-illuminated submeshes so far (last {name})", before + sc.len()); }
        for (a, n, si) in sc {
            let b = (a + n).min(m.indices.len());
            for k in a.min(b)..b {
                let i = m.indices[k] as usize;
                if let Some(v) = m.normals.get_mut(i) {
                    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                    if l > 1e-4 && l.is_finite() {
                        let f = (4.0 + si) / l;
                        v.iter_mut().for_each(|c| *c *= f);
                    }
                }
            }
        }
    }
    // road149 ROAD149 (#267, default ON, =0 old): bb-floatingdecal1 road decals (grime, repair patches, crosswalks, lane
    // stripes) carry the road's world-planar tiling in UV0 (same -30..30 range as the bb-street1 base) and the decal's own
    // mapping in UV1 (0..1 over a grime / patch, u 0.2..0.8 across a stripe; measured job 15250 road149_log). Decal_Map_1 =
    // UV set 1 like on every other bb-* shader (GUESSED for floatingdecal: microcode not decoded) -> UV1 copied into UV0.
    if road149_on() {
        let mut n149 = 0usize;
        for s in &m.submeshes {
            let Some(mat) = chunk.materials.get(s.material) else { continue };
            if mat.shader != SHADER_FLOATING_DECAL || s.flags & SUBMESH_UV1 == 0 || !layer_uvs_vary(&m.uvs1, &m.indices, s.first_index, s.index_count) { continue; }
            let a = s.first_index as usize;
            let b = (a + s.index_count as usize).min(m.indices.len());
            // road149: only ground decals (average vertex normal pointing up, roads / sidewalks / lots); wall decals keep
            // UV0 (not LOOKED, conservative).
            let ny: f32 = m.indices[a.min(b)..b].iter().filter_map(|&i| m.normals.get(i as usize)).map(|n| n[1] / (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-6)).sum::<f32>() / (b.saturating_sub(a)).max(1) as f32;
            if ny < 0.7 && !walldcl172_on() { continue; } // wall172 WALLDCL172 (#312): wall graffiti / tag decals (RHPR1A_Hull01dclNN) on UV1 too
            for k in a.min(b)..b {
                let i = m.indices[k] as usize;
                if let (Some(&t), true) = (m.uvs1.get(i), i < m.uvs.len()) { m.uvs[i] = t; }
            }
            n149 += 1;
        }
        static R149_N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let before = R149_N.fetch_add(n149, std::sync::atomic::Ordering::Relaxed);
        if n149 > 0 && before / 500 != (before + n149) / 500 { log::info!("road149: floating decals on UV1: {} so far (last {name})", before + n149); }
    }
    // world145 SHORE145 (#249): retail bb-shorewaves1/2/3 strips: UV set 2 carries (V scroll rate per second, Wave_Time_Offset);
    // rate -1 = bb-shorewaves1 (sine run-up); shorewaves3 doubles V. Constants from the fxo microcode (VERIFIED).
    if sr_render::world145::shore_on() {
        for s in &m.submeshes {
            let Some(mat) = chunk.materials.get(s.material) else { continue };
            let k = |h: u32, d: f32| mat.consts.iter().find(|(c, _)| *c == h).map_or(d, |(_, v)| v[0]);
            let speed = k(0xD8E0_439A, 2.5).max(0.05); // Wave_Speed
            let (rate, vmul) = match mat.shader { 0x8F32_85E8 => (-1.0, 1.0), 0x8D74_3BB1 => (0.47231 / speed, 1.0), 0x8CB6_5186 => (0.94462 / speed, 2.0), _ => continue };
            let off = k(0xFDBF_B56E, 0.0); // Wave_Time_Offset
            let a = s.first_index as usize;
            let mut idx: Vec<u32> = m.indices[a..(a + s.index_count as usize).min(m.indices.len())].to_vec();
            idx.sort_unstable();
            idx.dedup();
            for i in idx {
                if let Some(v) = m.uvs2.get_mut(i as usize) { *v = [rate, off]; }
                if let Some(v) = m.uvs.get_mut(i as usize) { v[1] *= vmul; }
            }
        }
    }
    let mut draws = Vec::with_capacity(m.submeshes.len());
    let tex17_old = std::env::var("STILWATER_TEX17_OLD").is_ok(); // tex17: A/B switch (old tiled full-opacity decals)
    let tex18_old = std::env::var("STILWATER_TEX18_OLD").is_ok(); // tex18: A/B switch (old floating-decal order)
    let mut floating: Vec<(u8, DrawRange)> = Vec::new(); // tex18
    for s in m.submeshes.iter().filter(|s| s.flags & (SUBMESH_NORENDER | SUBMESH_POSITION_ONLY) == 0) {
        let mat = chunk.materials.get(s.material);
        let slot = |want: u32| -> Option<String> {
            let (_, i) = mat?.textures.iter().find(|(slot, _)| *slot == want)?;
            let n = chunk.texture_name(*i)?;
            (!n.to_ascii_lowercase().starts_with("missing")).then(|| n.to_owned())
        };
        let shader = mat.map_or(0, |m| m.shader);
        road149_log(&chunk, &m, s, name); // road149: diag STILWATER_ROAD149_LOG=x,z,r
        let kind = if s.flags & SUBMESH_WATER != 0 { DrawKind::Water } else if matches!(shader, 0x8F32_85E8 | 0x8D74_3BB1 | 0x8CB6_5186) && sr_render::world145::shore_on() { DrawKind::Shore /* world145 */ } else { DrawKind::Opaque };
        let range = |kind, texture, normal, alpha| DrawRange {
            first_index: s.first_index,
            index_count: s.index_count,
            texture,
            normal,
            kind,
            alpha,
            bounds: None,
            water: None, // world2
            decal: None, // tex17
            night: None, // coord41: night40 field (lit windows) left unwired at s40 death
            spec127: None, // drive127
        };
        // Water has no colour map (only normal maps): no texture needed.
        let mut texture = if kind == DrawKind::Water {
            None
        } else {
            s.texture.and_then(|i| chunk.texture_name(i)).map(str::to_owned)
        };
        let mut normal = mat.and_then(|mat| normal_map(&chunk, mat));
        let alpha = mat.and_then(|mat| alpha_override(mat.shader));
        // world: terrain blends (base = layer A, then layer B through the mask).
        let mut layers = Vec::new();
        // tex17: decal layers = retail opacity const, clamp addressing (no tiling).
        let opacity = |h: u32| mat.and_then(|m| m.consts.iter().find(|(k, _)| *k == h)).map_or(1.0, |(_, v)| v[0]).clamp(0.0, 1.0);
        let decal = |h: u32, standalone: bool| (!tex17_old).then(|| DecalParams { opacity: opacity(h), clamp: true, standalone, edge90: 0 }) /* deco90 */;
        // tex17: gang tag spots (bb-tagging1) are overlay meshes without a base map. Before the
        // spot is sprayed (Tag_Amount 0) the rival gang tag (Decal_Map_1, UV1) shows, once.
        if shader == SHADER_TAGGING && kind == DrawKind::Opaque {
            let d1 = slot(SLOT_DECAL1)
                .filter(|_| s.flags & SUBMESH_UV1 != 0 && layer_uvs_vary(&m.uvs1, &m.indices, s.first_index, s.index_count));
            if d1.is_some() && !tex17_old {
                let mut l = range(DrawKind::Decal1, d1, None, None);
                l.decal = decal(DECAL1_OPACITY, true);
                draws.push(l);
                continue;
            }
        }
        // tex17: road/window decals (bb-floatingdecal1): standalone overlay on UV0 drawn in the
        // layer pass right after the solid world, alpha * Decal_Map_1_Opacity (grime 0.4, patch 0.8).
        if shader == SHADER_FLOATING_DECAL && kind == DrawKind::Opaque && texture.is_some() && !tex17_old {
            let mut l = range(DrawKind::Decal0, texture.clone(), None, None);
            // wall172 WALLDCL172: a wall floating decal (now on its own UV1 mapping) shows ONCE: clamp (lib.rs: only stamp textures with a clear border).
            let wall172 = walldcl172_on() && road149_on() && s.flags & SUBMESH_UV1 != 0 && layer_uvs_vary(&m.uvs1, &m.indices, s.first_index, s.index_count) && floating_ny172(&m, s) < 0.7;
            l.decal = Some(DecalParams { opacity: opacity(DECAL1_OPACITY), clamp: wall172, standalone: true, edge90: 0 }); // deco90
            // tex18: collected and emitted in retail painter order after the loop (patches, grime, markings).
            floating.push((floating_rank(texture.as_deref().unwrap_or("")), l));
            continue;
        }
        if kind == DrawKind::Opaque {
            if shader == SHADER_TERRAIN {
                if let Some(a) = slot(SLOT_TERRAIN_A) {
                    texture = Some(a);
                    normal = slot(SLOT_TERRAIN_A_NORMAL).filter(|n| !n.eq_ignore_ascii_case("flat-normalmap.tgn"));
                }
                if let (Some(b), Some(mask), true) = (slot(SLOT_TERRAIN_B), slot(SLOT_BLEND_MASK), s.flags & SUBMESH_UV2 != 0) {
                    layers.push(range(DrawKind::Terrain, Some(b), Some(mask), None));
                }
            } else if SHADERS_BLEND0.contains(&shader) {
                if let Some(a) = slot(SLOT_BLEND0_A) {
                    texture = Some(a);
                }
                if let (Some(b), Some(mask), true) = (slot(SLOT_BLEND0_B), slot(SLOT_BLEND_MASK), s.flags & SUBMESH_UV2 != 0) {
                    layers.push(range(DrawKind::Terrain0, Some(b), Some(mask), None));
                }
            }
            // world: decal layers, unless the decal already is the diffuse map
            // (0x599F1C05 road decals keep their decal on UV0 as the base).
            let base_is = |t: &Option<String>| texture.as_deref().zip(t.as_deref()).is_some_and(|(a, b)| a.eq_ignore_ascii_case(b));
            // world14 (s13-flatroof): a declared UV set is not enough; a collapsed (constant)
            // layer UV stream would paint one texel over the whole surface.
            let d1 = slot(SLOT_DECAL1)
                .filter(|_| s.flags & SUBMESH_UV1 != 0 && layer_uvs_vary(&m.uvs1, &m.indices, s.first_index, s.index_count));
            if d1.is_some() && !base_is(&d1) {
                let mut l = range(DrawKind::Decal1, d1, None, None);
                l.decal = decal(DECAL1_OPACITY, false); // tex17
                layers.push(l);
            }
            let d2 = slot(SLOT_DECAL2)
                .filter(|_| s.flags & SUBMESH_UV2 != 0 && layer_uvs_vary(&m.uvs2, &m.indices, s.first_index, s.index_count));
            if d2.is_some() && !base_is(&d2) {
                let mut l = range(DrawKind::Decal2, d2, None, None);
                l.decal = decal(DECAL2_OPACITY, false); // tex17
                layers.push(l);
            }
        }
        // look54: lit windows / neon night layer (additive over the base, UV0, night weight from
        // night38::apply). The map's own colour carries the lit-window pattern.
        if kind == DrawKind::Opaque && win54_on() && SHADERS_TOD_WINDOW.contains(&shader) {
            if let Some(nm) = slot(SLOT_NIGHT_ADDITIVE) {
                let c = mat.and_then(|m| m.consts.iter().find(|(k, _)| *k == NIGHT_ADDITIVE_COLOR)).map_or([1.0; 3], |(_, v)| [v[0], v[1], v[2]]);
                let mut l = range(DrawKind::Night, Some(nm), None, None);
                l.night = Some(c);
                layers.push(l);
            }
        }
        // drive127 WINSPEC127 (#118): retail tod-window sun specular (Specular_Map x Specular_Color x Specular_Alpha x
        // pow(N.H, Specular_Power), shader ctab VERIFIED) as an additive layer, drawn by day and night.
        if kind == DrawKind::Opaque && winspec127_on() && SHADERS_TOD_WINDOW.contains(&shader) {
            static WS128_N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0); // world128
            if std::env::var("STILWATER_WINSPEC128_LOG").as_deref() == Ok("1") && WS128_N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 80 { /* world128: #118 count log */
                let k = |h: u32| mat.and_then(|m| m.consts.iter().find(|(c, _)| *c == h)).map(|(_, v)| *v);
                log::info!("winspec128: {name} shader {shader:08X} spec_map {} color {:?} alpha {:?} power {:?} amount {:?} nconsts {}",
                    slot(SLOT_SPEC127).is_some(), k(SPEC_COLOR127), k(SPEC_ALPHA127), k(SPEC_POWER127), k(SPEC_AMOUNT127), mat.map_or(0, |m| m.consts.len()));
            }
            /* world128 WINSPEC128 (#118): 39 of 51 logged tod-window materials WITHOUT a Specular_Map have Specular_Alpha 0.2-0.9 and
               Specular_Map_Amount 0 (job 13000 VERIFIED) -> retail lerp(1, map, 0) = plain spec; drive127 skipped them. Stand-in texture = the
               base map with amount 0 (the map is then ignored by spec127 in shader.wgsl). STILWATER_WINSPEC128=0 = old (map required). */
            let spec_map128 = slot(SLOT_SPEC127);
            let nomap128 = spec_map128.is_none();
            if let Some(sm) = spec_map128.or_else(|| texture.clone().filter(|_| winspec128_on())) {
                let k = |h: u32, d: [f32; 4]| mat.and_then(|m| m.consts.iter().find(|(c, _)| *c == h)).map_or(d, |(_, v)| *v);
                let (mut c, mut a, mut p, mut amt) = (k(SPEC_COLOR127, [1.0; 4]), k(SPEC_ALPHA127, [0.0; 4])[0], k(SPEC_POWER127, [32.0; 4])[0], k(SPEC_AMOUNT127, [1.0; 4])[0]);
                if nomap128 { amt = 0.0; } // world128
                if std::env::var("STILWATER_WINSPEC128_DBG").as_deref() == Ok("1") { c = [1.0, 0.0, 1.0, 1.0]; a = 1.0; p = 1.0; amt = 0.0; } /* world128: debug = magenta N.L-ish glow on every spec layer */
                if a > 0.001 {
                    let mut l = range(DrawKind::Night, Some(sm), None, None);
                    l.spec127 = Some([c[0], c[1], c[2], a, p, amt]);
                    layers.push(l);
                }
            }
        }
        let mut base = range(kind, texture, normal, alpha);
        if kind == DrawKind::Water {
            base.water = mat.map(|mat| Box::new(water_material(mat, &slot))); // world2
            // hud32: STILWATER_WATER_LOG=1 lists every water draw (chunk, shader, height range, material).
            if std::env::var("STILWATER_WATER_LOG").as_deref() == Ok("1") {
                let (mut y0, mut y1, mut x0, mut x1, mut z0, mut z1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN, f32::MAX, f32::MIN);
                let mut steep = 0usize;
                let a = s.first_index as usize;
                let b = (a + s.index_count as usize).min(m.indices.len());
                for t in m.indices[a.min(b)..b].chunks_exact(3) {
                    let p = |i: u32| m.positions.get(i as usize).copied().unwrap_or([0.0; 3]);
                    let (p0, p1, p2) = (p(t[0]), p(t[1]), p(t[2]));
                    let e1 = [p1[0] - p0[0], p1[2] - p0[2]];
                    let e2 = [p2[0] - p0[0], p2[2] - p0[2]];
                    if (e1[0] * e2[1] - e1[1] * e2[0]).abs() < 1e-3 { steep += 1; }
                    for q in [p0, p1, p2] {
                        y0 = y0.min(q[1]); y1 = y1.max(q[1]);
                        x0 = x0.min(q[0]); x1 = x1.max(q[0]);
                        z0 = z0.min(q[2]); z1 = z1.max(q[2]);
                    }
                }
                log::info!("water32: {name} shader {shader:08X} tris {} steep {steep} x {x0:.0}..{x1:.0} y {y0:.2}..{y1:.2} z {z0:.0}..{z1:.0} mat {:?}",
                    s.index_count / 3, base.water.as_deref().map(|w| (w.opacity, w.tiling, w.fog_day, w.tint)));
                if let Some(mat) = mat { log::info!("water32 consts: {:?}", mat.consts.iter().map(|(k, v)| format!("{k:08X}={v:?}")).collect::<Vec<_>>()); } // fx32
            }
        }
        draws.push(base);
        draws.extend(layers);
    }
    // tex18: floating road decals overlap each other (repair patch + grime under the crosswalk /
    // lane stripes). The merged chunk groups them by material, so the authored per-mesh order is
    // lost; emit them in the order measured over all city meshes (tests/tex18_fdecal.rs SEQ:
    // streetbase03 > stgrime > grime > cracks > roadpatch > btoppatch, then 2yellowstrp >
    // whitestrp > xwalk > dashes > potholes). The renderer keeps this order for Decal0 layers.
    if !tex18_old {
        floating.sort_by_key(|f| f.0);
    }
    draws.extend(floating.into_iter().map(|f| f.1));
    // world14: debug switch STILWATER_NO_LAYER=d1,d2,t (skip decal1 / decal2 / terrain layers).
    if let Ok(skip) = std::env::var("STILWATER_NO_LAYER") {
        draws.retain(|d| match d.kind {
            DrawKind::Decal1 => !skip.contains("d1"),
            DrawKind::Decal2 => !skip.contains("d2"),
            DrawKind::Terrain | DrawKind::Terrain0 => !skip.contains('t'),
            _ => true,
        });
    }
    // tex16: debug switch STILWATER_TEX16_SKIP=name1,name2 (drop draws whose texture contains one, case-insensitive).
    if let Ok(skip) = std::env::var("STILWATER_TEX16_SKIP") {
        let skip: Vec<String> = skip.split(',').filter(|s| !s.is_empty()).map(|s| s.to_ascii_lowercase()).collect();
        draws.retain(|d| !d.texture.as_deref().is_some_and(|t| { let t = t.to_ascii_lowercase(); skip.iter().any(|s| t.contains(s.as_str())) }));
    }
    let uv_layers = draws.iter().any(|d: &DrawRange| d.kind.is_layer() || d.kind == DrawKind::Shore); // world145: + Shore
    Ok(MeshData {
        name: name.to_owned(),
        positions: m.positions,
        normals: m.normals,
        uvs: m.uvs,
        // world: only meshes with layer draws keep the extra UV sets.
        uvs1: if uv_layers { m.uvs1 } else { Vec::new() },
        uvs2: if uv_layers { m.uvs2 } else { Vec::new() },
        indices: m.indices,
        draws,
    })
}

/// tex18: painter rank of a floating (bb-floatingdecal1) decal by its texture: ground
/// patches first, then grime/cracks/skid marks, then lane markings, then potholes.
fn floating_rank(texture: &str) -> u8 {
    let t = texture.to_ascii_lowercase();
    const ORDER: [(&str, u8); 20] = [
        ("streetbase", 0), ("stgrime", 1), ("streetgrime", 2), ("cmntwgrime", 2), ("crack", 3), ("roadpatch", 4), ("tar02", 4),
        ("btoppatch", 5), ("skidmark", 6), ("floorbdir", 6),
        ("2yellowstrp", 10), ("whitestrp", 11), ("xwalk", 12), ("prkline", 12), ("whitedsh", 13), ("yllwdsh", 13), ("arrow", 13),
        ("turnarrow", 13), ("pothole", 14), ("graf", 7),
    ];
    ORDER.iter().find(|(k, _)| t.contains(k)).map_or(7, |&(_, r)| r)
}

/// world2: the water material's constants and maps. Keys are
/// `volition_crc` of the parameter names in `bb-water1_s.fxo_xbox2`
/// (verified by matching all 15 names found in the city water materials).
fn water_material(mat: &sr_chunk::Material, slot: &dyn Fn(u32) -> Option<String>) -> sr_render::WaterMaterial {
    let mut w = sr_render::WaterMaterial::default();
    let c = |h: u32| mat.consts.iter().find(|(k, _)| *k == h).map(|(_, v)| *v);
    let s1 = |h: u32| c(h).map(|v| v[0]).filter(|v| v.is_finite());
    for (i, h) in [0x410F_89B7, 0xD806_D80D, 0xAF01_E89B, 0x3165_7D38].into_iter().enumerate() {
        if let Some(n) = slot(h) {
            w.normal_maps[i] = Some(n); // Normal_Map_A..D
        }
    }
    if let Some(n) = slot(0xC14A_2F45) {
        w.reflection = Some(n); // Reflection_Map
    }
    for (i, h) in [0x976B_D408u32, 0x19E4_D3EB, 0xD54E_D375, 0xDF8B_DA6C].into_iter().enumerate() {
        if let Some(v) = s1(h) {
            w.amounts[i] = v; // Normal_Map_A..D_Amount
        }
    }
    if let Some(v) = s1(0x65AA_1696) {
        w.tiling[0] = v; // TilingU
    }
    if let Some(v) = s1(0xFCA3_472C) {
        w.tiling[1] = v; // TilingV
    }
    if let Some(v) = s1(0x8BB9_74CD) {
        w.big_wave_speed = v;
    }
    if let Some(v) = s1(0x7FB4_9C67) {
        w.small_ripples_speed = v;
    }
    if let Some(v) = c(0x2EDB_7252) {
        w.fog_day = v; // Volume_Fog_Color_Day
    }
    if let Some(v) = c(0x5576_EBA3) {
        w.fog_night = v; // Volume_Fog_Color_Night
    }
    if let Some(v) = c(0x0F4D_3468).filter(|v| v.iter().all(|x| x.is_finite())) {
        w.tint = v; // fx32: retail Tint (volition_crc 0x0F4D3468, from incoming/s25-water)
    }
    if let Some(v) = c(0xC510_59A6) {
        w.specular_color = v;
    }
    if let Some(v) = s1(0x08CC_10EF) {
        w.specular_power = v;
    }
    if let Some(v) = s1(0x73A6_2825) {
        w.specular_alpha = v;
    }
    if let Some(v) = s1(0xDE91_B218) {
        w.opacity = v;
    }
    w
}

/// Materials whose blending is decided by the shader rather than by the
/// diffuse texture's alpha (measured over 8 city chunks):
/// - 0xD0814BD3 (streets, sidewalks, curbs): DXT5 alpha holds other data
///   (446k m2 would otherwise blend) -> opaque.
/// - 0x599F1C05 (road stripes, grime, crosswalks, window decals; diffuse in
///   the decal slot) -> blended decal.
/// - 0x8D743BB1 (`shd_shorewave01`, shore foam over water) -> blended.
/// - 0xC6EF4EFD / 0xE30F5123 / 0x69737865 (terrain blend bases) -> opaque
///   (the second layer is drawn over them).
fn alpha_override(shader: u32) -> Option<AlphaMode> {
    match shader {
        0xD081_4BD3 | SHADER_TERRAIN | 0xE30F_5123 | 0x6973_7865 => Some(AlphaMode::Opaque),
        0x599F_1C05 | 0x8D74_3BB1 => Some(AlphaMode::Blend),
        _ => None,
    }
}

/// The material's normal map: slot `SLOT_NORMAL`, else the first `.tgn`
/// reference (terrain blend and water materials use other slots).
/// `flat-normalmap.tgn` is skipped (the renderer's default is flat).
pub(crate) fn normal_map(chunk: &sr_chunk::Chunk, mat: &sr_chunk::Material) -> Option<String> {
    let name = |i: usize| chunk.textures.get(i).map(String::as_str);
    let is_tgn = |n: &str| n.to_ascii_lowercase().ends_with(".tgn");
    let pick = mat
        .textures
        .iter()
        .find(|(slot, i)| *slot == SLOT_NORMAL && name(*i).is_some_and(is_tgn))
        .or_else(|| mat.textures.iter().find(|(_, i)| name(*i).is_some_and(is_tgn)))?;
    let n = name(pick.1)?;
    if n.eq_ignore_ascii_case("flat-normalmap.tgn") { None } else { Some(n.to_owned()) }
}

/// world14 (s13-flatroof): false for missing, non-finite or constant layer UVs.
pub(crate) fn layer_uvs_vary(uvs: &[[f32; 2]], indices: &[u32], first: u32, count: u32) -> bool {
    let start = first as usize;
    let end = start.saturating_add(count as usize).min(indices.len());
    if start >= end {
        return false;
    }
    let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for &ix in &indices[start..end] {
        let Some(uv) = uvs.get(ix as usize) else { return false };
        if !uv[0].is_finite() || !uv[1].is_finite() {
            return false;
        }
        for k in 0..2 {
            lo[k] = lo[k].min(uv[k]);
            hi[k] = hi[k].max(uv[k]);
        }
    }
    end - start >= 3 && (hi[0] - lo[0] > 1.0e-5 || hi[1] - lo[1] > 1.0e-5)
}

#[cfg(test)]
mod tests {
    #[test]
    fn collapsed_layer_uvs_are_rejected() {
        assert!(!super::layer_uvs_vary(&[[0.0, 0.0]; 3], &[0, 1, 2], 0, 3));
        assert!(super::layer_uvs_vary(&[[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]], &[0, 1, 2], 0, 3));
    }

    /// Real chunk: layer draws follow their base, use resident-looking names,
    /// and the mesh carries the extra UV sets.
    #[test]
    fn chunk_layers_from_real_data() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else {
            eprintln!("SR1_PACKFILES not set, skipping");
            return;
        };
        let Ok(packs) = sr_formats::vpp::PackSet::open_dir(dir) else { return };
        let Ok(data) = packs.read("sr_chunk01.bbchunk_xbox2") else { return };
        let mut mesh = super::build(&data, "sr_chunk01").unwrap();
        mesh.sanitize();
        use sr_render::DrawKind::*;
        let count = |k| mesh.draws.iter().filter(|d| d.kind == k).count();
        let (d1, d2, t, t0) = (count(Decal1), count(Decal2), count(Terrain), count(Terrain0));
        eprintln!("sr_chunk01: {} draws, decal1 {d1} decal2 {d2} terrain {t} terrain0 {t0}", mesh.draws.len());
        assert!(d1 > 50 && d2 > 20 && t > 5, "too few layers");
        assert_eq!(mesh.uvs1.len(), mesh.positions.len());
        assert_eq!(mesh.uvs2.len(), mesh.positions.len());
        for (i, d) in mesh.draws.iter().enumerate() {
            if d.kind.is_layer() && !d.decal.is_some_and(|p| p.standalone) { // tex17: standalone overlays have no base
                let base = mesh.draws[..i].iter().rev().find(|b| !b.kind.is_layer()).expect("base before layer");
                assert_eq!((base.first_index, base.index_count), (d.first_index, d.index_count));
                assert!(d.texture.as_deref().is_some_and(|n| !n.to_ascii_lowercase().starts_with("missing")));
            }
        }
        // No helper volumes (flat-green boundary walls) and no additive draws.
        assert!(mesh.draws.iter().all(|d| d.kind != Fx));
        assert!(!mesh.texture_names().iter().any(|n| n.eq_ignore_ascii_case("flat-green.tga")));
    }
}

/// world147 DUPDECAL147 (#257 USER s146 'graffiti decals show doubled', stairs with the KEEP OUT sign, 'probably more places'):
/// VERIFIED from the chunk data (test sr-chunk world147_decals, jobs scene12 13882-13884): 739 places city-wide where a building hull
/// (e.g. 'B2_BBSSR5A_Hull03') and a detail piece at the same spot ('B2_BBSSR5A_LargeWA03', or a 2nd submesh of the same mesh) carry
/// the SAME coplanar surface (overlapping triangles, not always the same tessellation) with the SAME Decal_Map (mostly graffiti, slot 2), 635 of them with DIFFERENT decal UVs.
/// Retail composites base + decals in one pass, so of two identical surfaces only one wins the depth test; our decal layers are
/// separate passes drawn on any surface at equal depth -> both copies of the graffiti showed, offset. Fix: the later duplicate
/// triangle (mesh / submesh order; its centroid inside an earlier triangle within 1 cm of its plane) is collapsed (degenerate indices). Which copy retail shows = GUESSED
/// (the first). Only triangles that share a decal texture. DEFAULT OFF (s147 wrap, not LOOKED): STILWATER_DUPDECAL147=1 = on.
pub fn dupdecal147_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DUPDECAL147").as_deref() == Ok("1")) // world147: default OFF at wrap (13885 not proven: new shots b1/b2 showed far LOD = streaming timing or a regression, unresolved)
}

pub fn dupdecal147(chunk: &mut sr_chunk::Chunk, name: &str) {
    use glam::{Vec2, Vec3};
    use std::collections::HashMap;
    if !dupdecal147_on() { return; }
    const SKIP: u32 = sr_chunk::SUBMESH_POSITION_ONLY | sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_HELPER | sr_chunk::SUBMESH_WATER | sr_chunk::SUBMESH_FX;
    // decal texture indices of a submesh (slot 1 / 2, not 'missing*', with that UV set present)
    let decals = |s: &sr_chunk::SubMesh| -> Vec<usize> {
        let Some(mt) = chunk.materials.get(s.material) else { return Vec::new() };
        mt.textures.iter().filter(|(sl, i)| ((*sl == SLOT_DECAL1 && s.flags & SUBMESH_UV1 != 0) || (*sl == SLOT_DECAL2 && s.flags & SUBMESH_UV2 != 0))
            && chunk.texture_name(*i).is_some_and(|n| !n.to_ascii_lowercase().starts_with("missing"))).map(|(_, i)| *i).collect()
    };
    struct Tri { m: usize, s: usize, k: usize, n: Vec3, d: f32, v: [Vec3; 3], dec: std::rc::Rc<Vec<usize>> }
    let mut tris: Vec<Tri> = Vec::new();
    for (mi, m) in chunk.meshes.iter().enumerate() {
        for (si, sm) in m.submeshes.iter().enumerate() {
            if sm.flags & SKIP != 0 { continue; }
            let dec = decals(sm);
            if dec.is_empty() { continue; }
            let dec = std::rc::Rc::new(dec);
            let a = sm.first_index as usize;
            let b = (a + sm.index_count as usize).min(m.indices.len());
            let mut k = a;
            while k + 2 < b {
                let Some(v) = [0, 1, 2].map(|j| m.positions.get(m.indices[k + j] as usize).map(|p| Vec3::from(*p))).into_iter().collect::<Option<Vec<_>>>() else { k += 3; continue };
                let c = (v[1] - v[0]).cross(v[2] - v[0]);
                if c.length() > 1e-5 {
                    let n = c.normalize();
                    tris.push(Tri { m: mi, s: si, k, n, d: n.dot(v[0]), v: [v[0], v[1], v[2]], dec: dec.clone() });
                }
                k += 3;
            }
        }
    }
    if tris.len() < 2 { return; }
    let key = |n: Vec3, d: f32| ((n.x * 10.0).round() as i32, (n.y * 10.0).round() as i32, (n.z * 10.0).round() as i32, (d * 10.0).round() as i32);
    let mut buckets: HashMap<(i32, i32, i32, i32), Vec<usize>> = HashMap::new();
    for (i, t) in tris.iter().enumerate() { buckets.entry(key(t.n, t.d)).or_default().push(i); }
    let proj = |n: Vec3, p: Vec3| { let a = n.abs(); if a.x >= a.y && a.x >= a.z { Vec2::new(p.y, p.z) } else if a.y >= a.z { Vec2::new(p.x, p.z) } else { Vec2::new(p.x, p.y) } };
    let inside = |p: Vec2, a: Vec2, b: Vec2, c: Vec2| {
        let s = |p: Vec2, q: Vec2, r: Vec2| (q - p).perp_dot(r - p);
        let (d1, d2, d3) = (s(a, b, p), s(b, c, p), s(c, a, p));
        let neg = d1 < -1e-6 || d2 < -1e-6 || d3 < -1e-6;
        let pos = d1 > 1e-6 || d2 > 1e-6 || d3 > 1e-6;
        !(neg && pos)
    };
    // plane tolerance 1 cm (GUESSED; the hull / detail copies measured coplanar), same facing, centroid inside an EARLIER
    // (mesh, submesh) triangle that carries one of the same decal textures.
    let mut kill: Vec<(usize, usize)> = Vec::new();
    for t in tris.iter() {
        let c = (t.v[0] + t.v[1] + t.v[2]) / 3.0;
        let (kx, ky, kz, kd) = key(t.n, t.d);
        let mut hit = false;
        'n: for dx in -1..=1 { for dy in -1..=1 { for dz in -1..=1 { for dd in -1..=1 {
            let Some(list) = buckets.get(&(kx + dx, ky + dy, kz + dz, kd + dd)) else { continue };
            for &j in list {
                let o = &tris[j];
                if (o.m, o.s) >= (t.m, t.s) || o.n.dot(t.n) < 0.995 || (o.n.dot(c) - o.d).abs() > 0.01 { continue; }
                let (lo, hi) = (o.v[0].min(o.v[1]).min(o.v[2]) - Vec3::splat(0.02), o.v[0].max(o.v[1]).max(o.v[2]) + Vec3::splat(0.02));
                if c.cmplt(lo).any() || c.cmpgt(hi).any() { continue; }
                if !o.dec.iter().any(|x| t.dec.contains(x)) { continue; }
                if inside(proj(o.n, c), proj(o.n, o.v[0]), proj(o.n, o.v[1]), proj(o.n, o.v[2])) { hit = true; break 'n; }
            }
        }}}}
        if hit { kill.push((t.m, t.k)); }
    }
    if kill.is_empty() { return; }
    for &(mi, k) in &kill {
        let ix = &mut chunk.meshes[mi].indices;
        let first = ix[k];
        ix[k + 1] = first;
        ix[k + 2] = first;
    }
    log::info!("dupdecal147: {name}: {} duplicate decal triangles not drawn twice", kill.len());
}

/// cine115 (USER #17, shot incoming_user_s115/06: flicker on the church office desk / pillar / left wall). The church
/// interior variant carries coplanar DUPLICATE surfaces from different meshes (test cine115_coplanar, job scene12 11504:
/// CHroof1stfl01 / CHroof1stfl vs CH_Int02b F15_WaBricks walls 50 tris, CH_dupname* vs PillarObject04 / CH_dupname*
/// CHpillarD vs F15_WaSand on the pillars, ...). Drawn twice at (nearly) the same depth, the depth prepass + Equal test
/// interleaves them per pixel -> flicker. Fix: in the listed chunks, a triangle whose centroid lies on (<= 4 mm, same
/// facing) and inside a triangle of an EARLIER mesh is collapsed (degenerate indices); the earlier surface is drawn
/// alone. Only opaque submeshes (no alpha / fx / water / decal-hint flags). Which duplicate retail shows = GUESSED
/// (the first). STILWATER_DEDUPE115=0 = old; STILWATER_DEDUPE115_CHUNKS="a,b" = chunk list (default sr_chunk02_church).
pub fn dedupe115_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DEDUPE115").as_deref() != Ok("0"))
}

/// rend151 DEDUPE151 (#17 'church office wall unit still flickers'): coplanar overlap between two submeshes (different
/// textures) of the SAME mesh, which dedupe115/116 never looked at. recover151: default OFF (not proven on the USER's wall), =1 on.
pub fn dedupe151_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DEDUPE151").as_deref() == Ok("1"))
}

/// eng116 (#17): STILWATER_DEDUPE116=0 = dedupe115 behaviour (collapse every coplanar duplicate).
pub fn dedupe116_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DEDUPE116").as_deref() != Ok("0"))
}

pub fn dedupe115(chunk: &mut sr_chunk::Chunk, name: &str) {
    use glam::{Vec2, Vec3};
    use std::collections::HashMap;
    if !dedupe115_on() { return; }
    let stem = name.to_ascii_lowercase();
    let stem = stem.trim_end_matches(".bbchunk_xbox2");
    let list = std::env::var("STILWATER_DEDUPE115_CHUNKS").unwrap_or_else(|_| "sr_chunk02_church".into());
    if !list.split(',').any(|c| c.trim().eq_ignore_ascii_case(stem)) { return; }
    const SKIP: u32 = sr_chunk::SUBMESH_POSITION_ONLY | sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_HELPER | sr_chunk::SUBMESH_ALPHA_HINT | sr_chunk::SUBMESH_WATER | sr_chunk::SUBMESH_FX;
    // (mesh, first index of the triangle, normal, plane d, verts)
    struct Tri { m: usize, k: usize, n: Vec3, d: f32, v: [Vec3; 3], tex: Option<usize> }
    let mut tris: Vec<Tri> = Vec::new();
    for (mi, m) in chunk.meshes.iter().enumerate() {
        for sm in m.submeshes.iter().filter(|s| s.flags & SKIP == 0) {
            let a = sm.first_index as usize;
            let b = (a + sm.index_count as usize).min(m.indices.len());
            let mut k = a;
            while k + 2 < b {
                let v = [0, 1, 2].map(|j| Vec3::from(m.positions[m.indices[k + j] as usize]));
                let c = (v[1] - v[0]).cross(v[2] - v[0]);
                if c.length() > 1e-5 {
                    let n = c.normalize();
                    tris.push(Tri { m: mi, k, n, d: n.dot(v[0]), v, tex: sm.texture });
                }
                k += 3;
            }
        }
    }
    let key = |n: Vec3, d: f32| ((n.x * 10.0).round() as i32, (n.y * 10.0).round() as i32, (n.z * 10.0).round() as i32, (d * 10.0).round() as i32);
    let mut buckets: HashMap<(i32, i32, i32, i32), Vec<usize>> = HashMap::new();
    for (i, t) in tris.iter().enumerate() { buckets.entry(key(t.n, t.d)).or_default().push(i); }
    let proj = |n: Vec3, p: Vec3| { let a = n.abs(); if a.x >= a.y && a.x >= a.z { Vec2::new(p.y, p.z) } else if a.y >= a.z { Vec2::new(p.x, p.z) } else { Vec2::new(p.x, p.y) } };
    let inside = |p: Vec2, a: Vec2, b: Vec2, c: Vec2| {
        let s = |p: Vec2, q: Vec2, r: Vec2| (q - p).perp_dot(r - p);
        let (d1, d2, d3) = (s(a, b, p), s(b, c, p), s(c, a, p));
        let neg = d1 < -1e-6 || d2 < -1e-6 || d3 < -1e-6;
        let pos = d1 > 1e-6 || d2 > 1e-6 || d3 > 1e-6;
        !(neg && pos)
    };
    // rend151 DIAG151 (#17 church office wall-unit flicker): with STILWATER_DEDUPE116_DEBUG="x0,z0,x1,z1" list every
    // near-coplanar pair of triangles from different meshes in that box (plane gap <= 3 cm, centroid inside the other
    // triangle), handled by dedupe115/116 or not. Debug only (no env = nothing runs).
    if let Some(b) = std::env::var("STILWATER_DEDUPE116_DEBUG").ok().map(|v| v.split(',').filter_map(|x| x.trim().parse::<f32>().ok()).collect::<Vec<f32>>()).filter(|v| v.len() == 4) {
        let desc = |m: usize, tex: Option<usize>| {
            let inst = chunk.meshes[m].instance;
            let o = chunk.objects.iter().find(|o| o.instance == Some(inst)).map_or("-", |o| o.name.as_str());
            format!("#{m}/{o}/{}", tex.and_then(|t| chunk.texture_name(t)).unwrap_or("-"))
        };
        let mut seen = std::collections::HashSet::new();
        let mut n151 = 0;
        for t in tris.iter() {
            let c = (t.v[0] + t.v[1] + t.v[2]) / 3.0;
            if c.x < b[0] || c.x > b[2] || c.z < b[1] || c.z > b[3] { continue; }
            let (kx, ky, kz, kd) = key(t.n, t.d);
            for dx in -1..=1 { for dy in -1..=1 { for dz in -1..=1 { for dd in -1..=1 {
                let Some(list) = buckets.get(&(kx + dx, ky + dy, kz + dz, kd + dd)) else { continue };
                for &j in list {
                    let o = &tris[j];
                    if (o.m == t.m && (o.tex == t.tex || o.k == t.k)) || o.n.dot(t.n) < 0.995 { continue; }
                    let gap = o.n.dot(c) - o.d;
                    if gap.abs() > 0.03 || !inside(proj(o.n, c), proj(o.n, o.v[0]), proj(o.n, o.v[1]), proj(o.n, o.v[2])) { continue; }
                    if !seen.insert((t.m, o.m, t.tex, o.tex)) { continue; }
                    n151 += 1;
                    eprintln!("diag151: at ({:.2},{:.2},{:.2}) n ({:.2},{:.2},{:.2}) {} on {} gap {:.4} m earlier={}", c.x, c.y, c.z, t.n.x, t.n.y, t.n.z, desc(t.m, t.tex), desc(o.m, o.tex), gap, o.m < t.m);
                }
            }}}}
        }
        eprintln!("diag151: {name}: {n151} mesh pairs");
    }
    // plane tolerance: 4 mm GUESSED (z-fights at reversed float depth need near-identical planes; layered trim that
    // sits >= 1 cm proud of a wall stays). STILWATER_DEDUPE115_TOL=<m>.
    let tol = std::env::var("STILWATER_DEDUPE115_TOL").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(0.004);
    let d151 = dedupe151_on();
    let mut kill: Vec<(usize, usize)> = Vec::new();
    let mut lift116: Vec<(usize, usize, Vec3)> = Vec::new(); // eng116: (mesh, first index, normal) nudged instead of collapsed
    for (i, t) in tris.iter().enumerate() {
        let c = (t.v[0] + t.v[1] + t.v[2]) / 3.0;
        let (kx, ky, kz, kd) = key(t.n, t.d);
        let mut hit = false;
        let mut by116 = None; // eng116 debug
        'n: for dx in -1..=1 { for dy in -1..=1 { for dz in -1..=1 { for dd in -1..=1 {
            let Some(list) = buckets.get(&(kx + dx, ky + dy, kz + dz, kd + dd)) else { continue };
            for &j in list {
                if j == i { continue; }
                let o = &tris[j];
                // rend151 DEDUPE151 (#17): also a coplanar triangle of an EARLIER submesh of the SAME mesh with another texture
                // (wall + plank / trim drawn as two submeshes of one mesh) -> the later one is lifted (dedupe116 path).
                // (diag 14202: CH_woodwin boards A16_boards over D36_bwood, gap 0.1 mm = the USER's boarded wall unit). Either
                // submesh order: the earlier one is lifted only when the later one's centroid is NOT inside it (no double lift).
                let same151 = o.m == t.m && d151 && o.k != t.k && o.tex != t.tex && (o.k < t.k || {
                    let oc = (o.v[0] + o.v[1] + o.v[2]) / 3.0;
                    !inside(proj(t.n, oc), proj(t.n, t.v[0]), proj(t.n, t.v[1]), proj(t.n, t.v[2]))
                });
                if (o.m >= t.m && !same151) || o.n.dot(t.n) < 0.995 || (o.n.dot(c) - o.d).abs() > tol { continue; }
                if inside(proj(o.n, c), proj(o.n, o.v[0]), proj(o.n, o.v[1]), proj(o.n, o.v[2])) { hit = true; by116 = Some((o.m, o.k)); break 'n; }
            }
        }}}}
        if hit {
            dbg116(chunk, t.m, t.k, by116, c);
            // eng116 DEDUPE116 (#17, job render12 11702 'dedupe116 dbg'): the duplicates are named objects (LaptopAA02
            // LaptopOn2_pl, DeskChurchA01, ChairExecA02, LampReadA01, Church_Pillar08/10 ...) over an unnamed 0x80000
            // twin, often with a DIFFERENT texture, and flush props (ClipboardA01 on the juliusdesk marble). Collapsing
            // them removed visible things (ab_j3.jpg / ab_w2.jpg: the white clipboard on the Julius desk). Now: same
            // texture = true duplicate -> collapse; different texture -> keep both and lift the later (named / on-top)
            // surface 3 mm off the plane so it wins the depth test without flicker (which one retail shows = GUESSED:
            // the object / the prop lying on top). STILWATER_DEDUPE116=0 = dedupe115 (collapse all).
            let same_tex = by116.and_then(|(om, ok)| tris.iter().find(|x| x.m == om && x.k == ok)).is_some_and(|o| {
                let tn = |t: Option<usize>| t.and_then(|i| chunk.texture_name(i)).map(|s| s.to_ascii_lowercase());
                tn(o.tex) == tn(t.tex)
            });
            if dedupe116_on() && !same_tex { lift116.push((t.m, t.k, t.n)); } else { kill.push((t.m, t.k)); }
        }
    }
    if !lift116.is_empty() {
        let mut moved: std::collections::HashSet<(usize, u32)> = std::collections::HashSet::new();
        for &(m, k, n) in &lift116 {
            let mesh = &mut chunk.meshes[m];
            for j in 0..3 {
                let vi = mesh.indices[k + j];
                if !moved.insert((m, vi as u32)) { continue; }
                let p = &mut mesh.positions[vi as usize];
                p[0] += n.x * 0.003; p[1] += n.y * 0.003; p[2] += n.z * 0.003;
            }
        }
        log::info!("dedupe116: {name}: {} coplanar different-texture triangles lifted 3 mm ({} vertices), {} same-texture duplicates collapsed", lift116.len(), moved.len(), kill.len());
    }
    if kill.is_empty() { return; }
    let mut per: HashMap<usize, usize> = HashMap::new();
    for &(m, k) in &kill {
        let mesh = &mut chunk.meshes[m];
        let i0 = mesh.indices[k];
        mesh.indices[k + 1] = i0;
        mesh.indices[k + 2] = i0;
        *per.entry(m).or_default() += 1;
    }
    let mut top: Vec<(usize, usize)> = per.into_iter().collect();
    top.sort_by(|a, b| b.1.cmp(&a.1));
    let names: Vec<String> = top.iter().take(12).map(|(m, n)| {
        let inst = chunk.meshes[*m].instance;
        let o = chunk.objects.iter().find(|o| o.instance == Some(inst)).map_or("-", |o| o.name.as_str());
        format!("#{m}/{o}:{n}")
    }).collect();
    log::info!("dedupe115: {name}: {} coplanar duplicate triangles collapsed in {} meshes (of {} opaque tris): {names:?}", kill.len(), top.len(), tris.len());
}

/// eng116: STILWATER_DEDUPE116_DEBUG="x0,z0,x1,z1": log every dedupe115 collapse in that box (victim vs the earlier
/// triangle that hid it: mesh, object, texture, flags). Diagnostics only.
fn dbg116(chunk: &sr_chunk::Chunk, m: usize, k: usize, by: Option<(usize, usize)>, c: glam::Vec3) {
    static BOX: std::sync::OnceLock<Option<[f32; 4]>> = std::sync::OnceLock::new();
    let Some(b) = *BOX.get_or_init(|| { let v: Vec<f32> = std::env::var("STILWATER_DEDUPE116_DEBUG").ok()?.split(',').filter_map(|x| x.trim().parse().ok()).collect(); (v.len() == 4).then(|| [v[0], v[1], v[2], v[3]]) }) else { return };
    if c.x < b[0] || c.x > b[2] || c.z < b[1] || c.z > b[3] { return; }
    let desc = |m: usize, k: usize| {
        let mesh = &chunk.meshes[m];
        let inst = mesh.instance;
        let o = chunk.objects.iter().find(|o| o.instance == Some(inst)).map_or("-", |o| o.name.as_str());
        let sm = mesh.submeshes.iter().find(|s| (s.first_index as usize..s.first_index as usize + s.index_count as usize).contains(&k));
        let tex = sm.and_then(|s| s.texture).and_then(|t| chunk.texture_name(t)).unwrap_or("-");
        let iflags = chunk.instances.get(inst).map_or(0, |i| i.flags);
        format!("#{m}/inst{inst}/if{iflags:x}/{o}/sf{:x}/{tex}", sm.map_or(0, |s| s.flags))
    };
    let by = by.map_or("?".to_string(), |(m2, k2)| desc(m2, k2));
    eprintln!("dedupe116 dbg: at ({:.2},{:.3},{:.2}) {} hidden by {}", c.x, c.y, c.z, desc(m, k), by);
}

#[cfg(test)]
mod dedupe116_tests {
    /// eng116 (#17): which church triangles dedupe115 collapses in a box (STILWATER_DEDUPE116_DEBUG, default the
    /// Julius desk 766,84 .. 772,91).
    #[test]
    fn dedupe116_desk() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { eprintln!("dedupe116: SR1_PACKFILES unset"); return };
        if std::env::var("STILWATER_DEDUPE116_DEBUG").is_err() { unsafe { std::env::set_var("STILWATER_DEDUPE116_DEBUG", "766,84,772,91"); } }
        let assets = crate::assets::Assets::open(Some(std::path::Path::new(&dir)), &[], false).expect("assets");
        let file = "sr_chunk02_church.bbchunk_xbox2";
        let d = assets.read(file).expect("chunk");
        let _ = super::build(&d, file).expect("build");
    }
}

/// world152 PROXY152 (#17, USER shot s150/07 'bookshelf wall flickers'): sr_chunk02_church holds 130 unnamed meshes with instance
/// flag 0x80000 and no static record: 12-triangle boxes and low-poly shells around the named objects (desk, chairs, lamps, pillars,
/// ceiling trims), with arbitrary textures. VERIFIED in the data (dump test sr-chunk/tests/world152_dump.rs): all of their surface
/// lies within ~35 cm of the named geometry (except one orphan wall light and the open side of a few trim boxes), and #317, a box
/// with the arched F15_WinShut_wo map, is coplanar with the wall CH_DexIntWall01b of Dex's office (wall plane 1.5-9.8 cm off the
/// box axis, box 5-6 cm) -> the diagonal wooden wedge between the two bookshelves that z-fights. twinlod122 only removes a stand-in
/// whose bbox equals ONE named object; the rest stayed. Here none of them is drawn in the church chunk. That retail does not
/// draw them (shadow / occlusion stand-ins) = GUESSED. STILWATER_PROXY152=0 = old. STILWATER_PROXY152_CHUNKS="a,b" = chunk list.
pub fn proxy152(chunk: &mut sr_chunk::Chunk, name: &str) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("STILWATER_PROXY152").as_deref() != Ok("0")) { return; }
    let stem = name.to_ascii_lowercase();
    let stem = stem.trim_end_matches(".bbchunk_xbox2");
    let list = std::env::var("STILWATER_PROXY152_CHUNKS").unwrap_or_else(|_| "sr_chunk02_church".into());
    if !list.split(',').any(|c| c.trim().eq_ignore_ascii_case(stem)) { return; }
    let named: std::collections::HashSet<usize> = chunk.objects.iter().filter_map(|o| o.instance).collect();
    let before = chunk.meshes.len();
    let instances = &chunk.instances;
    chunk.meshes.retain(|m| named.contains(&m.instance) || !instances.get(m.instance).is_some_and(|i| i.flags & 0x8_0000 != 0));
    log::info!("proxy152: {name}: {} unnamed 0x80000 stand-in meshes not drawn", before - chunk.meshes.len());
}

/// int156 SHADOWOCC156 (s154 OPEN: sr_chunk34_vk09 draws a flat grey slab over the tower roof, wider than the building): VERIFIED data
/// (int154_objects, job world12 15560): the penthouse chunk holds PentG_ShadowOcc08 (84 x 94 m, y 150..171) and PentG_ShadowOcc07
/// (y 18..56), the only 2 of its 1704 objects without object flag 0x10000000. Shadow-occluder helper volumes (retail: shadow only,
/// GUESSED from the name + the missing flag), not drawn. Render only, collision untouched. STILWATER_SHADOWOCC156=0 = old.
pub fn shadowocc156(chunk: &mut sr_chunk::Chunk, name: &str) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("STILWATER_SHADOWOCC156").as_deref() != Ok("0")) { return; }
    let occ: Vec<usize> = chunk.objects.iter().filter(|o| o.name.to_ascii_lowercase().contains("shadowocc")).filter_map(|o| o.instance).collect();
    if occ.is_empty() { return; }
    let before = chunk.meshes.len();
    chunk.meshes.retain(|m| !occ.contains(&m.instance));
    log::info!("shadowocc156: {name}: {} shadow-occluder object(s), {} mesh(es) not drawn", occ.len(), before - chunk.meshes.len());
}

/// vis166 VOID166 (#302, USER s165 shots s165_302_dome_*: huge dark-brown box / pyramid around the Ultor Dome when near / above):
/// VERIFIED data (test vis166_dump, job render12 16710): the dome interior chunk sr_chunk09_arena (INT154 streams it within 60 m of
/// its trigger box; USER log 14:34:56Z 'loaded sr_chunk09_arena' at -751,-4,-342, kept while he walked to -734,-316) holds object
/// ArenaVoid = 12 triangles (one box) 238 x 70 x 254 m (x -920..-682, y -12..58, z -597..-343), texture black.tga, drawn opaque
/// around the whole dome -> black box, fog-tinted brown. Interior black backdrop for the inside (GUESSED from the name + black.tga);
/// retail streams the interior only inside its volume, our pre-stream shows it from outside. Not drawn (render only, no collision
/// in it). STILWATER_VOID166=0 = old.
pub fn void166(chunk: &mut sr_chunk::Chunk, name: &str) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("STILWATER_VOID166").as_deref() != Ok("0")) { return; }
    let void: Vec<usize> = chunk.objects.iter().filter(|o| o.name.to_ascii_lowercase().contains("void")).filter_map(|o| o.instance).collect();
    if void.is_empty() { return; }
    let before = chunk.meshes.len();
    chunk.meshes.retain(|m| !void.contains(&m.instance));
    log::info!("void166: {name}: {} void backdrop object(s), {} mesh(es) not drawn", void.len(), before - chunk.meshes.len());
}

/// vis166 AL166 (#299, USER s165 shot s165_299_building_lod.png: the Brown Baggers block at -281,-55 looks like the LOD model up
/// close): VERIFIED data (test vis166_at, job render12 16712): the DETAILED chunk sr_chunk08 holds, next to the real building
/// (BSRL4a_hull01 616 tris + BSRL4a_LrgD01 / smD01 / mdG01 / mdD01 / LrgC01), object BSRL4a_al01 = 12 tris (one box), texture
/// B04_AL01_V01.tga (far-LOD atlas), bounds equal to the hull (x -324.8..-279.7, y -4.9..10.6, z -50..0.3) -> the flat LOD box is
/// drawn over / z-fights the detailed building at every distance. --no-far changes nothing (it is not the _al layer). Rule: in a
/// city chunk (sr_chunk*, not *_al) an object named *_al<digits> whose submeshes all use *_al* textures AND whose box is at least
/// half covered by a detailed object of the same chunk (its twin) is a low-detail stand-in and is not drawn (GUESSED retail: a distance-faded LOD object; we have no per-object fade). Render only. STILWATER_AL166=0 = old.
pub fn al166(chunk: &mut sr_chunk::Chunk, name: &str) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("STILWATER_AL166").as_deref() != Ok("0")) { return; }
    let lname = name.to_ascii_lowercase();
    // only city chunks: in backdrop chunks (sr_finalcutscene_2 skyline, mp_bac_03) the *_AL boxes are the real content (census 16713)
    if !lname.starts_with("sr_chunk") || lname.contains("_al.") { return; }
    let is_al = |n: &str| { let l = n.to_ascii_lowercase(); l.rfind("_al").is_some_and(|i| { let d = &l[i + 3..]; !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()) }) };
    // and only when a detailed object of the same chunk covers >= half of the AL box (its detailed twin is really there)
    let vol = |lo: [f32; 3], hi: [f32; 3]| (0..3).map(|k| (hi[k] - lo[k]).max(0.0)).product::<f32>();
    let twin = |o: &sr_chunk::StaticObject| { let v = vol(o.bounds_min, o.bounds_max).max(1e-3); chunk.objects.iter().any(|q| !is_al(&q.name) && q.instance.is_some() && vol(std::array::from_fn(|k| o.bounds_min[k].max(q.bounds_min[k])), std::array::from_fn(|k| o.bounds_max[k].min(q.bounds_max[k]))) >= 0.5 * v) };
    let cand: Vec<usize> = chunk.objects.iter().filter(|o| is_al(&o.name) && twin(o)).filter_map(|o| o.instance).collect();
    if cand.is_empty() { return; }
    let tex_al = |m: &sr_chunk::ChunkMesh| !m.submeshes.is_empty() && m.submeshes.iter().all(|s| s.texture.and_then(|i| chunk.texture_name(i)).is_some_and(|t| t.to_ascii_lowercase().contains("_al")));
    let hide: Vec<usize> = cand.into_iter().filter(|i| chunk.meshes.iter().filter(|m| m.instance == *i).all(|m| tex_al(m))).collect();
    if hide.is_empty() { return; }
    let before = chunk.meshes.len();
    chunk.meshes.retain(|m| !hide.contains(&m.instance));
    log::info!("al166: {name}: {} *_alNN low-detail stand-in object(s), {} mesh(es) not drawn", hide.len(), before - chunk.meshes.len());
}

/// gunfloor167 FLOOR167 (#306, USER s167 'the floor of the club is flickering rapidly, probably a duplicate with no texture on top'):
/// VERIFIED data (test floor167_zfight, job scene12 16870): the base chunk sr_chunk06 holds an UNNAMED mesh (inst 2263, instance flags
/// 0x80000, one placeholder material bedspread1_ca.tga, 945 tris, bounds x 58.2..111.5 y -3.1..2.2 z -253.8..-203.2) = exactly the INT154
/// geometry box of the Tee'N'Ay interior sr_chunk06_sc (58,-4,-254 .. 112,3,-203), lying coplanar (mean dy 0.000-0.005 m) under every
/// floor object of the club (SCRL1B_HugeMain*, BarFloor01-04, SC_RLDmainStage01, steps ...; 320 m2) -> z-fight. Same kind of room shell
/// as int54 SHELL (sr_chunk04_cs inst 15, sto_hshirt1_ca), but stored in the base chunk. Rule: in a city base chunk (sr_chunk*, not an
/// interior, not *_al) an unnamed 0x80000 mesh whose x/z bounds equal (within 2 m per side) the INT154 geometry box of a Shop / World
/// interior (streamed whenever the player is near, so its real floor is there) is that interior's shell and is not drawn (GUESSED
/// retail: shadow / occlusion shell like int54). Render only, collision untouched. Mission / cutscene interiors (vk1 warehouse slab,
/// FLOOR152) are excluded: their real floor is only there in the mission; flat slabs too (FLOOR152 drops them 3 cm). Census (all 269 chunks,
/// job 16871): only sr_chunk06 inst 2263 is hidden. STILWATER_FLOOR167=0 = old.
pub fn floor167_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FLOOR167").as_deref() != Ok("0"))
}
pub fn floor167(chunk: &mut sr_chunk::Chunk, name: &str) {
    if !floor167_on() { return; }
    let lname = name.to_ascii_lowercase();
    if !lname.starts_with("sr_chunk") || lname.contains("_al.") || crate::int54::is_interior(&lname) { return; }
    let named: std::collections::HashSet<usize> = chunk.objects.iter().filter_map(|o| o.instance).collect();
    let mut hide: Vec<usize> = Vec::new();
    for m in &chunk.meshes {
        if named.contains(&m.instance) || hide.contains(&m.instance) || m.submeshes.is_empty() || m.positions.is_empty() { continue; }
        if !chunk.instances.get(m.instance).is_some_and(|i| i.flags & 0x8_0000 != 0) { continue; }
        let (lo, hi) = (m.bounds_min, m.bounds_max);
        if hi[1] - lo[1] <= 0.01 { continue; } // flat slabs: FLOOR152 already drops them 3 cm (census 16871: sr_chunk37 hs / js shop slabs stay as before)
        let near = |a: f32, b: i16| (a - b as f32).abs() <= 2.0;
        let hit = crate::interiors::BOXES154.iter().find(|b| {
            crate::interiors::find(b.chunk).is_some_and(|i| matches!(i.kind, crate::interiors::Kind::Shop | crate::interiors::Kind::World))
                && near(lo[0], b.geo[0]) && near(lo[2], b.geo[2]) && near(hi[0], b.geo[3]) && near(hi[2], b.geo[5])
                && lo[1] < b.geo[4] as f32 + 1.0 && hi[1] > b.geo[1] as f32 - 1.0
        });
        if let Some(b) = hit {
            hide.push(m.instance);
            log::info!("floor167: {name} unnamed 0x80000 inst {} ({} tris, x {:.1}..{:.1} y {:.1}..{:.1} z {:.1}..{:.1}) = room shell of {} -> not drawn", m.instance, m.indices.len() / 3, lo[0], hi[0], lo[1], hi[1], lo[2], hi[2], b.chunk);
        }
    }
    if hide.is_empty() { return; }
    chunk.meshes.retain(|m| !hide.contains(&m.instance));
}

/// door152 FLOOR152 (USER s152 shot 02 'the floor flickers a lot inside' the vk01 warehouse): VERIFIED data (sr-chunk test door152_dump,
/// job world12 15404, out/s152/door152/floor_wh.txt): sr_chunk07 holds an UNNAMED mesh (inst 4960, instance flags 0x81000, Ter_Concrete01,
/// 2 triangles, 833 m2) = one flat slab at y -4.000 over the whole warehouse footprint (x -64.8..-22.9, z -180.2..-135.7), and the vk01
/// mission variant sr_chunk07_vk1 (streamed on top of sr_chunk07 for the mission) has its real floors wh_floor01..09 at exactly y -4.000
/// -> coplanar, different triangulation = z-fight. The slab is the closed building's stand-in floor (GUESSED: retail does not draw both).
/// Fix: every unnamed 0x80000 mesh that is one flat horizontal slab (all vertices within 1 cm in y, 50-5000 m2) is drawn 3 cm lower, so
/// any real floor laid over it wins the depth test; alone it still shows (3 cm is not visible). Render only (collision untouched).
/// STILWATER_FLOOR152=0 = old.
pub fn floor152(chunk: &mut sr_chunk::Chunk, name: &str) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("STILWATER_FLOOR152").as_deref() != Ok("0")) { return; }
    let named: std::collections::HashSet<usize> = chunk.objects.iter().filter_map(|o| o.instance).collect();
    let mut n = 0usize;
    for m in chunk.meshes.iter_mut() {
        if named.contains(&m.instance) || !chunk.instances.get(m.instance).is_some_and(|i| i.flags & 0x8_0000 != 0) || m.positions.is_empty() { continue; }
        let (ylo, yhi) = m.positions.iter().fold((f32::MAX, f32::MIN), |a, p| (a.0.min(p[1]), a.1.max(p[1])));
        if yhi - ylo > 0.01 { continue; }
        let mut area = 0.0f32;
        for t in m.indices.chunks_exact(3) {
            let p = [0, 1, 2].map(|k| glam::Vec3::from(m.positions[t[k] as usize]));
            area += (p[1] - p[0]).cross(p[2] - p[0]).length() * 0.5;
        }
        if !(50.0..5000.0).contains(&area) { continue; } // building-sized only (the 8000-270000 m2 y -16 sea-floor planes stay)
        for p in m.positions.iter_mut() { p[1] -= 0.03; }
        m.bounds_min[1] -= 0.03;
        m.bounds_max[1] -= 0.03;
        n += 1;
        log::info!("floor152: {name} unnamed 0x80000 slab inst {} ({area:.0} m2 at y {ylo:.3}, x {:.1}..{:.1} z {:.1}..{:.1}) drawn 3 cm lower", m.instance, m.bounds_min[0], m.bounds_max[0], m.bounds_min[2], m.bounds_max[2]);
    }
    let _ = n;
}

/// cine122 (SR1 #90 + #41, tss_intro 'rainbow pillar'): VERIFIED data (job scene12 12504, STILWATER_MESH122_NEAR): the
/// streaky pillar next to the Carnales car = sr_chunk05 mesh 1592, an UNNAMED mesh (no static record) with instance flags
/// 0x88000, 120 verts, 5 submeshes of 12 triangles (boxes) carrying the textures of the named object '5_utilityPoleC13'
/// (758 verts) at exactly the same bbox. Drawn together, the low box (stretched Tele_Pole01_wo / rainpipe UVs) hides the
/// real pole and the cutscene walker goes 'through' it. Same pattern as world122 TWIN122 (NewsStand twins, props only).
/// Here: every unnamed 0x80000 mesh whose bbox matches a NAMED static object's meshes within 5 cm is not drawn.
/// Which copy retail draws = GUESSED (the named, detailed one; the twin looks like a proxy / LOD box).
/// STILWATER_TWINLOD122=0 = old (both drawn).
pub fn twinlod122_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_TWINLOD122").as_deref() != Ok("0"))
}

/// car130 SEMI130 (#160): the docks semi trailers (sr_chunk05 '5_semiTrailerA01/03/05', 2864 tris, JT_semi1_* maps + TW@ side ad)
/// each have an unnamed 0x80000 twin of 76 tris (flat grey box) whose bbox is 7-14 cm LARGER (VERIFIED test world128_mat job 13112:
/// twin [540.61,-3.98,374.10]..[549.92,0.45,390.07] vs named [540.68,-4.00,374.24]..[549.87,0.44,390.02]) -> missed the 5 cm match
/// and covered the real trailer = 'untextured grey trailer'. Twin match tolerance 25 cm (GUESSED). STILWATER_SEMI130=0 = old 5 cm.
pub fn semi130_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SEMI130").as_deref() != Ok("0"))
}

pub fn twinlod122(chunk: &mut sr_chunk::Chunk, name: &str) {
    if !twinlod122_on() { return; }
    use std::collections::{HashMap, HashSet};
    let named: HashSet<usize> = chunk.objects.iter().filter_map(|o| o.instance).collect();
    // named instance -> bbox over its meshes
    let mut boxes: HashMap<usize, ([f32; 3], [f32; 3])> = HashMap::new();
    let mut nverts: HashMap<usize, usize> = HashMap::new();
    for m in chunk.meshes.iter().filter(|m| named.contains(&m.instance)) {
        let e = boxes.entry(m.instance).or_insert(([f32::MAX; 3], [f32::MIN; 3]));
        for k in 0..3 { e.0[k] = e.0[k].min(m.bounds_min[k]); e.1[k] = e.1[k].max(m.bounds_max[k]); }
        *nverts.entry(m.instance).or_default() += m.positions.len();
    }
    let mut cut: HashSet<usize> = HashSet::new();
    for (mi, m) in chunk.meshes.iter().enumerate() {
        if named.contains(&m.instance) { continue; }
        if !chunk.instances.get(m.instance).is_some_and(|i| i.flags & 0x8_0000 != 0) { continue; }
        let tol = if semi130_on() { 0.25 } else { 0.05 }; // car130 SEMI130
        let hit = boxes.iter().find(|(_, (lo, hi))| (0..3).all(|k| (m.bounds_min[k] - lo[k]).abs() < tol && (m.bounds_max[k] - hi[k]).abs() < tol));
        if let Some((inst, _)) = hit {
            // conservative: only a twin LIGHTER than the named object (the pole: 120 vs 758 verts); a heavier twin may be
            // the detailed copy (NewsStand twin 178 tris vs 148, handled by world122 TWIN122 for cut props).
            let nv = nverts.get(inst).copied().unwrap_or(0);
            let lighter = m.positions.len() < nv;
            if std::env::var("STILWATER_TWINLOD122_LOG").is_ok() {
                let o = chunk.objects.iter().find(|o| o.instance == Some(*inst)).map(|o| o.name.as_str()).unwrap_or("?");
                log::info!("twinlod122: {name} mesh {mi} (inst {}, {} verts) = twin of '{o}' (inst {inst}, {nv} verts) - {}", m.instance, m.positions.len(), if lighter { "not drawn" } else { "kept (not lighter)" });
            }
            if lighter { cut.insert(mi); }
        }
    }
    track145(chunk, name, &named, &mut cut); // world145 TRACK145 (#251)
    if cut.is_empty() { return; }
    log::info!("twinlod122: {name}: {} unnamed 0x80000 twin meshes of named objects not drawn", cut.len());
    let meshes = std::mem::take(&mut chunk.meshes);
    chunk.meshes = meshes.into_iter().enumerate().filter(|(i, _)| !cut.contains(i)).map(|(_, m)| m).collect();
}

/// world145 TRACK145 (#251): the elevated track pieces (elTrackNew0x_me maps) have unnamed 0x80000 low-detail twins. Where the
/// named detail is cut into other lengths than the twin, the 25 cm bbox match above misses it and both are drawn; the twin
/// sr_chunk08 inst 1428 (curve at -223 7.5 21) then puts a flat rust deck (elTrackNew02) at rail height = the 'brown plank'
/// sections (VERIFIED from the chunk data: only place on the map where elTrackNew02 lies on the sleeper plane).
/// Rule: a twin whose surfaces are all elTrack maps is not drawn when >= 90 % of its upward area (1 m cells) is covered by
/// upward elTrack surfaces of named objects within 1.5 m height. STILWATER_TRACK145=0 = old (bbox rule only).
fn track145(chunk: &sr_chunk::Chunk, name: &str, named: &std::collections::HashSet<usize>, cut: &mut std::collections::HashSet<usize>) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("STILWATER_TRACK145").as_deref() != Ok("0")) { return; }
    let is_track = |s: &sr_chunk::SubMesh| s.texture.and_then(|t| chunk.texture_name(t)).is_some_and(|t| t.to_ascii_lowercase().starts_with("eltrack"));
    let samples = |m: &sr_chunk::ChunkMesh| -> Vec<[f32; 3]> {
        let mut out = Vec::new();
        for s in m.submeshes.iter().filter(|s| is_track(s)) {
            let a = s.first_index as usize;
            let b = (a + s.index_count as usize).min(m.indices.len());
            for t in m.indices[a.min(b)..b].chunks_exact(3) {
                let p: Vec<glam::Vec3> = t.iter().map(|&i| glam::Vec3::from(m.positions[i as usize])).collect();
                let n = (p[1] - p[0]).cross(p[2] - p[0]);
                if n.y.abs() < 0.75 * n.length() || n.length() < 1e-5 { continue; }
                for i in 0..=4 { for j in 0..=(4 - i) { out.push((p[0] * (i as f32 / 4.0) + p[1] * (j as f32 / 4.0) + p[2] * ((4 - i - j) as f32 / 4.0)).to_array()); } }
            }
        }
        out
    };
    let mut cells: std::collections::HashMap<(i32, i32), Vec<f32>> = Default::default();
    for m in chunk.meshes.iter().filter(|m| named.contains(&m.instance) && m.submeshes.iter().any(is_track)) {
        for p in samples(m) {
            let c = cells.entry((p[0].floor() as i32, p[2].floor() as i32)).or_default();
            if !c.iter().any(|y| (y - p[1]).abs() < 0.4) { c.push(p[1]); }
        }
    }
    if cells.is_empty() { return; }
    let mut n145 = 0;
    for (mi, m) in chunk.meshes.iter().enumerate() {
        if cut.contains(&mi) || named.contains(&m.instance) || m.submeshes.is_empty() || !m.submeshes.iter().all(is_track) { continue; }
        if !chunk.instances.get(m.instance).is_some_and(|i| i.flags & 0x8_0000 != 0) { continue; }
        let s = samples(m);
        if s.is_empty() { continue; }
        let hit = s.iter().filter(|p| (-1..=1).any(|dx| (-1..=1).any(|dz| cells.get(&(p[0].floor() as i32 + dx, p[2].floor() as i32 + dz)).is_some_and(|c| c.iter().any(|y| (y - p[1]).abs() < 1.5))))).count();
        let cov = hit as f32 / s.len() as f32;
        if cov >= 0.9 { cut.insert(mi); n145 += 1; }
    }
    if n145 > 0 { log::info!("track145: {name}: {n145} more elTrack twin meshes covered by the named track pieces not drawn"); }
}

/// road149 (#267): STILWATER_ROAD149=0 = old (floating road decals sampled on UV0).
/// wall172 WALLDCL172 (#312, default ON, =0 = c171_1): bb-floatingdecal1 decals on WALLS (graffiti RHPR1A_Hull01dclNN at -345 0 25)
/// carry the wall's planar brick tiling in UV0 (-3.7..5.8, 1.7 m per uv unit) and the tag's own 0..1 mapping in UV1 (VERIFIED dump,
/// sr-chunk test wall172_objs) -> on UV0 the tag repeated every 1.7 m. ROAD149's UV1 -> UV0 copy now also covers wall decals.
pub fn walldcl172_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_WALLDCL172").is_ok_and(|v| v.trim() == "0"))
}

/// wall172: average vertex-normal y of a submesh (road149 ground test: >= 0.7 = ground decal).
fn floating_ny172(m: &sr_chunk::ChunkMesh, s: &sr_chunk::SubMesh) -> f32 {
    let a = s.first_index as usize;
    let b = (a + s.index_count as usize).min(m.indices.len());
    m.indices[a.min(b)..b].iter().filter_map(|&i| m.normals.get(i as usize)).map(|n| n[1] / (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-6)).sum::<f32>() / (b.saturating_sub(a)).max(1) as f32
}

pub fn road149_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_ROAD149").is_ok_and(|v| v.trim() == "0"))
}

/// road149 (#267): diag log of every submesh with a vertex within r m (xz) of (x, z):
/// STILWATER_ROAD149_LOG=x,z,r. Shader, flags, all texture slots, consts, UV ranges per set.
fn road149_log(chunk: &sr_chunk::Chunk, m: &sr_chunk::ChunkMesh, s: &sr_chunk::SubMesh, name: &str) {
    static P: std::sync::OnceLock<Option<[f32; 3]>> = std::sync::OnceLock::new();
    let Some([x, z, r]) = *P.get_or_init(|| {
        let v: Vec<f32> = std::env::var("STILWATER_ROAD149_LOG").ok()?.split(',').filter_map(|t| t.trim().parse().ok()).collect();
        (v.len() == 3).then(|| [v[0], v[1], v[2]])
    }) else { return };
    let a = s.first_index as usize;
    let b = (a + s.index_count as usize).min(m.indices.len());
    let near = m.indices[a.min(b)..b].iter().any(|&i| m.positions.get(i as usize).is_some_and(|p| (p[0] - x).hypot(p[2] - z) < r || (p[0] - x).hypot(-p[2] - z) < r));
    if !near { return; }
    let rng = |uv: &[[f32; 2]]| {
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for &i in &m.indices[a.min(b)..b] { if let Some(t) = uv.get(i as usize) { for k in 0..2 { lo[k] = lo[k].min(t[k]); hi[k] = hi[k].max(t[k]); } } }
        format!("{:.2},{:.2}..{:.2},{:.2}", lo[0], lo[1], hi[0], hi[1])
    };
    let mat = chunk.materials.get(s.material);
    let tex: Vec<String> = mat.map_or(Vec::new(), |mat| mat.textures.iter().map(|(k, i)| format!("{k:08X}={}", chunk.texture_name(*i).unwrap_or("?"))).collect());
    let consts: Vec<String> = mat.map_or(Vec::new(), |mat| mat.consts.iter().map(|(k, v)| format!("{k:08X}={:.3}/{:.3}/{:.3}/{:.3}", v[0], v[1], v[2], v[3])).collect());
    log::info!("road149: {name} mat {} shader {:08X} flags {:X} tris {} tex0 {:?} slots {:?} consts {:?} uv0 {} uv1 {} uv2 {}",
        s.material, mat.map_or(0, |m| m.shader), s.flags, s.index_count / 3, s.texture.and_then(|i| chunk.texture_name(i)), tex, consts,
        rng(&m.uvs), rng(&m.uvs1), rng(&m.uvs2));
}

// vis166 (#302): dump of one chunk after the draw-filter pipeline: every instance with object name/flags, tris, bounds, materials.
#[cfg(test)]
mod vis166_tests {
    /// VOID166 census: every object named *void* in every chunk: tris, bounds, how many faces point away from the mesh centre.
    #[test]
    #[ignore]
    fn vis166_void_census() {
        let packs = sr_formats::vpp::PackSet::open_dir(std::env::var("SR1_PACKFILES").unwrap()).unwrap();
        let names: Vec<String> = packs.by_extension("bbchunk_xbox2").map(|(_, e)| e.name.clone()).collect();
        for n in names {
            let Ok(d) = packs.read(&n) else { continue };
            let Ok(k) = sr_chunk::parse(&d) else { continue };
            for o in k.objects.iter().filter(|o| o.name.to_ascii_lowercase().contains("void")) {
                let ms: Vec<&sr_chunk::ChunkMesh> = k.meshes.iter().filter(|m| Some(m.instance) == o.instance).collect();
                let (mut tris, mut out) = (0, 0);
                for m in &ms {
                    let n = m.positions.len().max(1) as f32;
                    let c = m.positions.iter().fold([0.0f32; 3], |a, p| [a[0] + p[0] / n, a[1] + p[1] / n, a[2] + p[2] / n]);
                    for t in m.indices.chunks(3) {
                        let (a, b, cc) = (m.positions[t[0] as usize], m.positions[t[1] as usize], m.positions[t[2] as usize]);
                        let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
                        let e2 = [cc[0] - a[0], cc[1] - a[1], cc[2] - a[2]];
                        let nn = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
                        let to = [a[0] - c[0], a[1] - c[1], a[2] - c[2]];
                        tris += 1;
                        if nn[0] * to[0] + nn[1] * to[1] + nn[2] * to[2] > 0.0 { out += 1; }
                    }
                }
                println!("VOIDC {n} {} flags {:#x} inst {:?} meshes {} tris {tris} outward(ccw) {out} {:.0?} {:.0?}", o.name, o.flags, o.instance, ms.len(), o.bounds_min, o.bounds_max);
            }
        }
    }
    /// #299: objects of the chunks in VIS166_AT_CHUNKS whose bounds come within VIS166_AT_R m (xz) of VIS166_AT=x,z (engine space).
    #[test]
    #[ignore]
    fn vis166_at() {
        let packs = sr_formats::vpp::PackSet::open_dir(std::env::var("SR1_PACKFILES").unwrap()).unwrap();
        let at: Vec<f32> = std::env::var("VIS166_AT").unwrap_or("-281,-55".into()).split(',').filter_map(|v| v.trim().parse().ok()).collect();
        let r: f32 = std::env::var("VIS166_AT_R").ok().and_then(|v| v.parse().ok()).unwrap_or(12.0);
        let list = std::env::var("VIS166_AT_CHUNKS").unwrap_or("sr_chunk06,sr_chunk07,sr_chunk07b,sr_chunk08,sr_chunk08b,sr_chunk06_al,sr_chunk07_al,sr_chunk07b_al,sr_chunk08_al,sr_chunk08b_al,sr_chunk07_bar,sr_chunk08_ls".into());
        for c in list.split(',') {
            let Ok(d) = packs.read(&format!("{c}.bbchunk_xbox2")) else { println!("AT {c} missing"); continue };
            let Ok(k) = sr_chunk::parse(&d) else { println!("AT {c} parse error"); continue };
            let mut n = 0;
            for m in &k.meshes {
                let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
                for p in &m.positions { for q in 0..3 { lo[q] = lo[q].min(p[q]); hi[q] = hi[q].max(p[q]); } }
                let dx = (lo[0] - at[0]).max(at[0] - hi[0]).max(0.0);
                let dz = (lo[2] - at[1]).max(at[1] - hi[2]).max(0.0);
                if (dx * dx + dz * dz).sqrt() > r { continue; }
                n += 1;
                let o = k.objects.iter().find(|o| o.instance == Some(m.instance));
                let tex: Vec<String> = m.submeshes.iter().map(|s| format!("{:?}", s.texture.and_then(|i| k.texture_name(i)))).collect();
                println!("AT {c} inst {} obj {} oflags {:#x} iflags {:#x} tris {} lo {:.1?} hi {:.1?} tex {}", m.instance, o.map_or("-", |o| o.name.as_str()), o.map_or(0, |o| o.flags), k.instances.get(m.instance).map_or(0, |i| i.flags), m.indices.len() / 3, lo, hi, tex.join(","));
            }
            println!("AT {c} meshes near: {n}");
        }
    }
    /// #300: every water submesh of every exterior chunk: bounds + height (canal / pool water vs the -6.02 sea).
    #[test]
    #[ignore]
    fn vis166_water() {
        let packs = sr_formats::vpp::PackSet::open_dir(std::env::var("SR1_PACKFILES").unwrap()).unwrap();
        let names: Vec<String> = packs.by_extension("bbchunk_xbox2").map(|(_, e)| e.name.clone()).filter(|n| !n.contains("_al.")).collect();
        for n in names {
            let Ok(d) = packs.read(&n) else { continue };
            let Ok(k) = sr_chunk::parse(&d) else { continue };
            for m in &k.meshes {
                for s in m.submeshes.iter().filter(|s| s.flags & sr_chunk::SUBMESH_WATER != 0) {
                    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
                    for &i in &m.indices[s.first_index as usize..(s.first_index + s.index_count) as usize] {
                        let p = m.positions[i as usize];
                        for q in 0..3 { lo[q] = lo[q].min(p[q]); hi[q] = hi[q].max(p[q]); }
                    }
                    let o = k.objects.iter().find(|o| o.instance == Some(m.instance));
                    println!("WAT {n} inst {} obj {} tris {} lo {:.1?} hi {:.1?} mat {}", m.instance, o.map_or("-", |o| o.name.as_str()), s.index_count / 3, lo, hi, s.material);
                }
            }
        }
    }
    /// AL166 census: every *_al<digits> object in the detailed chunks: tris, textures, size, and what AL166 does with it.
    #[test]
    #[ignore]
    fn vis166_al_census() {
        let packs = sr_formats::vpp::PackSet::open_dir(std::env::var("SR1_PACKFILES").unwrap()).unwrap();
        let names: Vec<String> = packs.by_extension("bbchunk_xbox2").map(|(_, e)| e.name.clone()).filter(|n| !n.contains("_al.") && !n.contains("alwaysload")).collect();
        let (mut all, mut hid) = (0, 0);
        for n in names {
            let Ok(d) = packs.read(&n) else { continue };
            let Ok(mut k) = sr_chunk::parse(&d) else { continue };
            let before: Vec<usize> = k.meshes.iter().map(|m| m.instance).collect();
            let objs: Vec<(String, Option<usize>, [f32; 3], [f32; 3])> = k.objects.iter().filter(|o| { let l = o.name.to_ascii_lowercase(); l.rfind("_al").is_some_and(|i| { let d = &l[i + 3..]; !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()) }) }).map(|o| (o.name.clone(), o.instance, o.bounds_min, o.bounds_max)).collect();
            if objs.is_empty() { continue; }
            let tex: Vec<(Option<usize>, String, usize)> = objs.iter().map(|(_, inst, _, _)| { let ms: Vec<&sr_chunk::ChunkMesh> = k.meshes.iter().filter(|m| Some(m.instance) == *inst).collect(); (*inst, ms.iter().flat_map(|m| m.submeshes.iter().map(|s| format!("{:?}", s.texture.and_then(|i| k.texture_name(i))))).collect::<Vec<_>>().join(","), ms.iter().map(|m| m.indices.len() / 3).sum()) }).collect();
            super::al166(&mut k, &n);
            for ((nm, inst, lo, hi), (_, tx, tris)) in objs.iter().zip(tex.iter()) {
                let gone = inst.is_some_and(|i| before.contains(&i) && !k.meshes.iter().any(|m| m.instance == i));
                all += 1; hid += usize::from(gone);
                println!("ALC {n} {nm} inst {inst:?} tris {tris} size {:.0} x {:.0} x {:.0} at {:.0?} hidden {gone} tex {tx}", hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2], lo);
            }
        }
        println!("ALC total {all} hidden {hid}");
    }
    #[test]
    #[ignore]
    fn vis166_dump() {
        let packs = sr_formats::vpp::PackSet::open_dir(std::env::var("SR1_PACKFILES").unwrap()).unwrap();
        for c in std::env::var("VIS166_CHUNK").unwrap_or("sr_chunk09_arena".into()).split(',') {
            let name = format!("{c}.bbchunk_xbox2");
            let d = packs.read(&name).unwrap();
            let mut chunk = sr_chunk::parse(&d).unwrap();
            println!("V166 {c} meshes {} inst {} objs {} bounds {:.0?} {:.0?}", chunk.meshes.len(), chunk.instances.len(), chunk.objects.len(), chunk.bounds_min, chunk.bounds_max);
            crate::bldmod::cut(&mut chunk, &name);
            crate::doors::extract(&mut chunk, &name);
            crate::props_dyn::extract(&mut chunk, &name);
            crate::int54::extract(&mut chunk, &name);
            super::proxy152(&mut chunk, &name);
            super::shadowocc156(&mut chunk, &name);
            super::twinlod122(&mut chunk, &name);
            let mut rows: Vec<(f32, String)> = Vec::new();
            for m in &chunk.meshes {
                let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
                for p in &m.positions { for k in 0..3 { lo[k] = lo[k].min(p[k]); hi[k] = hi[k].max(p[k]); } }
                let size = (0..3).map(|k| (hi[k] - lo[k]).max(0.0)).fold(0.0f32, f32::max);
                let o = chunk.objects.iter().find(|o| o.instance == Some(m.instance));
                let inst = chunk.instances.get(m.instance);
                let subs: Vec<String> = m.submeshes.iter().map(|s| {
                    let mat = chunk.materials.get(s.material);
                    let consts: Vec<String> = mat.map_or(Vec::new(), |mat| mat.consts.iter().map(|(k, v)| format!("{k:08X}={:.2}/{:.2}/{:.2}/{:.2}", v[0], v[1], v[2], v[3])).collect());
                    format!("[m{} sh {:08X} fl {:X} tris {} tex {:?} c {:?}]", s.material, mat.map_or(0, |m| m.shader), s.flags, s.index_count / 3, s.texture.and_then(|i| chunk.texture_name(i)), consts)
                }).collect();
                rows.push((size, format!("V166 {c} inst {} obj {} oflags {:#x} iflags {:#x} pos {:.0?} tris {} lo {:.0?} hi {:.0?} size {:.0} {}", m.instance, o.map_or("-", |o| o.name.as_str()), o.map_or(0, |o| o.flags), inst.map_or(0, |i| i.flags), inst.map(|i| i.position), m.indices.len() / 3, lo, hi, size, subs.join(" "))));
            }
            rows.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
            for r in rows.iter().take(60) { println!("{}", r.1); }
        }
    }
}

// gunfloor167 FLOOR167 (#306): coplanar overlapping horizontal surfaces (z-fight) after the draw-filter pipeline, in a box.
#[cfg(test)]
mod floor167_tests {
    fn filtered(packs: &sr_formats::vpp::PackSet, c: &str) -> Option<sr_chunk::Chunk> {
        let name = format!("{c}.bbchunk_xbox2");
        let d = packs.read(&name).ok()?;
        let mut k = sr_chunk::parse(&d).ok()?;
        crate::doors::extract(&mut k, &name);
        crate::props_dyn::extract(&mut k, &name);
        crate::int54::extract(&mut k, &name);
        super::proxy152(&mut k, &name);
        super::shadowocc156(&mut k, &name);
        super::al166(&mut k, &name);
        super::void166(&mut k, &name);
        super::floor167(&mut k, &name);
        super::floor152(&mut k, &name);
        super::dedupe115(&mut k, &name);
        super::twinlod122(&mut k, &name);
        super::dupdecal147(&mut k, &name);
        Some(k)
    }
    /// FLOOR167 census: every mesh floor167 hides in every chunk (log lines 'floor167:'), + unnamed 0x80000 meshes that come within
    /// 5 m of an INT154 box of any kind but are kept (near misses).
    #[test]
    #[ignore]
    fn floor167_census() {
        let _ = env_logger::builder().is_test(true).filter_level(log::LevelFilter::Info).try_init();
        let packs = sr_formats::vpp::PackSet::open_dir(std::env::var("SR1_PACKFILES").unwrap()).unwrap();
        let names: Vec<String> = packs.by_extension("bbchunk_xbox2").map(|(_, e)| e.name.clone()).collect();
        let (mut n, mut hid) = (0, 0);
        for nm in names {
            let Ok(d) = packs.read(&nm) else { continue };
            let Ok(mut k) = sr_chunk::parse(&d) else { continue };
            n += 1;
            let named: std::collections::HashSet<usize> = k.objects.iter().filter_map(|o| o.instance).collect();
            for m in k.meshes.iter().filter(|m| !named.contains(&m.instance) && k.instances.get(m.instance).is_some_and(|i| i.flags & 0x8_0000 != 0)) {
                for b in crate::interiors::BOXES154.iter() {
                    let e = [(m.bounds_min[0] - b.geo[0] as f32).abs(), (m.bounds_min[2] - b.geo[2] as f32).abs(), (m.bounds_max[0] - b.geo[3] as f32).abs(), (m.bounds_max[2] - b.geo[5] as f32).abs()];
                    if e.iter().all(|x| *x <= 5.0) { println!("F167C NEAR {nm} inst {} tris {} box {} kind {:?} err {:.1?}", m.instance, m.indices.len() / 3, b.chunk, crate::interiors::find(b.chunk).map(|i| format!("{:?}", i.kind)), e); }
                }
            }
            let before = k.meshes.len();
            super::floor167(&mut k, &nm);
            if k.meshes.len() != before { hid += before - k.meshes.len(); println!("F167C HID {nm}: {} mesh(es)", before - k.meshes.len()); }
        }
        println!("F167C chunks {n} hidden meshes {hid}");
    }
    /// FLOOR167_BOX=x0,z0,x1,z1 (default the Tee'N'Ay club 55,-258,115,-200), FLOOR167_CHUNKS (default sr_chunk06,sr_chunk06_sc).
    #[test]
    #[ignore]
    fn floor167_zfight() {
        let packs = sr_formats::vpp::PackSet::open_dir(std::env::var("SR1_PACKFILES").unwrap()).unwrap();
        let b: Vec<f32> = std::env::var("FLOOR167_BOX").unwrap_or("55,-258,115,-200".into()).split(',').filter_map(|v| v.trim().parse().ok()).collect();
        let list = std::env::var("FLOOR167_CHUNKS").unwrap_or("sr_chunk06,sr_chunk06_sc".into());
        // (chunk, mesh idx, inst, obj name, iflags, tex, tris: [p0,p1,p2])
        struct M { c: String, inst: usize, obj: String, iflags: u32, tex: String, tris: Vec<[[f32; 3]; 3]>, all_tris: usize }
        let mut ms: Vec<M> = Vec::new();
        for c in list.split(',') {
            let Some(k) = filtered(&packs, c) else { println!("F167 {c} missing"); continue };
            for m in &k.meshes {
                let mut tris = Vec::new();
                for (ti, t) in m.indices.chunks_exact(3).enumerate() {
                    let p = [0, 1, 2].map(|q| m.positions[t[q] as usize]);
                    let cx = (p[0][0] + p[1][0] + p[2][0]) / 3.0; let cz = (p[0][2] + p[1][2] + p[2][2]) / 3.0;
                    if !(cx >= b[0] && cx <= b[2] && cz >= b[1] && cz <= b[3]) { continue; }
                    let e1 = glam::Vec3::from(p[1]) - glam::Vec3::from(p[0]); let e2 = glam::Vec3::from(p[2]) - glam::Vec3::from(p[0]);
                    let n = e1.cross(e2);
                    if n.length() < 1e-6 || (n.y / n.length()).abs() < 0.95 { continue; }
                    let _ = ti;
                    tris.push(p);
                }
                if tris.is_empty() { continue; }
                let o = k.objects.iter().find(|o| o.instance == Some(m.instance));
                let tex: Vec<String> = m.submeshes.iter().map(|s| s.texture.and_then(|i| k.texture_name(i)).unwrap_or("-").to_string()).collect();
                ms.push(M { c: c.into(), inst: m.instance, obj: o.map_or("-".into(), |o| o.name.clone()), iflags: k.instances.get(m.instance).map_or(0, |i| i.flags), tex: tex.join(","), tris, all_tris: m.indices.len() / 3 });
            }
        }
        println!("F167 horizontal meshes in box: {}", ms.len());
        let inside = |q: [f32; 2], t: &[[f32; 3]; 3]| -> Option<f32> {
            let (a, b2, c) = ([t[0][0], t[0][2]], [t[1][0], t[1][2]], [t[2][0], t[2][2]]);
            let d = (b2[1] - c[1]) * (a[0] - c[0]) + (c[0] - b2[0]) * (a[1] - c[1]);
            if d.abs() < 1e-9 { return None; }
            let l1 = ((b2[1] - c[1]) * (q[0] - c[0]) + (c[0] - b2[0]) * (q[1] - c[1])) / d;
            let l2 = ((c[1] - a[1]) * (q[0] - c[0]) + (a[0] - c[0]) * (q[1] - c[1])) / d;
            let l3 = 1.0 - l1 - l2;
            (l1 >= -1e-4 && l2 >= -1e-4 && l3 >= -1e-4).then(|| l1 * t[0][1] + l2 * t[1][1] + l3 * t[2][1])
        };
        let mut rows = Vec::new();
        for (i, a) in ms.iter().enumerate() {
            for (j, bm) in ms.iter().enumerate() {
                if i == j { continue; }
                let (mut n, mut dy, mut area) = (0usize, 0.0f32, 0.0f32);
                for t in &a.tris {
                    let q = [(t[0][0] + t[1][0] + t[2][0]) / 3.0, (t[0][2] + t[1][2] + t[2][2]) / 3.0];
                    let y = (t[0][1] + t[1][1] + t[2][1]) / 3.0;
                    if let Some(yb) = bm.tris.iter().find_map(|u| inside(q, u).filter(|yb| (yb - y).abs() < 0.05)) {
                        n += 1; dy += yb - y;
                        area += (glam::Vec3::from(t[1]) - glam::Vec3::from(t[0])).cross(glam::Vec3::from(t[2]) - glam::Vec3::from(t[0])).length() * 0.5;
                    }
                }
                if n > 0 { rows.push((area, format!("F167 PAIR A {}#{} '{}' if {:#x} tex [{}] ({} tris) | B {}#{} '{}' if {:#x} tex [{}] ({} tris) | {} A-tris over B, area {:.1} m2, mean yB-yA {:.4}", a.c, a.inst, a.obj, a.iflags, a.tex, a.all_tris, bm.c, bm.inst, bm.obj, bm.iflags, bm.tex, bm.all_tris, n, area, dy / n as f32))); }
            }
        }
        rows.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
        for r in rows.iter().take(80) { println!("{}", r.1); }
        for m in ms.iter().filter(|m| m.tris.len() >= 2) {
            let (lo, hi) = m.tris.iter().flatten().fold(([f32::MAX; 3], [f32::MIN; 3]), |(mut lo, mut hi), p| { for q in 0..3 { lo[q] = lo[q].min(p[q]); hi[q] = hi[q].max(p[q]); } (lo, hi) });
            println!("F167 MESH {}#{} '{}' if {:#x} htris {} lo {:.2?} hi {:.2?} tex [{}]", m.c, m.inst, m.obj, m.iflags, m.tris.len(), lo, hi, m.tex);
        }
    }
}
