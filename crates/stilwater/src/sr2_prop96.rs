// SPDX-License-Identifier: Apache-2.0
//! cut96 (session 96): retail cutscene HELD ITEMS. The cutscene xtbl lists, per shot per character,
//! `<Options><Item>name</Item></Options>` (TSSP02-01: JANE holds `mic_no6_cut` in every shot entry; 22 retail scenes use it:
//! beretta, cellphone_PC / cellphone_NPC, ak47, winebottle, samurai_sword, glock, machete, silenced pistol, Mic_No6_cut).
//! Item name -> retail items_3d.xtbl `<Item><Name>` -> `<Mesh><Filename>` (mic_no6_cut.SMESHX) -> meshes.vpp_pc
//! `<stem>.smesh_pc` + `.g_smesh_pc` (same layout as .cmesh_pc: magic 0x424BD00D v33, VERIFIED header bytes on p_beretta).
//! The item is drawn at the holder's rig tag `r-hand` (bone R-HandProp, as the gameplay weapon props, sr2_gun70::hand_pal71).
//! Switch: STILWATER_CUT96 (default ON, =0 = old: items ignored). STILWATER_CUT96_HAND=bind = prop at the hand's bind
//! prop offset instead of the clip-keyed R-HandProp bone (evidence knob).

use glam::{Mat4, Vec3};
use std::collections::HashMap;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| { let on = std::env::var("STILWATER_CUT96").map_or(true, |v| v.trim() != "0"); log::info!("cut96: STILWATER_CUT96 {}", if on { "ON" } else { "OFF" }); on })
}

/// cut97 (session 97): STILWATER_CUT97 (default ON, =0 = cut96 path: cmesh parser on the smesh = only the shadow batch,
/// item skipped). ON: retail smesh layout (sr_formats::sr2_charmesh::parse_sr2_smesh) + fmt-4 uv, and the item's
/// weapon_handle tag placed on the r-hand tag (vertices moved by the inverse handle; GUESSED = how retail attaches
/// items_3d props, p_beretta's handle is identity so weapons are unchanged). STILWATER_CUT97_DUMP=1 writes the item's
/// smesh_pc / g_smesh_pc to _engine_scratch/s97/cut97/ (evidence).
pub(crate) fn on97() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| { let on = std::env::var("STILWATER_CUT97").map_or(true, |v| v.trim() != "0"); log::info!("cut97: STILWATER_CUT97 {}", if on { "ON" } else { "OFF" }); on })
}

/// mic98 (session 98): STILWATER_MIC98 (default ON, =0 = cut97 behaviour). ON: (a) smesh LOD records at align16(mh+0x28)
/// (sr_formats::sr2_charmesh, fixes p_samurai_sword = only its shadow batch -> item MISSING); (b) the reporter mic slid up its own
/// axis so the hand holds the END of the handle (GUESSED amount, see mic_slide98). STILWATER_MIC98_SLIDE=<m> overrides the slide.
pub(crate) fn on98() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| { let on = std::env::var("STILWATER_MIC98").map_or(true, |v| v.trim() != "0"); log::info!("mic98: STILWATER_MIC98 {}", if on { "ON" } else { "OFF" }); on })
}

/// mic98: extra slide (m, along the item +Y = handle -> head) for the retail reporter mic. Evidence (12401/12403 STILWATER_MIC98_LOG):
/// the retail clips aim the mic AT the mouth tag (TSSP02-01 Jane axis within 11-14 deg, TSSE04-01 reporter 5 deg) from 0.28-0.32 m
/// (R-HandProp unkeyed = bind), but with the retail weapon_handle grip (-0.1795 below the head) the head stops 0.11-0.14 m short
/// (chest/chin). Retail = head at the mouth (USER). Slide 0.06 m = hand at the bottom end of the handle (handle end 1 cm below the
/// prop bone) -> head ~0.05-0.08 m from the mouth tag. GUESSED amount (no retail attach data beyond the handle tags).
fn mic_slide98(stem: &str) -> f32 {
    if !stem.starts_with("mic_") { return 0.0; }
    if let Some(v) = std::env::var("STILWATER_MIC98_SLIDE").ok().and_then(|v| v.trim().parse::<f32>().ok()) { return v; }
    0.06
}

/// gun99b: STILWATER_GUN99 (default ON, =0 old): draw retail <ItemLeft> items at the holder's l-hand tag.
pub(crate) fn on99() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| { let on = std::env::var("STILWATER_GUN99").map_or(true, |v| v.trim() != "0"); log::info!("gun99: STILWATER_GUN99 {}", if on { "ON" } else { "OFF" }); on })
}

/// gun99b: retail movie bitmap (fire_a.mov = always_loaded_effects.peg_pc 64x64 19-frame 30 fps flipbook of a ragged orange fire
/// puff; all frames decoded + LOOKED via cfg(test) gun99b_fire) -> ONE frame (default 12 = brightest; STILWATER_GUN99_FRAME=n)
/// uploaded under key(name). muzz_handgun's flash bitmap; replaces the fx98b exp_flare04 round-glow stand-in. Flipbook
/// animation NOT done (GUESSED single frame). None (STILWATER_GUN99=0 / not found) -> caller keeps the stand-in.
pub(crate) fn mov99(renderer: &mut sr_render::Renderer, name: &str) -> Option<String> {
    if !on99() { return None; }
    let inst = sr_formats::sr2_tables::Sr2Install::find_default()?;
    let stem = "always_loaded_effects";
    let (h, g) = (inst.read(&format!("{stem}.peg_pc"))?, inst.read(&format!("{stem}.g_peg_pc"))?);
    let p = sr_formats::sr2_peg::parse(&h).ok()?;
    let e = p.entries.iter().find(|e| e.name.eq_ignore_ascii_case(name))?;
    let n = (e.frames as usize).max(1);
    let f = std::env::var("STILWATER_GUN99_FRAME").ok().and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(12).min(n - 1);
    let im = sr_formats::sr2_peg::decode(&g, e, f, 0).ok()?;
    let k = crate::sr2_assets::key(name);
    crate::sr2_assets::ensure_gpu_data(renderer, &[std::sync::Arc::new(sr_render::TextureData::from_rgba_auto(&k, im.width as u32, im.height as u32, im.rgba))]);
    log::info!("gun99: {name} = {stem} frame {f}/{n} {}x{} -> {k}", im.width, im.height);
    Some(k)
}

fn hand_bind() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(hand_bind_raw146); } hand_bind_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn hand_bind_raw146() -> bool { std::env::var("STILWATER_CUT96_HAND").is_ok_and(|v| v.trim().eq_ignore_ascii_case("bind")) }

/// items_3d.xtbl Name -> smesh member stem (lower case, no extension).
pub(crate) fn item_mesh(inst: &sr_formats::sr2_tables::Sr2Install, item: &str) -> Option<String> {
    let x = inst.xtbl("items_3d").ok()?;
    let r = x.records().iter().find(|r| r.get("Name").is_some_and(|n| n.trim().eq_ignore_ascii_case(item.trim())))?;
    let f = r.get("Mesh/Filename")?.trim();
    let n = f.rsplit(['\\', '/']).next().unwrap_or(f);
    let stem = n.rsplit_once('.').map_or(n, |(a, _)| a).to_ascii_lowercase();
    (!stem.is_empty()).then_some(stem)
}

/// Load a retail item mesh as a one-bone body (vertices rigid on bone 0; palette = the item's world matrix).
pub(crate) fn load_item(inst: &sr_formats::sr2_tables::Sr2Install, item: &str) -> Option<crate::sr2_peds::CpuBody> {
    let Some(stem) = item_mesh(inst, item) else { log::warn!("cut96: item {item}: no items_3d.xtbl record"); return None };
    let (Some(cpu), Some(gpu)) = (inst.read(&format!("{stem}.smesh_pc")), inst.read(&format!("{stem}.g_smesh_pc"))) else { log::warn!("cut96: item {item}: {stem}.smesh_pc / .g_smesh_pc not found"); return None };
    if std::env::var("STILWATER_CUT97_DUMP").is_ok_and(|v| v.trim() == "1") { // cut97 evidence
        let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../_engine_scratch/s97/cut97");
        let _ = std::fs::create_dir_all(out); let _ = std::fs::write(format!("{out}/{stem}.smesh_pc"), &cpu); let _ = std::fs::write(format!("{out}/{stem}.g_smesh_pc"), &gpu);
    }
    if std::env::var("STILWATER_MIC98_LOG").is_ok_and(|v| v.trim() == "1") { // mic98b evidence: raw item bytes before the parse (parse failures too)
        let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../_engine_scratch/s98/mic98");
        let _ = std::fs::create_dir_all(out); let _ = std::fs::write(format!("{out}/{stem}.smesh_pc"), &cpu); let _ = std::fs::write(format!("{out}/{stem}.g_smesh_pc"), &gpu);
    }
    let parsed = if on97() { sr_formats::sr2_charmesh::parse_sr2_smesh(&cpu, &gpu) } else { sr_formats::sr2_charmesh::parse_sr2_charmesh(&cpu, &gpu) }; // cut97
    #[allow(unused_mut)]
    let mut mesh = match parsed { Ok(m) => m, Err(e) => { log::warn!("cut96: item {item}: {stem}.smesh_pc parse: {e}"); return None } };
    if on97() && let Some((tp, tq)) = crate::sr2_weap75::smesh_tag76(&cpu, "weapon_handle") { // cut97: handle tag -> item origin
        let inv = Mat4::from_rotation_translation(tq, tp).inverse();
        if inv.is_finite() && inv != Mat4::IDENTITY {
            for l in &mut mesh.lods { for v in &mut l.vertices { v.pos = inv.transform_point3(Vec3::from(v.pos)).into(); v.normal = inv.transform_vector3(Vec3::from(v.normal)).into(); } }
            log::info!("cut97: item {item}: vertices moved by inverse weapon_handle ({tp:?})");
        }
    }
    let sl = if on98() && on97() { mic_slide98(&stem) } else { 0.0 };
    if sl != 0.0 { // mic98: hand at the handle end (GUESSED amount)
        for l in &mut mesh.lods { for v in &mut l.vertices { v.pos[1] += sl; } }
        log::info!("mic98: item {item}: slid {sl:.3} m along +Y (hand at the handle end)");
    }
    let mut mdraws = crate::sr2_assets::cmesh_draws(&cpu).map(|x| x.1).unwrap_or_default();
    // mic98: material colour constant -> tint for items (retail bottlewine.smesh_pc bb-simple3: GREYSCALE bottlewine_gl.tga + consts
    // (0.44,0.16,0.16) body / (0.75,0.40,0.17) label = red wine bottle; drawn untinted = pale white). GUESSED: bb-simple3 PS = diffuse x c24
    // like bb-cloth1 / sr2-carsimple1 (bytecode not read). Beretta/mic/sword/ak47 consts are (1,1,1) = unchanged. sRGB (skinned path).
    if on98() { for d in &mut mdraws { if !d.skip && d.tint == [1.0; 3] && d.colour[..3].iter().any(|c| (c - 1.0).abs() > 1e-3) { d.tint = [d.colour[0].max(0.0), d.colour[1].max(0.0), d.colour[2].max(0.0)]; log::info!("mic98: item {item}: tint {:?} from material colour", d.tint); } } }
    let textures = crate::sr2_assets::textures_for(&mdraws, &[stem.as_str()]);
    let lods = crate::sr2_peds::mesh_to_lods51(&mesh, &|_| true, &mdraws, &HashMap::new());
    if std::env::var("STILWATER_MIC98_LOG").is_ok_and(|v| v.trim() == "1") { // mic98 evidence: materials + decoded textures
        for (i, d) in mdraws.iter().enumerate() { log::info!("mic98: item {item} draw {i}: {d:?}"); }
        let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../_engine_scratch/s98/mic98");
        let _ = std::fs::create_dir_all(out);
        for t in &textures { if let Some(l0) = t.levels.first() { let _ = std::fs::write(format!("{out}/{}_{}x{}_{:?}.raw", t.name.replace([':', '/', '\\'], "_"), t.width, t.height, t.format), l0); } }
        let _ = std::fs::write(format!("{out}/{stem}.smesh_pc"), &cpu); let _ = std::fs::write(format!("{out}/{stem}.g_smesh_pc"), &gpu);
    }
    if let Some(l) = mesh.lods.first() {
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        let (mut ulo, mut uhi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for v in &l.vertices { let p = Vec3::from(v.pos); lo = lo.min(p); hi = hi.max(p); for k in 0..2 { ulo[k] = ulo[k].min(v.uv[k]); uhi[k] = uhi[k].max(v.uv[k]); } }
        log::info!("cut96: item {item} = {stem}.smesh_pc: {} LODs, LOD0 {} verts fmt {} stride {} {} tris, bounds {lo:.3?}..{hi:.3?}, uv {ulo:.2?}..{uhi:.2?}, {} materials, textures {:?}, tags {}",
            mesh.lods.len(), l.vertices.len(), l.vertex_format, l.stride, l.indices.len() / 3, mesh.materials.len(), mdraws.iter().filter_map(|d| d.diffuse.clone()).collect::<Vec<_>>(), crate::sr2_weap75::smesh_tag76(&cpu, "weapon_handle").map_or("no weapon_handle".to_string(), |t| format!("weapon_handle {t:?}")));
    }
    if let Some(l) = mesh.lods.first() {
        let subs: Vec<String> = l.submeshes.iter().map(|sm| format!("mat {} idx {}+{} vids {:?} shader {:?} skip {:?}", sm.material, sm.first_index, sm.index_count, sm.vids, mdraws.get(sm.material as usize).map(|d| d.shader_name), mdraws.get(sm.material as usize).map(|d| d.skip))).collect();
        let raw: Vec<String> = (0..3).filter_map(|i| gpu.get(i * l.stride as usize..(i + 1) * l.stride as usize)).map(|b| b.iter().map(|x| format!("{x:02x}")).collect::<String>()).collect();
        log::info!("cut96: item {item} submeshes {subs:?} draws {} raw verts {raw:?}", mdraws.len());
    }
    if lods.first().is_none_or(|l| l.is_empty()) { log::warn!("cut96: item {item}: no drawable LOD"); return None; }
    Some(crate::sr2_peds::CpuBody { name: format!("cut96:{stem}"), lods, textures, weight: 1.0, female: None, cats: Vec::new(), role: None })
}

/// Item palette matrix (holder model space, mirrored like the skin) at the rig tag r-hand.
/// `g` = the holder's global (model-space) bone matrices of this frame.
pub(crate) fn hand96(rig: &sr_anim::Rig, g: &[Mat4], mirror: bool) -> Option<Mat4> { hand96s(rig, g, mirror, false) }
/// gun99b: same at the l-hand tag (bone L-HandProp) for retail <ItemLeft>.
pub(crate) fn hand96l(rig: &sr_anim::Rig, g: &[Mat4], mirror: bool) -> Option<Mat4> { hand96s(rig, g, mirror, true) }
fn hand96s(rig: &sr_anim::Rig, g: &[Mat4], mirror: bool, left: bool) -> Option<Mat4> {
    let tag = rig.tags.iter().find(|t| t.name.eq_ignore_ascii_case(if left { "l-hand" } else { "r-hand" }));
    let bone = tag.map(|t| t.bone).or_else(|| rig.find(if left { "L-HandProp" } else { "R-HandProp" }))?;
    let mut gb = *g.get(bone)?;
    if hand_bind() && let Some(p) = rig.bones.get(bone).and_then(|b| b.parent) && let Some(gp) = g.get(p).copied() {
        gb = gp * Mat4::from_translation(rig.bones[bone].local_offset);
    }
    let tag_m = tag.map_or(Mat4::IDENTITY, |t| Mat4::from_translation(t.translation) * Mat4::from_mat3(t.rotation.transpose()));
    if std::env::var("STILWATER_MIC98_LOG").is_ok_and(|v| v.trim() == "1") { // mic98 evidence: holder bones (model space) at this frame
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.load(std::sync::atomic::Ordering::Relaxed);
        if n == 0 { log::info!("mic98: rig bones {:?} tags {:?}", rig.bones.iter().enumerate().map(|(i, b)| format!("{i}:{}<{:?}", b.name, b.parent)).collect::<Vec<_>>(), rig.tags.iter().map(|t| format!("{}@{}", t.name, t.bone)).collect::<Vec<_>>()); }
        if N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 20 == 0 {
            let p = |n: &str| rig.find(n).and_then(|i| g.get(i)).map(|m| m.w_axis.truncate());
            let names = ["Head", "Neck", "R-Clavicle", "R-UpperArm", "R-Forearm", "R-Hand", "R-HandProp", "L-Hand", "Pelvis"];
            let v: Vec<String> = names.iter().map(|n| format!("{n}={:.3?}", p(n))).collect();
            log::info!("mic98: tag {:?} bone {} ({}) tag_t {:?} tag_rot {:?} | {}", tag.map(|t| t.name.as_str()), bone, rig.bones[bone].name, tag.map(|t| t.translation), tag.map(|t| t.rotation), v.join(" "));
            let r = g.get(bone).map(|m| (m.x_axis.truncate(), m.y_axis.truncate(), m.z_axis.truncate()));
            if let (Some(h), Some(pp)) = (rig.find("R-Hand").and_then(|i| g.get(i)), g.get(bone)) { let rel = h.inverse() * *pp; log::info!("mic98: R-HandProp rel R-Hand rot {:.3?} t {:.3?}", glam::Quat::from_mat4(&rel), rel.w_axis.truncate()); }
            log::info!("mic98: bone axes {r:.3?} bind_local {:?} parent {:?}", rig.bones[bone].local_offset, rig.bones[bone].parent.map(|q| rig.bones[q].name.clone()));
        }
    }
    if std::env::var("STILWATER_MIC98_LOG").is_ok_and(|v| v.trim() == "1") { // mic98b evidence: mic head vs mouth tag (model space)
        static M: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        if M.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 10 == 0 {
            let hh = gb * tag_m;
            let grip = hh.w_axis.truncate(); let ball = hh.transform_point3(Vec3::new(0., 0.18 + if on98() { mic_slide98("mic_") } else { 0.0 }, 0.)); let axis = hh.transform_vector3(Vec3::Y).normalize_or_zero();
            let mouth = rig.tags.iter().find(|t| t.name.eq_ignore_ascii_case("mouth")).and_then(|t| g.get(t.bone).map(|m| (*m * Mat4::from_translation(t.translation)).w_axis.truncate()));
            if let Some(mo) = mouth { let d = (mo - grip).normalize_or_zero(); log::info!("mic98b: grip {grip:.3} ball {ball:.3} mouth {mo:.3} ball-mouth {:.3} m (dy {:.3}) grip-mouth {:.3} m angle(axis, grip->mouth) {:.1} deg axis {axis:.3}", ball.distance(mo), ball.y - mo.y, grip.distance(mo), axis.dot(d).clamp(-1., 1.).acos().to_degrees()); }
        }
    }
    let h = gb * tag_m;
    if left && std::env::var("STILWATER_GUN99_LOG").is_ok_and(|v| v.trim() == "1") { // gun99b evidence: left-hand item vs hand bones (model space)
        static L: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        if L.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 30 == 0 { let p = |n: &str| rig.find(n).and_then(|i| g.get(i)).map(|m| m.w_axis.truncate()); log::info!("gun99b: l-hand tag {:?} bone {} ({}) item {:.3?} L-Hand {:.3?} L-HandProp {:.3?} R-Hand {:.3?} Pelvis {:.3?}", tag.map(|t| (t.name.as_str(), t.translation)), bone, rig.bones[bone].name, h.w_axis.truncate(), p("L-Hand"), p("L-HandProp"), p("R-Hand"), p("Pelvis")); }
    }
    let s = Mat4::from_scale(Vec3::new(-1., 1., 1.));
    let pal = if mirror { s * h * s } else { h };
    pal.is_finite().then_some(pal)
}

/// gun99 evidence (STILWATER_GUN99_LOG=1): world positions of a prop actor's bones (CGUN*) and a holder's hand bones (COP*, others)
/// at this cutscene time, once per (actor, time).
pub(crate) fn gun99_log(name: &str, t: f32, rig: &sr_anim::Rig, g: &[Mat4], base: &Mat4) {
    if !std::env::var("STILWATER_GUN99_LOG").is_ok_and(|v| v.trim() == "1") { return; }
    static LAST: std::sync::Mutex<Option<HashMap<String, f32>>> = std::sync::Mutex::new(None);
    { let mut l = LAST.lock().unwrap(); let m = l.get_or_insert_with(HashMap::new); if m.get(name).is_some_and(|x| (x - t).abs() < 0.03) { return; } m.insert(name.to_string(), t); }
    let w = |i: usize| g.get(i).map(|m| { let l = m.w_axis.truncate(); base.transform_point3(Vec3::new(-l.x, l.y, l.z)) });
    let up = name.to_ascii_uppercase();
    if up.starts_with("CGUN") || rig.find("Pelvis").or_else(|| rig.find("pelvis")).is_none() {
        let v: Vec<String> = rig.bones.iter().enumerate().map(|(i, b)| format!("{}<{:?}={:.3?}", b.name, b.parent, w(i))).collect();
        let tg: Vec<String> = rig.tags.iter().map(|tg| format!("{}@{}", tg.name, rig.bones.get(tg.bone).map_or("?", |b| b.name.as_str()))).collect();
        log::info!("gun99: t {t:.3} {name} base {:.3?} bones {v:?} tags {tg:?}", base.w_axis.truncate());
    } else {
        let v: Vec<String> = ["Pelvis", "Head", "R-Hand", "R-HandProp", "L-Hand", "L-HandProp", "R-Foot", "L-Foot"].iter().map(|n| format!("{n}={:.3?}", rig.find(n).and_then(w))).collect();
        log::info!("gun99: t {t:.3} {name} base {:.3?} {}", base.w_axis.truncate(), v.join(" "));
    }
}

#[cfg(test)]
mod mic98b_tests {

    /// gun99 evidence: retail movie textures (*.mov peg entries, e.g. fire_a.mov of muzz_handgun): which peg, size, frames, fps;
    /// frames of fire_a.mov / muzzle-like entries written as raw RGBA to _engine_scratch/s99/gun99/.
    #[test]
    #[ignore]
    fn gun99_mov() {
        use sr_formats::{sr2_peg, sr2_vpp::{find_sr2_install, Sr2Vpp}};
        let Some(dir) = find_sr2_install() else { println!("no SR2 install"); return };
        let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../_engine_scratch/s99/gun99");
        let _ = std::fs::create_dir_all(out);
        let pd = std::fs::read(dir.join("pegs.vpp_pc")).unwrap();
        let pegs = Sr2Vpp::parse(&pd).unwrap();
        let tex = Sr2Vpp::open(dir.join("textures.vpp_pc")).ok();
        let mut n = 0;
        for e in pegs.entries.iter().filter(|e| e.name.ends_with(".peg_pc")) {
            let Ok(h) = Sr2Vpp::read_from(&pd, e) else { continue };
            let Ok(p) = sr2_peg::parse(&h) else { continue };
            let stem = e.name.trim_end_matches(".peg_pc").to_ascii_lowercase();
            for b in &p.entries {
                let l = b.name.to_ascii_lowercase();
                let interesting = l.ends_with(".mov") || l.contains("muzz") || l.contains("fire_a") || l.contains("flare04") || l.contains("flash");
                if !interesting { continue; }
                n += 1;
                println!("gun99mov {stem}: {} {}x{} fmt {} flags {:#x} frames {} fps {} mips {} offs {}", b.name, b.width, b.height, b.format, b.flags, b.frames, b.fps, b.mips, b.frame_offsets.len());
                let dump = l == "fire_a.mov" || l.contains("muzz") || (l.ends_with(".mov") && (l.contains("fire") || l.contains("flash")));
                if !dump { continue; }
                let g = tex.as_ref().and_then(|t| t.find(&format!("{stem}.g_peg_pc")).and_then(|ge| t.read(ge).ok()));
                let Some(g) = g else { println!("gun99mov {stem}.g_peg_pc not in textures.vpp_pc"); continue };
                for f in 0..(b.frames.max(1) as usize).min(32) {
                    match sr2_peg::decode(&g, b, f, 0) {
                        Ok(im) => { let _ = std::fs::write(format!("{out}/{stem}__{}__f{f:02}_{}x{}.rgba", l.replace(['/', '\\', ':'], "_"), im.width, im.height), &im.rgba); }
                        Err(er) => { println!("gun99mov decode {} f{f}: {er}", b.name); break; }
                    }
                }
            }
        }
        println!("gun99mov {n} entries");
        if let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() {
            for m in ["muzz_handgun.effect_pc", "muzz_handgun.g_effect_pc", "muzz_handgun.peg_pc", "muzz_handgun.g_peg_pc", "cs_pistol.rig_pc"] {
                match inst.read(m) { Some(d) => { println!("gun99mov {m} {} bytes", d.len()); let _ = std::fs::write(format!("{out}/{m}"), &d); } None => println!("gun99mov {m} MISSING") }
            }
        }
    }
    /// gun99b evidence: TSSP02-02 CGUN1/CGUN2 (cs_pistol rig) bind + per-frame pistol_root height of every shot clip, raw root keys,
    /// and the same-shot COP1/COP2 foot heights (does the dropped gun land on the floor the cop stands on?).
    #[test]
    #[ignore]
    fn gun99b_clip() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let def = crate::sr2_cutscene::parse_def(&inst.read("TSSP02-02.xtbl").unwrap()).unwrap();
        let main = crate::sr2_peds::load_rig2().unwrap();
        for nm in ["CGUN1", "CGUN2", "COP1", "COP2"] {
            let Some(ci) = def.chars.iter().position(|c| c.name == nm) else { println!("gun99b no {nm}"); continue };
            let c = &def.chars[ci];
            let rf = inst.xtbl(&format!("{}_cha", c.mesh)).ok().and_then(|x| x.records().first().and_then(|r| r.str("Rig/Filename").map(|s| s.to_string()))).unwrap_or_default();
            let stem = crate::sr2_wear::stem(&rf).trim_end_matches(".rigx").to_string();
            let rig = if stem.is_empty() || stem.eq_ignore_ascii_case("sr2_main_rig") { main.clone() } else { sr_anim::sr2_anim::parse_sr2_rig(&inst.read(&format!("{stem}.rig_pc")).unwrap()).unwrap() };
            println!("gun99b char {nm} mesh {} rig {stem:?} bones {}", c.mesh, rig.bones.len());
            if nm.starts_with("CGUN") { for (i, b) in rig.bones.iter().enumerate() { println!("gun99b   bone {i} {} parent {:?} local {:?} invbind {:?}", b.name, b.parent, b.local_offset, b.inv_bind_translation); } }
            let mut t0 = 0.0f32;
            for (si, sh) in def.shots.iter().enumerate() {
                let a = &sh.actors[ci];
                let st = t0; t0 += sh.frames / crate::sr2_cutscene::FPS;
                if !a.present || a.hide { continue; }
                let Some(cl) = &a.clip else { continue };
                let Some(d) = inst.read(cl) else { println!("gun99b {cl} MISSING"); continue };
                let raw = match sr_anim::sr2_anim::Sr2Anim::parse(&d) { Ok(r) => r, Err(e) => { println!("gun99b {cl} parse {e}"); continue } };
                let k = sr_anim::sr2_pose::Sr2Clip::new(cl, &raw, &rig);
                println!("gun99b shot {} start {st:.2} {nm} clip {cl} pos {:?} start_frame {} dur {:.3} flags {:#x} ticks {}", si + 1, a.pos, a.start_frame, k.duration(), raw.flags, raw.ticks);
                let bi: Vec<usize> = if nm.starts_with("CGUN") { vec![0] } else { ["R-Foot", "L-Foot", "Pelvis", "R-HandProp"].iter().filter_map(|b| rig.find(b)).collect() };
                if nm.starts_with("CGUN") { for (b, t) in &raw.tracks { if *b == 0 { println!("gun99b   root keys pos {:?} times {:?}", t.positions, t.pos_times); } } }
                let n = (k.duration() * crate::sr2_cutscene::FPS).round() as usize;
                let mut line = String::new();
                for f in 0..=n { let g = k.sample(&rig, f as f32 / crate::sr2_cutscene::FPS); let v: Vec<String> = bi.iter().map(|&b| format!("{:.3}", g[b].w_axis.y)).collect(); line += &format!(" f{f}:{}", v.join("/")); }
                println!("gun99b   y{line}");
            }
        }
    }
    /// gun99b evidence: decode every frame of retail fire_a.mov (always_loaded_effects peg; muzz_handgun's flash bitmap) to
    /// _engine_scratch/s99/gun99b/fire_a_fNN_WxH.rgba.
    #[test]
    #[ignore]
    fn gun99b_fire() {
        use sr_formats::sr2_peg;
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../_engine_scratch/s99/gun99b");
        let _ = std::fs::create_dir_all(out);
        let (Some(h), Some(g)) = (inst.read("always_loaded_effects.peg_pc"), inst.read("always_loaded_effects.g_peg_pc")) else { println!("gun99b fire: always_loaded_effects peg/g_peg MISSING"); return };
        let p = sr2_peg::parse(&h).unwrap();
        for (t, st) in [("beretta.tga", "p_beretta"), ("cellphonemelo_d.tga", "cellphone_pc")] { match crate::sr2_assets::rgba(t, &[st]) { Some((w, h2, px)) => { let mut avg = [0u64; 4]; for c in px.chunks_exact(4) { for k in 0..4 { avg[k] += c[k] as u64; } } let n = (px.len() / 4).max(1) as u64; println!("gun99b tex {t} {w}x{h2} avg rgba {:?}", avg.map(|v| v / n)); let _ = std::fs::write(format!("{out}/{}_{w}x{h2}.rgba", t.replace('.', "_")), &px); } None => println!("gun99b tex {t} MISSING") } }
        for b in p.entries.iter().filter(|b| b.name.eq_ignore_ascii_case("fire_a.mov") || b.name.eq_ignore_ascii_case("exp_flare04.tga")) {
            println!("gun99b fire {} {}x{} fmt {} frames {} fps {}", b.name, b.width, b.height, b.format, b.frames, b.fps);
            for f in 0..(b.frames.max(1) as usize) {
                match sr2_peg::decode(&g, b, f, 0) {
                    Ok(im) => { let _ = std::fs::write(format!("{out}/{}_f{f:02}_{}x{}.rgba", b.name.replace('.', "_"), im.width, im.height), &im.rgba); }
                    Err(e) => { println!("gun99b fire decode f{f}: {e}"); break; }
                }
            }
        }
    }
    /// mic98c: per scene, shot start times + who holds which <Item> (to pick verification holds).
    #[test]
    #[ignore]
    fn mic98c_shots() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        for sc in ["TSSP02-01", "TSSP02-02", "BR07-01", "RO10-02", "TSSE04-01", "BR10-01", "RO11-01"] {
            let Some(x) = inst.read(&format!("{sc}.xtbl")) else { println!("mic98c {sc} MISSING"); continue };
            let Ok(d) = crate::sr2_cutscene::parse_def(&x) else { println!("mic98c {sc} parse fail"); continue };
            let mut t = 0.0f32;
            for (i, sh) in d.shots.iter().enumerate() {
                let it: Vec<String> = sh.actors.iter().enumerate().filter(|(_, a)| a.present && !a.hide && a.item96.is_some()).map(|(k, a)| format!("{}:{}", d.chars[k].name, a.item96.clone().unwrap_or_default())).collect();
                println!("mic98c {sc} shot {} start {t:.2} len {:.2} items {it:?}", i + 1, sh.frames / crate::sr2_cutscene::FPS);
                t += sh.frames / crate::sr2_cutscene::FPS;
            }
        }
    }
    /// mic98c evidence: dump retail items_3d.xtbl + cutscene xtbls (attach fields for held items?) to _engine_scratch/s98/mic98/.
    #[test]
    #[ignore]
    fn mic98c_dump() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../_engine_scratch/s98/mic98");
        let _ = std::fs::create_dir_all(out);
        for n in ["items_3d.xtbl", "cutscenes.xtbl", "cutscene.xtbl", "weapons.xtbl", "tssp02-01.xtbl", "tssp02_01.xtbl"] {
            match inst.read(n) { Some(d) => { println!("mic98c {n} {} bytes", d.len()); let _ = std::fs::write(format!("{out}/{n}"), &d); } None => println!("mic98c {n} MISSING") }
        }
    }
    /// mic98b evidence: which hand bones the TSSP02-01 Jane clips key (rotation / position counts, first position offsets).
    #[test]
    #[ignore]
    fn mic98b_clip() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let rig = crate::sr2_peds::load_rig2().unwrap();
        for cl in ["tssp02_01_JANE_3.anim_pc", "tssp02_01_JANE_5.anim_pc", "tssp02_01_JANE_11.anim_pc"] {
            let Some(d) = inst.read(cl) else { println!("mic98b {cl} MISSING"); continue };
            let a = match sr_anim::sr2_anim::Sr2Anim::parse(&d) { Ok(a) => a, Err(e) => { println!("mic98b {cl} parse {e}"); continue } };
            println!("mic98b {cl} flags {:#x} ticks {} records {} tracks {} footer {:?}", a.flags, a.ticks, a.record_count, a.tracks.len(), a.footer_track.as_ref().map(|f| (f.rotations.len(), f.positions.len())));
            let keyed: Vec<String> = a.tracks.iter().map(|(b, t)| format!("{}:{}r{}p{}s", rig.bones.get(*b).map_or("?", |x| x.name.as_str()), t.rotations.len(), t.positions.len(), t.scale_raw.len())).collect();
            println!("mic98b {cl} keyed {keyed:?}");
            for (b, t) in &a.tracks {
                let n = rig.bones.get(*b).map_or("?", |x| x.name.as_str());
                if n.contains("Hand") || n.contains("Fore") || n.contains("Clav") { println!("mic98b {cl} {n}: pos {:?} first rot {:?}", t.positions.iter().take(4).collect::<Vec<_>>(), t.rotations.first()); }
            }
        }
    }
}
