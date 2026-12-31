// SPDX-License-Identifier: Apache-2.0
//! cine121 (s121): #73 weapon material (Troy's magnum bright/flat) + held guns in gameplay lit like their holder,
//! #41 tss_intro pole, #51 Troy on the stairs. Notes docs/agent_notes/cine121.md.

fn sw(k: &str) -> bool { std::env::var(k).map_or(true, |v| v.trim() != "0") }

/// cine121 #73 GUNLIT121: guns held in gameplay (player + armed peds) take the character lighting like cutscene held
/// items (sr_render::charlit_paint120). STILWATER_GUNLIT121=0 = old (flat world ambient).
pub fn gunlit121_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| sw("STILWATER_GUNLIT121"))
}

/// cine121 #51 EDGE121: a standing actor whose floor-level toe hangs over a real step edge (ground under the toe
/// >= EDGE_DROP_M below the ground under the root) is moved back until the toe is over the floor; the shift is measured
/// ONCE when an authored segment starts (as feet120) and kept for the whole segment (EDGE119 kept the per-shot maximum,
/// which grew during the shot, and its 0.10 m drop rule also caught yard actors on uneven grass). GUESSED rule (retail
/// uses the authored positions; no retail shot of tss01 shot 4). default OFF (s121 wrap), =1 on.
/// s121 WRAP (coord: only #73 this session): DEFAULT OFF until LOOKED; STILWATER_EDGE121=1 to try.
pub fn edge121_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_EDGE121").is_ok_and(|v| v.trim() == "1"))
}
/// edge121: ground drop under the toe that counts as a step edge (GUESSED: a church step is ~0.15-0.2 m).
pub const EDGE_DROP_M: f32 = 0.12;
/// edge121: shoe tip distance past the toe joint (GUESSED: SR1 sneakers reach ~6-8 cm past Toe0).
pub const TIP_M: f32 = 0.07;
/// edge121: the floor must be found within this distance behind the shoe tip (a real step edge under the foot; job 12402
/// yard actors CS_snta / CS_stander01 needed 0.2-0.27 m = no edge under the tip, Troy 0.12-0.18 m). GUESSED.
pub const EDGE_NEAR_M: f32 = 0.2;
/// edge121: |collision ground - authored root| at most this for an actor that stands on a floor (Troy 0.008, Julius 0.033
/// VERIFIED log job 12403; yard actors 0.05-0.13). GUESSED threshold.
pub const ROOT_ON_M: f32 = 0.04;
type EdgeMap = Vec<(String, usize, glam::Vec3)>;
static EDGE121: std::sync::Mutex<EdgeMap> = std::sync::Mutex::new(Vec::new());
/// edge121: latched shift of (scene/actor) for authored segment `seg`, if measured.
pub fn edge121_get(scene: &str, actor: &str, seg: usize) -> Option<glam::Vec3> {
    let k = format!("{scene}/{actor}");
    EDGE121.lock().ok()?.iter().find(|(n, s, _)| *n == k && *s == seg).map(|x| x.2)
}
/// edge121: store the shift measured at the start of segment `seg` (logged when non-zero).
pub fn edge121_put(scene: &str, actor: &str, seg: usize, t: f32, v: glam::Vec3) {
    let Ok(mut m) = EDGE121.lock() else { return };
    let k = format!("{scene}/{actor}");
    if m.iter().any(|(n, s, _)| *n == k && *s == seg) { return; }
    if v != glam::Vec3::ZERO { log::info!("edge121: {k} seg {} t {t:.2} shift {:.3} m ({:+.3}, {:+.3})", seg as i64, v.length(), v.x, v.z); }
    m.push((k, seg, v));
}

/// cine121 #73 WPN121: retail weapon materials (bb-standard_s, VERIFIED test cine121_wmat: p_colt_anaconda Specular_Power
/// 100 / Specular_Alpha 0.43 + 0.08, saharafalcon 60 / 0.40 + saharaFalcon_sp map, cut_pistol 60 / 0.17 + beretta_sp ...)
/// get their Blinn specular (sr-render entity.wgsl kind 4 path, as the SR1 skin) instead of diffuse only. Constant names
/// VERIFIED (volition_crc of the bb-standard fxo strings); how retail maps Specular_Alpha into the highlight = GUESSED
/// (same mapping as face117 skin). STILWATER_WPN121=0 = old (diffuse only).
pub fn wpn121_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| sw("STILWATER_WPN121"))
}
const SPEC_MAP: u32 = 0xe848_c9ca; // bb-standard specular map slot (VERIFIED: saharaFalcon_sp.tga / beretta_sp.tga in it)
const SPEC_MAP_AMOUNT: u32 = 0xcf3c_bd59; // Specular_Map_Amount
const SPEC_POWER: u32 = 0x08cc_10ef; // Specular_Power
const SPEC_ALPHA: u32 = 0x73a6_2825; // Specular_Alpha
const SPEC_COLOR: u32 = 0xc510_59a6; // Specular_Color
/// wpn121: (spec map, EntityDraw.light60, light60c) of weapon material `m`, None = no retail specular (or switch off).
pub fn wpn121_spec(p: &sr_formats::mesh::Sr1Mesh, m: usize) -> Option<(Option<String>, [f32; 4], [f32; 4])> {
    if !wpn121_on() { return None; }
    let mat = p.materials.get(m)?;
    let k = |h: u32| mat.constants.iter().find(|(x, _)| *x == h).map(|(_, v)| *v);
    let alpha = k(SPEC_ALPHA)?[0];
    if !(alpha > 0.001) { return None; }
    let power = k(SPEC_POWER).map_or(60.0, |v| v[0]).clamp(1.0, 256.0);
    let col = k(SPEC_COLOR).unwrap_or([1.0; 4]);
    let map = if k(SPEC_MAP_AMOUNT).map_or(0.0, |v| v[0]) > 0.01 {
        mat.textures.iter().find(|(h, _)| *h == SPEC_MAP).and_then(|(_, i)| p.texture_names.get(*i)).filter(|n| !n.to_ascii_lowercase().starts_with("missing")).map(|n| n.to_ascii_lowercase())
    } else { None };
    Some((map, [power, alpha.min(1.0), 0.0, 4.0], [col[0].clamp(0.0, 1.0), col[1].clamp(0.0, 1.0), col[2].clamp(0.0, 1.0), 0.0]))
}

#[cfg(test)]
mod tests {
    fn packs() -> Option<std::sync::Arc<sr_formats::vpp::PackSet>> {
        let dir = std::env::var("SR1_PACKFILES").ok()?;
        Some(std::sync::Arc::new(sr_formats::vpp::PackSet::open_dir(std::path::Path::new(&dir)).ok()?))
    }
    /// #73 evidence: retail weapon mesh materials: shader (fxo name by crc), texture slots + constants with names
    /// recovered from fxo strings (volition_crc), texture sizes / mean colour, peg contents.
    #[test]
    fn cine121_wmat() {
        let Some(packs) = packs() else { eprintln!("cine121: SR1_PACKFILES unset"); return };
        let assets = sr_character::Assets::from_packset(packs.clone());
        let mut names: std::collections::HashMap<u32, String> = Default::default();
        let mut shaders: std::collections::HashMap<u32, String> = Default::default();
        let fxo: Vec<(String, Vec<u8>)> = packs.by_extension("fxo_xbox2").filter_map(|(a, e)| Some((e.name.clone(), a.read(e).ok()?))).collect();
        for (n, data) in &fxo {
            let stem = n.rsplit_once('.').map_or(n.as_str(), |x| x.0).to_string();
            let mut vars = vec![stem.clone()];
            if let Some((s, _)) = stem.rsplit_once('_') { vars.push(s.to_string()); }
            for v in vars { shaders.entry(sr_hash::volition_crc(v.as_bytes())).or_insert(v); }
            for s in sr_hash::extract_ascii_strings(data, 3) {
                names.entry(sr_hash::volition_crc(s.as_bytes())).or_insert(s);
            }
        }
        eprintln!("cine121 wmat: {} fxo files, {} strings", fxo.len(), names.len());
        let nm = |h: u32| names.get(&h).cloned().unwrap_or_else(|| "?".into());
        let list = std::env::var("CINE121_MESHES").unwrap_or_else(|_| "p_colt_anaconda,saharafalcon,cut_pistol,p_tec9,p_mac_10,cut_ak47,p_glock21c,p_batwood".into());
        for m in list.split(',') {
            let file = format!("{m}.smesh_xbox2");
            let Ok(data) = packs.read(&file) else { eprintln!("cine121 wmat {m}: missing"); continue };
            let Ok(p) = sr_formats::mesh::parse(&data) else { eprintln!("cine121 wmat {m}: parse fail"); continue };
            eprintln!("cine121 wmat {m}: {} materials, textures {:?}", p.materials.len(), p.texture_names);
            for (i, mat) in p.materials.iter().enumerate() {
                eprintln!("cine121 wmat {m} mat{i} shader {:08x} {} plan {:?}", mat.shader, shaders.get(&mat.shader).map_or("?", |s| s.as_str()), p.material_plan(i));
                for (h, t) in &mat.textures { eprintln!("cine121 wmat {m} mat{i}  tex {:08x} {} = {}", h, nm(*h), p.texture_names.get(*t).map_or("-", |s| s.as_str())); }
                for (h, v) in &mat.constants { eprintln!("cine121 wmat {m} mat{i}  const {:08x} {} = {:.3?}", h, nm(*h), v); }
            }
            let pegs = vec![format!("{m}.peg_xbox2"), "always_loaded.peg_xbox2".to_owned()];
            for t in &p.texture_names {
                if let Some(d) = assets.texture(&pegs, t) {
                    let n = (d.rgba.len() / 4).max(1);
                    let mut s = [0f64; 4];
                    for px in d.rgba.chunks_exact(4) { for c in 0..4 { s[c] += px[c] as f64; } }
                    eprintln!("cine121 wmat {m} texture {t}: {}x{} fmt {} mean rgba {:.0} {:.0} {:.0} {:.0}", d.width, d.height, d.format, s[0] / n as f64, s[1] / n as f64, s[2] / n as f64, s[3] / n as f64);
                } else { eprintln!("cine121 wmat {m} texture {t}: not found"); }
            }
            if let Ok(pd) = packs.read(&format!("{m}.peg_xbox2")) && let Ok(es) = sr_formats::peg::entries(&pd) {
                for e in es { eprintln!("cine121 wmat {m} peg {} {}x{} fmt {} mips {}", e.name, e.width, e.height, e.format, e.mips); }
            }
        }
        // shader names (all), for offline matching of other hashes
        let mut v: Vec<_> = shaders.iter().collect();
        v.sort_by(|a, b| a.1.cmp(b.1));
        eprintln!("cine121 fxo names: {}", v.iter().map(|(h, n)| format!("{h:08x}={n}")).collect::<Vec<_>>().join(" "));
    }
}
