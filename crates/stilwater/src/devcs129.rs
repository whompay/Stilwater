//! devcs129 (SR1 #172 prep, USER s129 23:19): play any cutscene from the developer console
//! (Ctrl+Shift+C) for a cutscene review pass.
//!
//!   cs                 help
//!   cs list [text]     how many cutscenes match + the first names; full numbered list in out/cutscene_list.txt
//!   cs <number>        play cutscene number N (1-based, numbers from cs list / out/cutscene_list.txt)
//!   cs <name>          play by name (exact, else the first name containing the text)
//!   cs next | cs n     play the next one in the list (start: number 1)
//!   cs prev | cs p     play the previous one
//!   cs again | cs r    replay the current one
//!   cs stop            skip the cutscene that is playing (same as Space)
//!
//! While any cutscene plays the window title shows "CS 12/97 name t 34.5 s" so screenshots of the
//! title bar say which scene and when.
use std::path::Path;
use std::sync::{Mutex, OnceLock};

static LIST: OnceLock<Vec<String>> = OnceLock::new();
static CUR: Mutex<Option<usize>> = Mutex::new(None);

/// What the console should do after a `cs ...` line.
pub enum Action {
    /// Start this cutscene; the String is the message for the console.
    Play(String, String),
    /// Skip the cutscene that is playing.
    Stop,
    /// Only show this message.
    Msg(String),
}

fn list(packs_dir: Option<&Path>) -> Result<&'static Vec<String>, String> {
    if let Some(l) = LIST.get() {
        return Ok(l);
    }
    let dir = packs_dir.ok_or("no packfiles folder - cutscenes are not available")?;
    let packs = sr_formats::vpp::PackSet::open_dir(dir).map_err(|e| format!("packfiles: {e}"))?;
    let names = crate::cutscene::def::all_names(&packs);
    if names.is_empty() {
        return Err("no cutscenes found in the packfiles".into());
    }
    let mut txt = String::from("# devcs129: every cutscene, number = console 'cs <number>'\n");
    for (i, n) in names.iter().enumerate() {
        txt.push_str(&format!("{:3}  {n}\n", i + 1));
    }
    let _ = std::fs::create_dir_all("out");
    let _ = std::fs::write("out/cutscene_list.txt", txt);
    log::info!("devcs129: {} cutscenes, list written to out/cutscene_list.txt", names.len());
    Ok(LIST.get_or_init(|| names))
}

fn play(l: &[String], i: usize) -> Action {
    *CUR.lock().unwrap() = Some(i);
    let name = l[i].clone();
    let msg = format!("Playing {}/{}: {name}   (Space skips, 'cs next' for the next one)", i + 1, l.len());
    log::info!("devcs129: play {}/{} {name}", i + 1, l.len());
    Action::Play(name, msg)
}

/// Handle the text after `cs` (already lower case and trimmed).
pub fn command(arg: &str, packs_dir: Option<&Path>) -> Action {
    let arg = arg.trim();
    if arg.is_empty() || arg == "help" {
        return Action::Msg("cs list [text] | cs <number or name> | cs next | cs prev | cs again | cs stop".into());
    }
    if arg == "stop" || arg == "skip" {
        return Action::Stop;
    }
    let l = match list(packs_dir) {
        Ok(l) => l,
        Err(e) => return Action::Msg(e),
    };
    let cur = *CUR.lock().unwrap();
    match arg {
        "next" | "n" => return play(l, cur.map_or(0, |c| (c + 1) % l.len())),
        "prev" | "p" => return play(l, cur.map_or(0, |c| (c + l.len() - 1) % l.len())),
        "again" | "r" | "replay" => return play(l, cur.unwrap_or(0)),
        _ => {}
    }
    if let Some(rest) = arg.strip_prefix("list") {
        let f = rest.trim();
        let hits: Vec<String> = l
            .iter()
            .enumerate()
            .filter(|(_, n)| f.is_empty() || n.to_ascii_lowercase().contains(f))
            .map(|(i, n)| format!("{} {n}", i + 1))
            .collect();
        let mut shown = String::new();
        for h in &hits {
            if shown.len() + h.len() > 110 {
                shown.push_str(" ...");
                break;
            }
            shown.push_str(h);
            shown.push_str("  ");
        }
        return Action::Msg(format!("{} of {} (full list: out/cutscene_list.txt): {}", hits.len(), l.len(), shown.trim_end()));
    }
    if let Ok(n) = arg.parse::<usize>() {
        return if (1..=l.len()).contains(&n) { play(l, n - 1) } else { Action::Msg(format!("number 1..{}", l.len())) };
    }
    if let Some(i) = l.iter().position(|n| n.eq_ignore_ascii_case(arg)) {
        return play(l, i);
    }
    if let Some(i) = l.iter().position(|n| n.to_ascii_lowercase().contains(arg)) {
        return play(l, i);
    }
    Action::Msg(format!("no cutscene matches '{arg}' - try 'cs list {arg}'"))
}

/// Title-bar tag while a cutscene plays: " | CS 12/97 name t 34.5 s".
pub fn title_tag(name: &str, t: f32) -> String {
    match LIST.get().and_then(|l| l.iter().position(|n| n.eq_ignore_ascii_case(name)).map(|i| (i, l.len()))) {
        Some((i, n)) => format!(" | CS {}/{} {name} t {t:.1} s", i + 1, n),
        None => format!(" | CS {name} t {t:.1} s"),
    }
}

/// QA only: STILWATER_DEVCS129_AUTO="cs 5;cs next" runs these console lines, the first after
/// STILWATER_DEVCS129_AT seconds (default 8), the next ones 25 s apart. Unset = nothing.
pub fn auto_due(dt: f32) -> Option<String> {
    static ST: Mutex<Option<(Vec<String>, f32)>> = Mutex::new(None);
    let mut g = ST.lock().unwrap();
    if g.is_none() {
        let v: Vec<String> = std::env::var("STILWATER_DEVCS129_AUTO").ok()?.split(';').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
        let at = std::env::var("STILWATER_DEVCS129_AT").ok().and_then(|x| x.parse().ok()).unwrap_or(8.0);
        *g = Some((v, at));
    }
    let (v, t) = g.as_mut()?;
    if v.is_empty() { return None; }
    *t -= dt;
    if *t > 0.0 { return None; }
    *t = 25.0;
    Some(v.remove(0))
}

/// QA only (with STILWATER_DEVCS129_AUTO): a capture label every 6 s of cutscene time.
pub fn cs_cap(name: &str, t: f32) -> Option<String> {
    std::env::var_os("STILWATER_DEVCS129_AUTO")?;
    static LAST: Mutex<Option<(String, i32)>> = Mutex::new(None);
    let every: f32 = std::env::var("STILWATER_DEVCS130_EVERY").ok().and_then(|v| v.trim().parse().ok()).filter(|v: &f32| *v > 0.1).unwrap_or(6.0); // play130 QA
    if std::env::var("STILWATER_DEVCS137_UNTIL").ok().and_then(|v| v.trim().parse::<f32>().ok()).is_some_and(|u| t > u) { return None; } /* world137 QA: captures only up to this cutscene time */
    let slot = (t / every) as i32;
    let mut g = LAST.lock().unwrap();
    if g.as_ref().is_some_and(|(n, k)| n == name && *k == slot) { return None; }
    *g = Some((name.to_string(), slot));
    let pre = std::env::var("STILWATER_DEVCS131_PREFIX").unwrap_or_default(); // play131 QA: e.g. s131/play131/new_ (old/new runs keep apart)
    Some(if every < 6.0 { format!("{pre}devcs129_{name}_{:05.1}", t) } else { format!("{pre}devcs129_{name}_{:03}", (t as i32)) }) // play130: fractional names when denser
}

/// play131b #169 QA (with STILWATER_DEVCS129_AUTO): per cutscene actor the bone nearest the camera inside the view cone
/// (depth along the view, off-axis angle) - which actor / prop covers the camera.
pub fn near131(c: &crate::cutscene::Cutscene, pos: glam::Vec3, fwd: glam::Vec3, tag: &str) {
    let mut v: Vec<(f32, String)> = Vec::new();
    for (n, p) in c.actor_positions() {
        let Some(b) = c.actor_bones_world(&n) else { v.push((99.0, format!("{n}(root {:.2},{:.2},{:.2} no bones)", p.x, p.y, p.z))); continue };
        let best = b.iter().filter_map(|(bn, w)| {
            let d = *w - pos;
            let depth = d.dot(fwd);
            if depth <= 0.0 { return None; }
            let ang = (d.normalize_or_zero().dot(fwd)).clamp(-1.0, 1.0).acos().to_degrees();
            (ang < 40.0).then_some((depth, ang, bn.clone(), *w))
        }).min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((depth, ang, bn, w)) = best { v.push((depth, format!("{n}:{bn} depth {depth:.2} ang {ang:.0} at ({:.2},{:.2},{:.2})", w.x, w.y, w.z))); }
        else { v.push((98.0, format!("{n}(root {:.2},{:.2},{:.2} not in view)", p.x, p.y, p.z))); }
    }
    /* world137 #193 QA: STILWATER_BONES137=<actor substring> -> every bone of that actor in world space (arm-in-wall test) */
    if let Ok(want) = std::env::var("STILWATER_BONES137") {
        for (n, p) in c.actor_positions() {
            if !n.to_ascii_lowercase().contains(&want.to_ascii_lowercase()) { continue; }
            let bones = c.actor_bones_world(&n).unwrap_or_default();
            log::info!("world137 bones {tag} t {:.2} {n} root ({:.3},{:.3},{:.3}): {}", c.t, p.x, p.y, p.z,
                bones.iter().map(|(bn, w)| format!("{bn}=({:.3},{:.3},{:.3})", w.x, w.y, w.z)).collect::<Vec<_>>().join(" "));
        }
    }
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    log::info!("play131b near {tag} t {:.2}: {}", c.t, v.into_iter().map(|x| x.1).collect::<Vec<_>>().join(" | "));
}

/// play130 #169 (QA test only): which static chunk objects sit in front of a cutscene camera. Cameras from the
/// 'play130 cscam' log lines: STILWATER_CS169_CAMS="label:x,y,z,fx,fy,fz,fov;..." (fov = vertical deg, aspect 16:9),
/// chunks STILWATER_CS169_CHUNKS (default sr_chunk02_church,sr_chunk02). Prints per camera the first-hit objects of a
/// 32x18 ray grid (share of rays, nearest distance). Skips when SR1_PACKFILES / the env is unset.
#[cfg(test)]
mod cs169_tests {
    use glam::Vec3;
    #[test]
    fn cs169_occluders() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { eprintln!("cs169: SR1_PACKFILES unset"); return };
        let Ok(cams) = std::env::var("STILWATER_CS169_CAMS") else { eprintln!("cs169: STILWATER_CS169_CAMS unset"); return };
        let chunks = std::env::var("STILWATER_CS169_CHUNKS").unwrap_or_else(|_| "sr_chunk02_church,sr_chunk02".into());
        let assets = crate::assets::Assets::open(Some(std::path::Path::new(&dir)), &[], false).expect("assets");
        const SKIP: u32 = sr_chunk::SUBMESH_POSITION_ONLY | sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_HELPER;
        // (label, aabb min, max, triangles)
        let mut objs: Vec<(String, Vec3, Vec3, Vec<[Vec3; 3]>)> = Vec::new();
        for c in chunks.split(',') {
            let file = format!("{}.bbchunk_xbox2", c.trim());
            let Ok(d) = assets.read(&file) else { eprintln!("cs169: {file} missing"); continue };
            let ch = sr_chunk::parse(&d).expect("parse");
            for (mi, m) in ch.meshes.iter().enumerate() {
                let name = ch.objects.iter().find(|o| o.instance == Some(m.instance)).map_or_else(|| format!("<mesh {mi}>"), |o| o.name.clone());
                let mut tris = Vec::new();
                for s in m.submeshes.iter().filter(|s| s.flags & SKIP == 0) {
                    let a = s.first_index as usize;
                    let b = (a + s.index_count as usize).min(m.indices.len());
                    let mut k = a;
                    while k + 2 < b {
                        tris.push([0, 1, 2].map(|j| Vec3::from(m.positions[m.indices[k + j] as usize])));
                        k += 3;
                    }
                }
                if tris.is_empty() { continue; }
                let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
                for t in &tris { for v in t { lo = lo.min(*v); hi = hi.max(*v); } }
                objs.push((format!("{c}/{name} (mesh {mi}, inst {})", m.instance), lo, hi, tris));
            }
        }
        // play131: STILWATER_CS169_SKIP="name|name" = objects treated as hidden (what is behind them)
        if let Ok(sk) = std::env::var("STILWATER_CS169_SKIP") { objs.retain(|o| !sk.split('|').filter(|p| !p.is_empty()).any(|p| o.0.to_ascii_lowercase().contains(&format!("/{} (", p.to_ascii_lowercase())))); }
        if let Ok(pat) = std::env::var("STILWATER_CS169_DUMP") {
            for c in chunks.split(',') {
                let file = format!("{}.bbchunk_xbox2", c.trim());
                let Ok(d) = assets.read(&file) else { continue };
                let ch = sr_chunk::parse(&d).expect("parse");
                for o in &ch.objects {
                    if !pat.split('|').any(|p| o.name.to_ascii_lowercase().contains(&p.to_ascii_lowercase())) { continue; }
                    let flags: Vec<String> = ch.meshes.iter().filter(|m| Some(m.instance) == o.instance).flat_map(|m| m.submeshes.iter().map(|s| format!("{:x}", s.flags))).collect();
                    println!("cs169 obj {c}/{} flags {:#x} inst {:?} lo {:?} min {:?} max {:?} sub {:?}", o.name, o.flags, o.instance, o.lo_type, o.bounds_min, o.bounds_max, flags);
                }
            }
        }
        if let Some(mask) = std::env::var("STILWATER_CS169_FLAGS").ok().and_then(|v| u32::from_str_radix(v.trim().trim_start_matches("0x"), 16).ok()) {
            for c in chunks.split(',') {
                let file = format!("{}.bbchunk_xbox2", c.trim());
                let Ok(d) = assets.read(&file) else { continue };
                let ch = sr_chunk::parse(&d).expect("parse");
                let mut hist: std::collections::BTreeMap<u32, usize> = Default::default();
                for o in &ch.objects { *hist.entry(o.flags).or_default() += 1; }
                println!("cs169 flags {c}: {} objects, histogram {:x?}", ch.objects.len(), hist);
                let names: Vec<&str> = ch.objects.iter().filter(|o| o.flags & mask == mask).map(|o| o.name.as_str()).collect();
                println!("cs169 flags {c} & {mask:#x}: {} -> {}", names.len(), names.join(" "));
            }
        }
        let hit_tri = |o: Vec3, d: Vec3, t: &[Vec3; 3]| -> Option<f32> {
            let (e1, e2) = (t[1] - t[0], t[2] - t[0]);
            let p = d.cross(e2);
            let det = e1.dot(p);
            if det.abs() < 1e-9 { return None; }
            let inv = 1.0 / det;
            let s = o - t[0];
            let u = s.dot(p) * inv;
            if !(0.0..=1.0).contains(&u) { return None; }
            let q = s.cross(e1);
            let v = d.dot(q) * inv;
            if v < 0.0 || u + v > 1.0 { return None; }
            let tt = e2.dot(q) * inv;
            (tt > 0.05).then_some(tt)
        };
        let hit_box = |o: Vec3, d: Vec3, lo: Vec3, hi: Vec3| -> bool {
            let inv = Vec3::ONE / d;
            let (a, b) = ((lo - o) * inv, (hi - o) * inv);
            let (tmin, tmax) = (a.min(b).max_element(), a.max(b).min_element());
            tmax >= tmin.max(0.0) && tmin < 60.0
        };
        /* world137 #193 QA: STILWATER_CS169_SEG="from:x,y,z;label:x,y,z;..." -> static objects crossed on the segment from -> each point */
        if let Ok(seg) = std::env::var("STILWATER_CS169_SEG") {
            let pts: Vec<(String, Vec3)> = seg.split(';').filter_map(|e| { let (l, r) = e.split_once(':')?; let v: Vec<f32> = r.split(',').filter_map(|x| x.trim().parse().ok()).collect(); (v.len() == 3).then(|| (l.trim().to_string(), Vec3::new(v[0], v[1], v[2]))) }).collect();
            if let Some((_, from)) = pts.first() {
                for (l, p) in pts.iter().skip(1) {
                    let d = (*p - *from).normalize();
                    let len = (*p - *from).length();
                    let mut hits: Vec<(f32, String)> = Vec::new();
                    for ob in &objs { if !hit_box(*from, d, ob.1, ob.2) { continue; } for t in &ob.3 { if let Some(tt) = hit_tri(*from, d, t) && tt < len { hits.push((tt, ob.0.clone())); } } }
                    hits.sort_by(|a, b| a.0.total_cmp(&b.0));
                    println!("cs169 seg {l}: {:.2} m from ({:.2},{:.2},{:.2}) to ({:.2},{:.2},{:.2}): {}", len, from.x, from.y, from.z, p.x, p.y, p.z, hits.iter().map(|h| format!("{:.2} {}", h.0, h.1)).collect::<Vec<_>>().join(" | "));
                }
            }
        }
        for cam in cams.split(';').filter(|x| !x.trim().is_empty()) {
            let (label, rest) = cam.split_once(':').unwrap_or(("cam", cam));
            let v: Vec<f32> = rest.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            if v.len() < 7 { continue; }
            let (o, f) = (Vec3::new(v[0], v[1], v[2]), Vec3::new(v[3], v[4], v[5]).normalize());
            let right = f.cross(Vec3::Y).normalize();
            let up = right.cross(f);
            let ty = (v[6].to_radians() * 0.5).tan();
            let tx = ty * 16.0 / 9.0;
            let mut tally: std::collections::BTreeMap<String, (u32, f32)> = Default::default();
            let (nx, ny) = (32, 18);
            for iy in 0..ny {
                for ix in 0..nx {
                    let sx = ((ix as f32 + 0.5) / nx as f32) * 2.0 - 1.0;
                    let sy = 1.0 - ((iy as f32 + 0.5) / ny as f32) * 2.0;
                    let d = (f + right * sx * tx + up * sy * ty).normalize();
                    let mut best: Option<(f32, usize)> = None;
                    for (oi, ob) in objs.iter().enumerate() {
                        if !hit_box(o, d, ob.1, ob.2) { continue; }
                        for t in &ob.3 { if let Some(tt) = hit_tri(o, d, t) && best.is_none_or(|b| tt < b.0) { best = Some((tt, oi)); } }
                    }
                    if let Some((tt, oi)) = best {
                        let e = tally.entry(objs[oi].0.clone()).or_insert((0, f32::MAX));
                        e.0 += 1;
                        e.1 = e.1.min(tt);
                    }
                }
            }
            let mut list: Vec<_> = tally.into_iter().collect();
            list.sort_by(|a, b| b.1.0.cmp(&a.1.0));
            println!("cs169 {label}: cam ({:.2},{:.2},{:.2}) fwd ({:.2},{:.2},{:.2})", o.x, o.y, o.z, f.x, f.y, f.z);
            for (n, (c, dmin)) in list.iter().take(8) {
                println!("cs169 {label}:   {:5.1}% nearest {:5.2} m  {n}", *c as f32 * 100.0 / (nx * ny) as f32, dmin);
            }
        }
    }
}

/// play131b #143 (QA test only): retail pistol ready / fire clip poses - right hand vs right shoulder / head (model space,
/// y up, z = body forward), barrel direction. Variants b/c are listed in the retail GML1.xtbl Pistol group.
#[cfg(test)]
mod pose143_tests {
    use glam::{Mat4, Vec3};
    #[test]
    fn pose143_clips() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { eprintln!("pose143: SR1_PACKFILES unset"); return };
        let packs = std::sync::Arc::new(sr_formats::vpp::PackSet::open_dir(dir).expect("packs"));
        let assets = sr_character::Assets::from_packset(packs);
        let ch = sr_character::Character::assemble(&assets, "player").expect("player");
        let rig = &ch.rig;
        let names: Vec<&str> = rig.bones.iter().map(|b| b.name.as_str()).collect();
        println!("pose143 bones {}", names.join(" "));
        let find = |n: &str| rig.find(n);
        let (Some(rh), Some(ru), Some(hd), Some(pel)) = (find("R-Hand"), find("R-UpperArmTwist1"), find("Head"), find("Pelvis")) else { println!("pose143: bones missing"); return };
        for c in ["gml1_ps_sd", "gml1_ps_rd", "gml1_ps_rd_b", "gml1_ps_rd_c", "gml1_ps_rd_fire", "gml1_ps_rd_fire_b", "gml1_ps_rd_fire_c", "gml1_ps_rd_walk", "gml1_ps_rd_jog", "gml1_smg_rd", "gml1_smg_rd_fire", "gml1_ak_rd_fire"] {
            let Ok(a) = assets.anim(c) else { println!("pose143 {c}: missing"); continue };
            let mut line = format!("pose143 {c} {:.2}s:", a.duration());
            for k in 0..4 {
                let t = a.duration() * k as f32 / 4.0;
                let g: Vec<Mat4> = a.sample(rig, t);
                let p = |i: usize| g[i].w_axis.truncate();
                let (h, s, he) = (p(rh) - p(pel), p(ru) - p(pel), p(hd) - p(pel));
                let bar = crate::combat::hand_transform(&ch, &g, Mat4::IDENTITY, crate::combat::Hand::Right).map(|m| m.transform_vector3(crate::combat::BARREL_AXIS).normalize()).unwrap_or(Vec3::ZERO);
                let fwd = h - s;
                line += &format!(" [t{t:.2} hand({:.2},{:.2},{:.2}) shoulder({:.2},{:.2},{:.2}) head y {:.2} arm yaw {:.0} pitch {:.0} len {:.2} barrel yaw {:.0} pitch {:.0}]",
                    h.x, h.y, h.z, s.x, s.y, s.z, he.y, fwd.x.atan2(fwd.z).to_degrees(), (fwd.y / fwd.length().max(1e-4)).asin().to_degrees(), fwd.length(),
                    bar.x.atan2(bar.z).to_degrees(), bar.y.clamp(-1.0, 1.0).asin().to_degrees());
            }
            println!("{line}");
        }
    }
}
