//! cine119: s119 cutscene fixes (SR1_ISSUES #39 #50 #51 #40 #42 #41). Switches STILWATER_<TAG>119, default ON, =0 old.

use glam::Vec3;

fn sw(name: &str) -> bool { std::env::var(name).map_or(true, |v| v.trim() != "0") }

/// #39 grip119: watchcase held by its edge (see runtime.rs cs_hand_transform). STILWATER_GRIP119=0 = old (hand115 lift).
pub fn grip_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| sw("STILWATER_GRIP119"))
}
/// grip119 case offset in the case's own frame (GUESSED from test cine119_grip_geo geometry).
pub fn grip_off() -> Vec3 {
    static V: std::sync::OnceLock<Vec3> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_GRIP119_OFF").ok().and_then(|v| {
        let f: Vec<f32> = v.split_whitespace().filter_map(|x| x.parse().ok()).collect();
        (f.len() == 3).then(|| Vec3::new(f[0], f[1], f[2]))
    }).unwrap_or(Vec3::new(-0.115, 0.035, 0.0)))
}

/// #50 evidence (env STILWATER_CINE119_FEETLOG=1 only): once per cutscene second, every posed actor's root (= sole
/// level, clips keep soles at 0 +-3 cm) vs the collision ground under it.
pub fn feet_log(c: &super::Cutscene, ground: impl Fn(Vec3) -> Option<f32>) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    static LAST: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
    if !*ON.get_or_init(|| std::env::var("STILWATER_CINE119_FEETLOG").is_ok()) { return; }
    let s = c.t.floor() as i32;
    if LAST.swap(s, std::sync::atomic::Ordering::Relaxed) == s { return; }
    let v: Vec<String> = c.actor_positions().into_iter().map(|(n, p)| {
        let g = ground(p);
        let low = c.actor_bones_world(&n).and_then(|b| b.iter().filter(|(bn, _)| bn.contains("Toe") || bn.contains("Foot")).map(|x| x.1.y).reduce(f32::min));
        format!("{n} y {:.3} ground {} lowfoot {}", p.y, g.map_or("-".into(), |g| format!("{g:.3} d {:+.3}", p.y - g)), low.map_or("-".into(), |l| format!("{l:.3}")))
    }).collect();
    log::info!("cine119 feet: {} t {:.1}: {}", c.name, c.t, v.join(" | "));
}

/// #42 luadup119: duplicate Lua function names -> the last definition (Lua semantics). STILWATER_LUADUP119=0 = old (first).
pub fn luadup_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| sw("STILWATER_LUADUP119"))
}

/// #50 feet119: cutscene humans below the collision ground are lifted onto it (runtime.rs Cutscene::ground119).
pub fn feet_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| sw("STILWATER_FEET119"))
}
/// cine120 #71/#78 feet120: the feet119 lift is measured from the soles once per authored segment and kept (no per-frame
/// re-snap). STILWATER_FEET120=0 = feet119 per-frame root snap.
pub fn feet120_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| sw("STILWATER_FEET120"))
}
/// cine120 evidence (env STILWATER_CINE120_POPLOG=1 only): logs every frame where an actor's feet lift changes by > 1 cm
/// (= a visible height pop) and a per-scene total at each whole second.
pub fn pop_log(scene: &str, ai: usize, actor: &str, t: f32, lift: f32) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    static M: std::sync::Mutex<(Vec<f32>, usize)> = std::sync::Mutex::new((Vec::new(), 0));
    if !*ON.get_or_init(|| std::env::var("STILWATER_CINE120_POPLOG").is_ok()) { return; }
    let Ok(mut m) = M.lock() else { return };
    if m.0.len() <= ai { m.0.resize(ai + 1, f32::NAN); }
    let prev = m.0[ai];
    m.0[ai] = lift;
    if !prev.is_nan() && (lift - prev).abs() > 0.01 {
        m.1 += 1;
        log::info!("cine120 pop: {scene} t {t:.3} {actor} lift {prev:.3} -> {lift:.3} (pops so far {})", m.1);
    }
}
/// cine120 #73 charlit120: items held by cutscene actors take the character lighting (SR1 Char_Ambient) like the hand
/// holding them, not the flat world ambient (sr_render::charlit_paint120). STILWATER_CHARLIT120=0 = old.
pub fn charlit120_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| sw("STILWATER_CHARLIT120"))
}
/// feet119: largest lift (GUESSED: 0.15 m covers the measured 0.084 / 0.14 m; a step or kerb is higher).
pub const FEET_MAX_M: f32 = 0.15;

/// #51 edge119: actors whose floor-level toe hangs over a step edge are moved back (runtime.rs Cutscene::ground119).
/// DEFAULT OFF (s119 wrap-up, not verified: job scene12 12206 log also shifts yard actors 0.15-0.28 m and the shift
/// grows during a shot). STILWATER_EDGE119=1 to try.
pub fn edge_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_EDGE119").is_ok_and(|v| v.trim() == "1"))
}
/// edge119: the largest shift seen for (scene, actor, shot) so far (kept for the rest of the shot); logs new maxima.
pub fn edge_keep(scene: &str, actor: &str, shot: usize, v: Vec3) -> Vec3 {
    static M: std::sync::Mutex<Vec<(String, usize, Vec3)>> = std::sync::Mutex::new(Vec::new());
    let Ok(mut m) = M.lock() else { return v };
    let k = format!("{scene}/{actor}");
    match m.iter_mut().find(|(n, s, _)| *n == k && *s == shot) {
        Some((_, _, cur)) => {
            if v.length() > cur.length() + 0.005 { *cur = v; log::info!("edge119: {k} shot {} shift {:.3?}", shot + 1, v); }
            *cur
        }
        None => {
            if m.len() > 4000 { m.clear(); }
            m.push((k.clone(), shot, v));
            if v != Vec3::ZERO { log::info!("edge119: {k} shot {} shift {:.3?}", shot + 1, v); }
            v
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::{Quat, Vec3};
    fn packs() -> Option<std::sync::Arc<sr_formats::vpp::PackSet>> {
        let dir = std::env::var("SR1_PACKFILES").ok()?;
        Some(std::sync::Arc::new(sr_formats::vpp::PackSet::open_dir(std::path::Path::new(&dir)).ok()?))
    }
    /// #39 evidence: CS_hustler rig bones, which bones his clips animate, finger local rotations over time; watchcase xtbl entry.
    #[test]
    fn cine119_grip() {
        let Some(packs) = packs() else { eprintln!("cine119: SR1_PACKFILES unset"); return };
        let d = crate::cutscene::def::load(&packs, "tss_intro").expect("def");
        let assets = sr_character::Assets::from_packset(packs.clone());
        for a in d.actors.iter().filter(|a| a.name.to_ascii_lowercase().contains("hustler")) {
            eprintln!("cine119 actor {} preset {} items {:?} shots {:?}", a.name, a.preset, a.items, a.shots);
            let Ok(ch) = sr_character::Character::assemble(&assets, &a.preset) else { eprintln!("cine119 no char"); continue };
            for (i, b) in ch.rig.bones.iter().enumerate() {
                eprintln!("cine119 bone {i} {} parent {:?} off {:.3?}", b.name, b.parent.map(|p| ch.rig.bones[p].name.clone()), b.local_offset);
            }
            for c in a.clips() {
                let Ok(anim) = assets.anim(c) else { continue };
                let tracked: Vec<String> = ch.rig.bones.iter().enumerate().filter(|(i, _)| anim.tracks.get(*i).is_some_and(|t| t.is_some())).map(|(i, b)| format!("{i}:{}", b.name)).collect();
                eprintln!("cine119 clip {c} dur {:.2} tracked {}: {:?}", anim.duration(), tracked.len(), tracked);
                for t in [0.0f32, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0] {
                    if t > anim.duration() { break; }
                    let l = anim.sample_local_trs(&ch.rig, t);
                    let s: Vec<String> = ch.rig.bones.iter().enumerate().filter(|(_, b)| { let n = b.name.to_ascii_lowercase(); n.contains("finger") || n.contains("hand") || n.contains("thumb") })
                        .map(|(i, b)| { let (ax, ang) = l[i].0.to_axis_angle(); format!("{} {:.0}deg@{:.2?}", b.name, ang.to_degrees(), ax) }).collect();
                    eprintln!("cine119 t {t:.1} {c}: {}", s.join(" | "));
                }
            }
        }
        if let Ok(b) = packs.read("weapons.xtbl") {
            let s = String::from_utf8_lossy(&b);
            if let Some(i) = s.to_ascii_lowercase().find("<name>watchcase") {
                let a = s[..i].rfind("<Weapon>").or_else(|| s[..i].rfind("<weapon>")).unwrap_or(i.saturating_sub(200));
                eprintln!("cine119 xtbl watchcase:\n{}", &s[a..(i + 3000).min(s.len())]);
            }
        }
        let _ = (Quat::IDENTITY, Vec3::ZERO);
    }

    /// #39 geometry: at t 4..8 the hustler's left finger joints expressed in the watchcase's local frame (hv6, no hand115 lift),
    /// plus the case mesh profile (x/z extents per y slab).
    #[test]
    fn cine119_grip_geo() {
        let Some(packs) = packs() else { return };
        let d = crate::cutscene::def::load(&packs, "tss_intro").expect("def");
        let assets = sr_character::Assets::from_packset(packs.clone());
        let Some(a) = d.actors.iter().find(|a| a.name.eq_ignore_ascii_case("CS_hustler")) else { return };
        let Ok(ch) = sr_character::Character::assemble(&assets, &a.preset) else { return };
        let Ok(anim) = assets.anim("tss_intro_hustler_1") else { return };
        let b = assets.read("watchcase.smesh_xbox2").expect("case");
        let mesh = crate::combat::WeaponMesh::parse("watchcase.smesh_xbox2", &b).expect("mesh");
        let mut slabs: std::collections::BTreeMap<i32, (Vec3, Vec3, usize)> = Default::default();
        for v in &mesh.vertices {
            let p = Vec3::from(v.pos);
            let e = slabs.entry((p.y / 0.02).floor() as i32).or_insert((Vec3::splat(9.0), Vec3::splat(-9.0), 0));
            e.0 = e.0.min(p); e.1 = e.1.max(p); e.2 += 1;
        }
        for (k, (lo, hi, n)) in &slabs { eprintln!("cine119 case slab y {:.2}: n {n} x {:.3}..{:.3} z {:.3}..{:.3}", *k as f32 * 0.02, lo.x, hi.x, lo.z, hi.z); }
        let mirror = glam::Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
        let names = ["L-Hand", "L-HandProp", "L-Finger1", "L-Finger11", "L-Finger2", "L-Finger21", "L-Thumb1", "L-Thumb11"];
        for t in [4.0f32, 5.0, 6.0, 8.0, 10.0] {
            let g = anim.sample(&ch.rig, t);
            let Some(m) = crate::cutscene::runtime::cs_hand_transform(&ch, &g, glam::Mat4::IDENTITY, crate::combat::Hand::Left, "wcase") else { continue };
            let inv = m.inverse();
            let mut s = Vec::new();
            for n in names {
                let Some(i) = ch.rig.find(n) else { continue };
                let p = inv.transform_point3(mirror.transform_point3(g[i].w_axis.truncate()));
                s.push(format!("{n} {:.3?}", p));
                if n.ends_with("11") || n.ends_with("21") {
                    let off = ch.rig.bones[i].local_offset * 0.9;
                    let tip = inv.transform_point3(mirror.transform_point3(g[i].transform_point3(off)));
                    s.push(format!("{n}tip {:.3?}", tip));
                }
            }
            let up = inv.transform_vector3(Vec3::Y);
            eprintln!("cine119 geo t {t}: rig-up in case {:.2?} | {}", up, s.join(" | "));
        }
    }

    /// #50 evidence: per tss01 actor, the clip's sole height in rig space (min of toe y and foot y - bind foot height)
    /// over the clip, plus the authored slate y. Negative sole = feet pushed into the ground by the clip pose.
    #[test]
    fn cine119_feet() {
        let Some(packs) = packs() else { return };
        let assets = sr_character::Assets::from_packset(packs.clone());
        let scenes: Vec<String> = std::env::var("CINE119_SCENES").map(|v| v.split(',').map(str::to_owned).collect()).unwrap_or_else(|_| vec!["tss01_scene01".into(), "tss01_scene02".into(), "tss01_scene03".into(), "tss_intro".into()]);
        for sc in &scenes {
            let Ok(d) = crate::cutscene::def::load(&packs, sc) else { eprintln!("cine119 feet: no {sc}"); continue };
            for a in &d.actors {
                if a.rigid_prop { continue; }
                let preset = if a.is_player() { "pc_body".to_owned() } else { a.preset.clone() };
                let ch = match sr_character::Character::assemble(&assets, &preset) { Ok(c) => c, Err(e) => { eprintln!("cine119 feet {sc} {} {preset}: {e}", a.name); continue } };
                let ids: Vec<usize> = ["L-Foot", "R-Foot", "L-Toe0", "R-Toe0"].iter().filter_map(|n| ch.rig.find(n)).collect();
                if ids.len() < 4 { continue; }
                let bind = sr_anim::to_global(&ch.rig, &ch.rig.bones.iter().map(|b| glam::Mat4::from_translation(b.local_offset)).collect::<Vec<_>>());
                let fh = bind[ids[0]].w_axis.y; let th = bind[ids[2]].w_axis.y;
                let ys: Vec<String> = a.shots.iter().filter_map(|(s, p, _)| p.map(|p| format!("s{s}:{:.3}", p.y))).collect();
                eprintln!("cine119 feet {sc} {} preset {preset}: root bind {:.3} foot bind y {fh:.3} toe bind y {th:.3} slate ys {:?}", a.name, ch.rig.bones[0].local_offset.y, ys);
                for c in a.clips() {
                    let Ok(anim) = assets.anim(c) else { continue };
                    let mut v = Vec::new();
                    let n = (anim.duration() / 0.25).ceil() as usize + 1;
                    for k in 0..n {
                        let t = (k as f32 * 0.25).min(anim.duration());
                        let g = anim.sample(&ch.rig, t);
                        let lf = (g[ids[0]].w_axis.y - fh).min(g[ids[2]].w_axis.y - th);
                        let rf = (g[ids[1]].w_axis.y - fh).min(g[ids[3]].w_axis.y - th);
                        v.push(lf.min(rf));
                    }
                    let mut sorted = v.clone(); sorted.sort_by(f32::total_cmp);
                    let med = sorted[sorted.len() / 2];
                    eprintln!("cine119 feet {sc} {} {c}: dur {:.1} sole min {:.3} median {med:.3} max {:.3} rootmot {:.3?}", a.name, anim.duration(), sorted[0], sorted[sorted.len() - 1], anim.root_motion_translation);
                }
            }
        }
    }

    /// #42 evidence: tss_intro per actor clip timeline: clip start (shot start), duration, end vs the next clip / shot;
    /// holds (clip ended, actor frozen on its last frame) longer than 0.1 s are listed. Plus camera shot starts.
    #[test]
    fn cine119_gaps() {
        let Some(packs) = packs() else { return };
        let assets = sr_character::Assets::from_packset(packs.clone());
        let sc = std::env::var("CINE119_SCENE").unwrap_or_else(|_| "tss_intro".into());
        let d = crate::cutscene::def::load(&packs, &sc).expect("def");
        let starts: Vec<f32> = d.camera.shots.iter().map(|s| s.start).collect();
        eprintln!("cine119 gaps {sc}: dur {:.2} shot starts {:?}", d.duration(), starts.iter().map(|t| format!("{t:.2}")).collect::<Vec<_>>());
        for a in &d.actors {
            eprintln!("cine119 gaps actor {} preset {} rigid {} items {:?} pos0 {:?}", a.name, a.preset, a.rigid_prop, a.items, a.shots.iter().find_map(|x| x.1));
            let mut cl: Vec<(f32, usize, String)> = a.shots.iter().filter_map(|(s, _, c)| Some((*starts.get(*s)?, *s, c.clone()?))).collect();
            cl.sort_by(|x, y| x.0.total_cmp(&y.0));
            cl.dedup_by(|x, y| x.1 == y.1 && x.2 == y.2);
            for (k, (t0, s, c)) in cl.iter().enumerate() {
                let dur = assets.anim(c).map(|a| a.duration()).unwrap_or(-1.0);
                let next = cl.get(k + 1).map(|x| x.0).unwrap_or(d.duration());
                let hold = next - (t0 + dur);
                eprintln!("cine119 gaps {} shot {} {c}: {t0:.2}..{:.2} (dur {dur:.2}) next {next:.2} {}", a.name, s + 1, t0 + dur, if hold > 0.1 { format!("HOLD {hold:.2}") } else { String::new() });
            }
            if !a.visible.is_empty() || !a.visible_late.is_empty() { eprintln!("cine119 gaps {} visible {:?} late {:?}", a.name, a.visible, a.visible_late); }
        }
    }

    /// #40 evidence: per armed tss_intro actor clip, hand-prop bone angular speed per 1/30 s frame (rig space) - recoil
    /// kicks show as short spikes. CINE119_ACTORS=CS_lcc,... (default the car gunmen), prints spikes > 150 deg/s.
    #[test]
    fn cine119_recoil() {
        let Some(packs) = packs() else { return };
        let assets = sr_character::Assets::from_packset(packs.clone());
        let d = crate::cutscene::def::load(&packs, "tss_intro").expect("def");
        let starts: Vec<f32> = d.camera.shots.iter().map(|s| s.start).collect();
        let want: Vec<String> = std::env::var("CINE119_ACTORS").map(|v| v.split(',').map(str::to_owned).collect()).unwrap_or_else(|_| vec!["CS_lca".into(), "CS_lcb".into(), "CS_lcc".into(), "CS_car".into()]);
        for a in d.actors.iter().filter(|a| want.iter().any(|w| w.eq_ignore_ascii_case(&a.name))) {
            let Ok(ch) = sr_character::Character::assemble(&assets, &a.preset) else { continue };
            let bones: Vec<(String, usize)> = ["L-HandProp", "R-HandProp", "L-Hand", "R-Hand"].iter().filter_map(|n| Some((n.to_string(), ch.rig.find(n)?))).collect();
            let mut cl: Vec<(f32, usize, String)> = a.shots.iter().filter_map(|(s, _, c)| Some((*starts.get(*s)?, *s, c.clone()?))).collect();
            cl.dedup_by(|x, y| x.1 == y.1 && x.2 == y.2);
            for (t0, s, c) in cl {
                let Ok(anim) = assets.anim(&c) else { continue };
                let n = (anim.duration() * 30.0) as usize;
                let mut prev: Option<Vec<glam::Mat4>> = None;
                let mut lines = Vec::new();
                for k in 0..=n {
                    let t = k as f32 / 30.0;
                    let g = anim.sample(&ch.rig, t);
                    if let Some(p) = &prev {
                        for (bn, bi) in &bones {
                            let qa = glam::Quat::from_mat4(&p[*bi]); let qb = glam::Quat::from_mat4(&g[*bi]);
                            let ang = qa.angle_between(qb).to_degrees() * 30.0;
                            let lin = (g[*bi].w_axis - p[*bi].w_axis).truncate().length() * 30.0;
                            if ang > 150.0 || lin > 2.5 { lines.push(format!("{:.3} {bn} {ang:.0}deg/s {lin:.2}m/s", t0 + t)); }
                        }
                    }
                    prev = Some(g);
                }
                eprintln!("cine119 recoil {} shot {} {c} {t0:.2}..{:.2}: {}", a.name, s + 1, t0 + anim.duration(), lines.join(" | "));
            }
        }
    }
}
