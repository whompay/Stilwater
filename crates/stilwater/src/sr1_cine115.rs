//! cine115 (s115, USER SR1 playtest #13): Quit Game during / right after the opening cutscene (tss_intro) -> main menu
//! -> New Game: the creator showed NO player body and a rolled (tilted) camera.
//! Cause: ToMainMenu never dropped the running cutscene. A cutscene that is not finished replaces the instance list
//! (app.rs: "the cutscene's actors replace the player body"), keeps its camera roll (sr_render::set_view_up, cleared only
//! when a cutscene finishes), its far clip, tree hiding (CS_HIDE107) and the return-camera / intro hand-off latches.
//! Retail: quitting to the main menu ends the cutscene (a new game starts clean).
//! Fix: drop the cutscene and every cutscene latch on ToMainMenu and again when the creator opens.
//! STILWATER_CSQUIT115=0 = old behaviour.

use super::Running;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CSQUIT115").as_deref() != Ok("0"))
}

impl Running {
    /// Drop any running / preloaded cutscene and its state (audio stops on drop: CsAudio::drop).
    pub(super) fn cine115_drop_cutscene(&mut self, why: &str) {
        if !on() { return; }
        let name = self.cutscene.as_ref().map(|c| (c.name.clone(), c.t, c.finished()));
        if let Some(c) = self.cutscene.as_mut() { c.skip(); } // stops the soundtrack now
        self.cutscene = None;
        self.cs_prefetch = None;
        self.cs_started = None;
        self.cs_skip_down = false;
        self.cs_return_camera = None;
        self.intro_handoff = false;
        self.intro_post_fade_delay = None;
        sr_render::set_view_up(None); // cutscene camera roll
        crate::world::CS_HIDE107.store(false, std::sync::atomic::Ordering::Relaxed);
        self.camera.fov_y_deg = sr_render::FlyCamera::default().fov_y_deg;
        if let Some((n, t, fin)) = name {
            log::info!("csquit115: {why}: cutscene {n} dropped at {t:.1} s (finished {fin}), roll/fov/latches reset");
        }
    }
}

/// QA (#13 repro): STILWATER_CSQUIT115_QA=<cutscene s> with `--no-menu --cutscene tss_intro`: once the cutscene clock
/// passes that time -> Quit to main menu (menu_action ToMainMenu), 2 s later -> New Game creator (OpenCreator), shots
/// out/<STILWATER_CSQUIT115_TAG>_a.png (+6 s) and _b.png (+10 s), then the run ends. Real menu_action paths.
pub(crate) fn qa_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("STILWATER_CSQUIT115_QA").is_some() || pano116_on()) // creator116: + PANO116
}

/// creator116 (#16 C1 street search): one run, many shots. STILWATER_PANO116="x,y,z;x,y,z" (engine eye positions),
/// STILWATER_PANO116_YAWS="0,90,180,270" (deg), STILWATER_PANO116_PITCH (deg, 0), STILWATER_PANO116_TAG (out/<tag>_<i>_y<yaw>.png).
/// Use with `--no-menu --pos <first> --look <yaw> 0` (fly camera). 10 s streaming per position, 1.5 s per yaw.
pub(crate) fn pano116_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(pano116_on_raw146); } pano116_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn pano116_on_raw146() -> bool {
    std::env::var("STILWATER_PANO116").is_ok_and(|v| !v.trim().is_empty())
}

#[derive(Default)]
struct Pano116 { i: usize, j: usize, t: f32, shot: bool }

thread_local! { static PANO: std::cell::RefCell<Pano116> = std::cell::RefCell::new(Pano116::default()); }

impl Running {
    fn pano116(&mut self, dt: f32) {
        let pos: Vec<glam::Vec3> = std::env::var("STILWATER_PANO116").unwrap_or_default().split(';')
            .filter_map(|p| { let v: Vec<f32> = p.split(',').filter_map(|x| x.trim().parse().ok()).collect(); (v.len() == 3).then(|| glam::Vec3::new(v[0], v[1], v[2])) }).collect();
        let yaws: Vec<f32> = std::env::var("STILWATER_PANO116_YAWS").unwrap_or_else(|_| "0,90,180,270".into()).split(',').filter_map(|x| x.trim().parse().ok()).collect();
        let pitch: f32 = std::env::var("STILWATER_PANO116_PITCH").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0.0);
        let tag = std::env::var("STILWATER_PANO116_TAG").unwrap_or_else(|_| "s116/creator116/pa".into());
        let (i, j, t, shot) = PANO.with(|q| { let mut q = q.borrow_mut(); q.t += dt.max(0.0); (q.i, q.j, q.t, q.shot) });
        if i >= pos.len() || yaws.is_empty() {
            if t > 2.0 { log::info!("pano116: done"); self.flow_done = true; }
            return;
        }
        self.camera.pos = pos[i];
        self.camera.yaw_deg = yaws[j.min(yaws.len() - 1)];
        self.camera.pitch_deg = pitch;
        let wait = if j == 0 { 10.0 } else { 1.5 };
        if !shot && t > wait {
            self.melee_cap = Some(format!("{tag}_{i}_y{}", yaws[j] as i32));
            log::info!("pano116: shot {tag}_{i}_y{} at {:?}", yaws[j] as i32, pos[i]);
            PANO.with(|q| q.borrow_mut().shot = true);
        } else if shot && t > wait + 0.5 {
            PANO.with(|q| { let mut q = q.borrow_mut(); q.shot = false; q.t = 0.0; q.j += 1; if q.j >= yaws.len() { q.j = 0; q.i += 1; } });
        }
    }
}

#[derive(Default)]
pub(crate) struct Qa115 { stage: u8, t: f32 }

thread_local! { static QA: std::cell::RefCell<Qa115> = std::cell::RefCell::new(Qa115::default()); }

impl Running {
    pub(super) fn cine115_qa(&mut self, dt: f32) {
        if !qa_on() { return; }
        if pano116_on() { self.pano116(dt); return; } // creator116
        let at: f32 = std::env::var("STILWATER_CSQUIT115_QA").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(20.0);
        let tag = std::env::var("STILWATER_CSQUIT115_TAG").unwrap_or_else(|_| "s115/cine115/q13".into());
        let (stage, t) = QA.with(|q| { let mut q = q.borrow_mut(); q.t += dt.max(0.0); (q.stage, q.t) });
        let next = |n: u8| QA.with(|q| { let mut q = q.borrow_mut(); q.stage = n; q.t = 0.0; });
        match stage {
            0 => {
                if self.cutscene.as_ref().is_some_and(|c| !c.loading() && c.t >= at) || t > 240.0 {
                    log::info!("csquit115 QA: cutscene t {:?} -> ToMainMenu", self.cutscene.as_ref().map(|c| c.t));
                    let packs = self.cs_packs.clone();
                    self.frontend.in_game = false; self.frontend.go(crate::frontend::Screen::Main); // as dialog_yes(QuitToMain)
                    self.menu_action(crate::frontend::Action::ToMainMenu, packs.as_deref());
                    next(1);
                }
            }
            1 if t > 2.0 => {
                log::info!("csquit115 QA: -> OpenCreator (cutscene {:?})", self.cutscene.as_ref().map(|c| (c.name.clone(), c.finished())));
                let packs = self.cs_packs.clone();
                self.menu_action(crate::frontend::Action::OpenCreator, packs.as_deref());
                next(2);
            }
            2 if t > 6.0 => { self.melee_cap = Some(format!("{tag}_a")); log::info!("csquit115 QA: shot a, body visible {}, cutscene {}", self.entities.player_global().is_some(), self.cutscene.is_some()); next(3); }
            3 if t > 4.0 => { self.melee_cap = Some(format!("{tag}_b")); next(4); }
            4 if t > 2.0 => { log::info!("csquit115 QA: done"); self.flow_done = true; next(5); }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    /// cine115 #15: list the retail SR1 UI cues (SYS_* / completion / success) in the foley banks.

    /// cine115 #17: church office flicker. Coplanar overlapping triangles from DIFFERENT meshes (or chunks) inside the
    /// church interior bounds, after the same extraction the renderer does (doors / props / int54). Prints the top pairs.
    #[test]
    fn cine115_coplanar() {
        use std::collections::HashMap;
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { eprintln!("cine115: SR1_PACKFILES unset"); return };
        let assets = crate::assets::Assets::open(Some(std::path::Path::new(&dir)), &[], false).expect("assets");
        let names: Vec<String> = std::env::var("CINE115_CHUNKS").unwrap_or_else(|_| "sr_chunk02_church,sr_chunk02,sr_chunk02_al".into()).split(',').map(|s| s.to_owned()).collect();
        // (source label, tri vertices, texture name)
        let mut tris: Vec<(String, [glam::Vec3; 3], String)> = Vec::new();
        let mut bmin = glam::Vec3::splat(f32::MAX); let mut bmax = glam::Vec3::splat(f32::MIN);
        for (ci, n) in names.iter().enumerate() {
            let file = format!("{n}.bbchunk_xbox2");
            let Ok(d) = assets.read(&file) else { eprintln!("cine115: {file} unreadable"); continue };
            let mut c = sr_chunk::parse(&d).expect("chunk");
            crate::doors::extract(&mut c, &file);
            crate::props_dyn::extract(&mut c, &file);
            crate::int54::extract(&mut c, &file);
            if ci == 0 { bmin = glam::Vec3::from(c.bounds_min) - 1.0; bmax = glam::Vec3::from(c.bounds_max) + 1.0;
                if let Ok(r) = std::env::var("CINE115_BOX") { let v: Vec<f32> = r.split(',').filter_map(|x| x.trim().parse().ok()).collect(); if v.len() == 6 { bmin = glam::Vec3::new(v[0], v[1], v[2]); bmax = glam::Vec3::new(v[3], v[4], v[5]); } } eprintln!("cine115: {n} bounds {bmin:?}..{bmax:?}, {} meshes", c.meshes.len()); }
            if ci == 0 { for o in c.objects.iter().filter(|o| { let l = o.name.to_ascii_lowercase(); ["desk", "table", "julius", "chair", "lamp", "office", "laptop", "pillar"].iter().any(|k| l.contains(k)) }) { eprintln!("cine115 obj: {} inst {:?} bounds {:?}..{:?}", o.name, o.instance, o.bounds_min, o.bounds_max); } }
            let mut kept = 0usize;
            for (mi, m) in c.meshes.iter().enumerate() {
                if m.bounds_max[0] < bmin.x || m.bounds_min[0] > bmax.x || m.bounds_max[2] < bmin.z || m.bounds_min[2] > bmax.z { continue; }
                for sm in m.submeshes.iter().filter(|s| s.flags & (sr_chunk::SUBMESH_POSITION_ONLY | sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_HELPER) == 0) {
                    let tex = sm.texture.and_then(|i| c.texture_name(i)).unwrap_or("-").to_owned();
                    let a = sm.first_index as usize; let b = (a + sm.index_count as usize).min(m.indices.len());
                    for k in (a..b).step_by(3) {
                        if k + 2 >= b { break; }
                        let v = [0, 1, 2].map(|j| glam::Vec3::from(m.positions[m.indices[k + j] as usize]));
                        let cc = (v[0] + v[1] + v[2]) / 3.0;
                        if cc.cmplt(bmin).any() || cc.cmpgt(bmax).any() { continue; }
                        let iflags = c.instances.get(m.instance).map_or(0, |i| i.flags);
                        let oname = c.objects.iter().find(|o| o.instance == Some(m.instance)).map_or("-", |o| o.name.as_str());
                        tris.push((format!("{n}#{mi}/inst{}/if{:x}/{oname}/f{:x}", m.instance, iflags, sm.flags), v, tex.clone()));
                        kept += 1;
                    }
                }
            }
            eprintln!("cine115: {n}: {kept} triangles inside the church bounds");
        }
        // bucket by quantised plane
        let mut buckets: HashMap<(i32, i32, i32, i32), Vec<usize>> = HashMap::new();
        for (i, (_, v, _)) in tris.iter().enumerate() {
            let nrm = (v[1] - v[0]).cross(v[2] - v[0]);
            if nrm.length() < 1e-6 { continue; }
            let nrm = nrm.normalize();
            let d = nrm.dot(v[0]);
            buckets.entry(((nrm.x * 20.0).round() as i32, (nrm.y * 20.0).round() as i32, (nrm.z * 20.0).round() as i32, (d * 20.0).round() as i32)).or_default().push(i);
        }
        let mut agg: HashMap<(String, String, String, String), (f32, glam::Vec3, usize, f32)> = HashMap::new();
        for (_, idx) in buckets.iter().filter(|(_, v)| v.len() > 1) {
            for (ii, &i) in idx.iter().enumerate() {
                for &j in &idx[ii + 1..] {
                    let (sa, va, ta) = &tris[i]; let (sb, vb, tb) = &tris[j];
                    if sa == sb { continue; }
                    let na = (va[1] - va[0]).cross(va[2] - va[0]).normalize();
                    let nb = (vb[1] - vb[0]).cross(vb[2] - vb[0]).normalize();
                    if na.dot(nb) < 0.995 { continue; }
                    let dd = (na.dot(vb[0]) - na.dot(va[0])).abs();
                    if dd > 0.02 { continue; }
                    // overlap of the 2D boxes in the plane's dominant projection
                    let ax = na.abs(); let drop = if ax.x >= ax.y && ax.x >= ax.z { 0 } else if ax.y >= ax.z { 1 } else { 2 };
                    let p2 = |p: glam::Vec3| match drop { 0 => glam::Vec2::new(p.y, p.z), 1 => glam::Vec2::new(p.x, p.z), _ => glam::Vec2::new(p.x, p.y) };
                    let (amin, amax) = (p2(va[0]).min(p2(va[1])).min(p2(va[2])), p2(va[0]).max(p2(va[1])).max(p2(va[2])));
                    let (bmn, bmx) = (p2(vb[0]).min(p2(vb[1])).min(p2(vb[2])), p2(vb[0]).max(p2(vb[1])).max(p2(vb[2])));
                    let o = (amax.min(bmx) - amin.max(bmn)).max(glam::Vec2::ZERO);
                    let area = o.x * o.y;
                    if area < 0.002 { continue; }
                    let key = if sa < sb { (sa.clone(), ta.clone(), sb.clone(), tb.clone()) } else { (sb.clone(), tb.clone(), sa.clone(), ta.clone()) };
                    let e = agg.entry(key).or_insert((0.0, glam::Vec3::ZERO, 0, 0.0f32));
                    e.0 += area; e.1 += (va[0] + va[1] + va[2]) / 3.0; e.2 += 1; e.3 = e.3.max(dd);
                }
            }
        }
        let mut v: Vec<_> = agg.into_iter().collect();
        v.sort_by(|a, b| b.1.0.partial_cmp(&a.1.0).unwrap());
        eprintln!("cine115: {} coplanar source pairs", v.len());
        for ((sa, ta, sb, tb), (area, c, n, dmax)) in v.iter().take(std::env::var("CINE115_TOP").ok().and_then(|x| x.parse().ok()).unwrap_or(80)) {
            let c = *c / *n as f32;
            eprintln!("cine115 pair: dmax {:.4} area {area:.2} m2 tris {n} at ({:.1},{:.1},{:.1}): {sa} [{ta}]  vs  {sb} [{tb}]", dmax, c.x, c.y, c.z);
        }
    }

    /// cine115 #16: where the tss_intro set is (engine space): player spots + camera at a few times.
    #[test]
    fn cine115_slate() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { eprintln!("cine115: SR1_PACKFILES unset"); return };
        let packs = sr_formats::vpp::PackSet::open_dir(std::path::Path::new(&dir)).expect("packs");
        let d = crate::cutscene::def::load(&packs, "tss_intro").expect("def");
        let sl = "slate_TSS_intro";
        for (n, p) in [("player_1", glam::Vec3::new(17.693, 0.0, -1.145)), ("hustler", glam::Vec3::new(12.275, 0.0, -2.282)), ("player_14", glam::Vec3::new(9.249, 0.0, -1.504)), ("player_48", glam::Vec3::new(6.393, 0.0, 23.507)), ("player_54", glam::Vec3::new(1.808, 0.0, 23.72)), ("origin", glam::Vec3::ZERO)] {
            eprintln!("cine115 slate: {n} local {p:?} -> engine {:?}", d.world_slate(sl, p));
        }
        eprintln!("cine115 slate: +x dir {:?} +z dir {:?}", d.world_dir_slate(sl, glam::Vec3::X), d.world_dir_slate(sl, glam::Vec3::Z));
        let dur = d.duration();
        for t in [0.5f32, 5.0, 6.0, 100.0, 110.0, 120.0, 125.0, 130.0, dur - 0.5] {
            if let Some(s) = d.camera.sample(t) {
                let shot = d.camera.shot_at(t).unwrap_or(0);
                let slate = d.slate_at_shot(shot).unwrap_or(sl);
                let f = d.world_dir_slate(slate, s.rot.inverse() * glam::Vec3::Z);
                eprintln!("cine115 cam: t {t:.1} shot {shot} pos {:?} fwd {:?} fov {:.1}", d.world_slate(slate, s.pos), f, s.fov.to_degrees());
            }
        }
    }
    #[test]
    fn cine115_cues() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { eprintln!("cine115: SR1_PACKFILES unset"); return };
        let packs = sr_formats::vpp::PackSet::open_dir(std::path::Path::new(&dir)).expect("packs");
        let names: Vec<String> = packs.by_extension("xsb").map(|(_, e)| e.name.clone()).collect();
        for n in &names {
            if n.starts_with("VOC_") { continue; }
            let Ok(b) = packs.read(n) else { continue };
            let Ok(x) = sr_xact::SoundBank::parse(&b) else { continue };
            for c in x.list_cues() {
                let u = c.name.to_ascii_uppercase();
                if u.starts_with("SYS_") || u.contains("COMPLET") || u.contains("SUCCESS") || u.contains("UNLOCK") || u.contains("MISSION") || u.contains("STINGER") || u.contains("PASS") {
                    eprintln!("cine115 cue: {n} {}", c.name);
                }
            }
        }
    }
}
