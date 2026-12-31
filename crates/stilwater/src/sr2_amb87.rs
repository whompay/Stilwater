// SPDX-License-Identifier: Apache-2.0
//! amb87: SR2 free-roam world ambience (city beds, walla, store/bar interiors). STILWATER_AMB87 (default ON, =0 old).

//!
//! Retail data (VERIFIED job 11250, common.vpp_pc district_ambience.xtbl): 23 `<DistrictAmbience>` records (Name = district,
//! DistrictFadeIn/Out ms), each with `<Emitter>`s: Volume, DelayMin/Max ms (0/0 = bed, else one-shot 'shots'), ToDStart/ToDEnd hhmm
//! (wrap past midnight, 0/0 = always), ToDStartFade/EndFade ms, FileList (Ambients bank cues), Flags (No Infinite Looping,
//! Silence On Rain), PlayType In Order. These are the 2D district beds (walla, day/night loops, traffic / heli / jet shots, gulls,
//! waves, ship horns); the engine only ran the positioned amb_<district>.cts emitters (sound62) -> free roam was near silent.
//! Negative regions of amb_*.cts (store / church interiors, $Min Volume) scale the beds (retail data).
//! GUESSED: which district the listener is in (retail engine lookup not decoded) = distance-weighted vote of the 9 nearest
//! amb_<district>.cts ambient navpoints (<= 700 m); fades are linear in real seconds; 'No Infinite Looping' + delay 0 = each file
//! plays once then the next In Order (single file = loop); shots are 2D; overall level AMB87_GAIN.

use glam::Vec3;
use std::sync::Mutex;

/// STILWATER_AMB87=0 = old (only the amb_*.cts point emitters).
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_AMB87").is_ok_and(|v| v.trim() == "0")) && crate::sr2_sfx61::on()
}
/// GUESSED overall bed level over the retail emitter Volume (STILWATER_AMB87_GAIN overrides; tuned by WAV stats).
fn gain() -> f32 {
    static G: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *G.get_or_init(|| std::env::var("STILWATER_AMB87_GAIN").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(1.0)) // GUESSED 0 dB (11255 at 1.4: beds -29..-30 dBFS mix median, above -35 dB traffic engines; 1.0 -> ~-33..-39, under the -21 dB player car)
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Em { pub name: String, pub vol: f32, pub dmin: f32, pub dmax: f32, pub tod0: u32, pub tod1: u32, pub fin: f32, pub fout: f32, pub files: Vec<String>, pub once: bool }
#[derive(Clone, Debug, Default)]
pub(crate) struct Da { pub name: String, pub fin: f32, pub fout: f32, pub ems: Vec<Em> }

fn tag<'a>(b: &'a str, t: &str) -> Option<&'a str> {
    let o = format!("<{t}>"); let c = format!("</{t}>");
    let s = b.find(&o)? + o.len(); let e = b[s..].find(&c)? + s; Some(b[s..e].trim())
}
fn num(b: &str, t: &str) -> f32 { tag(b, t).and_then(|v| v.parse().ok()).unwrap_or(0.0) }

/// Parse retail district_ambience.xtbl.
pub(crate) fn parse_da(x: &str) -> Vec<Da> {
    let mut out = Vec::new();
    for blk in x.split("<DistrictAmbience>").skip(1) {
        let blk = blk.split("</DistrictAmbience>").next().unwrap_or(blk);
        let head = blk.split("<Emitters>").next().unwrap_or("");
        let tail = blk.rsplit("</Emitters>").next().unwrap_or("");
        let name = tag(head, "Name").unwrap_or("").to_string();
        let fin = tag(head, "DistrictFadeIn").or(tag(tail, "DistrictFadeIn")).and_then(|v| v.parse::<f32>().ok()).unwrap_or(15000.0) / 1000.0;
        let fout = tag(head, "DistrictFadeOut").or(tag(tail, "DistrictFadeOut")).and_then(|v| v.parse::<f32>().ok()).unwrap_or(15000.0) / 1000.0;
        let mut ems = Vec::new();
        for e in blk.split("<Emitter>").skip(1) {
            let e = e.split("</Emitter>").next().unwrap_or(e);
            let files: Vec<String> = e.split("<Filename>").skip(1).filter_map(|f| f.split("</Filename>").next()).map(|f| f.trim().trim_end_matches(".wav").trim_end_matches(".WAV").to_ascii_uppercase()).filter(|f| !f.is_empty()).collect();
            ems.push(Em {
                name: tag(e, "Name").unwrap_or("").to_string(), vol: num(e, "Volume"),
                dmin: num(e, "DelayMin") / 1000.0, dmax: num(e, "DelayMax") / 1000.0,
                tod0: num(e, "ToDStart") as u32, tod1: num(e, "ToDEnd") as u32,
                fin: (num(e, "ToDStartFade") / 1000.0).max(0.5), fout: (num(e, "ToDEndFade") / 1000.0).max(0.5),
                files, once: e.contains("No Infinite Looping"),
            });
        }
        if !name.is_empty() { out.push(Da { name, fin: fin.max(0.5), fout: fout.max(0.5), ems }); }
    }
    out
}

/// amb_<file>.cts -> DistrictAmbience name (retail names; underground / rec_center have no record -> not voted).
pub(crate) fn district_of_file(f: &str) -> Option<&'static str> {
    let s = f.to_ascii_lowercase();
    let s = s.trim_start_matches("amb_").trim_end_matches(".cts");
    Some(match s {
        "saintsrow" => "Saints Row", "arena" => "Arena", "redlight" => "Red Light", "hotels" => "Hotels And Marina",
        "docks" => "Docks And Warehouses", "trailerpark" => "Trailer Park", "airport" => "Airport", "nuke" => "Nuclear Power Plant",
        "downtown" => "Downtown", "factories" => "Factories", "university" => "University", "chinatown" => "Chinatown",
        "prison" => "Prison", "museum" => "Museum", "highend" => "High End Retail", "projects" => "Projects",
        "subexp" => "Suburbs Expansion", "apartments" => "Apartments", "barrio" => "Barrio", "suburbs" => "Suburbs", "truckyard" => "Truck Yard",
        _ => return None,
    })
}

/// GUESSED stand-ins for retail bed loops our FFmpeg wmav2 path cannot decode (30 mono 32 kHz xWMA Ambients waves, align
/// field 34 = 1280 B packets; job 11254 amb87_waves): a decodable retail walla of the same family (same ToD), so those districts
/// are not silent. Shots (traffic / heli / rumble) without a stand-in stay silent.
fn subst87(first: &str) -> Option<&'static [&'static str]> {
    if !std::env::var("STILWATER_SND89").is_ok_and(|v| v.trim() == "0") { return None; } // snd89: these waves decode now (xWMA flags2 23) -> retail files, no stand-ins
    let f = first.to_ascii_uppercase();
    Some(match f.as_str() {
        "AMB_EXT_DOWNTOWN_NIGHT_LOOP" | "AMB_EXT_MUSEUM_NIGHT_1" => &["AMB_EXT_DOWNTOWN_NIGHT_WALLA01", "AMB_EXT_DOWNTOWN_NIGHT_WALLA02"],
        "AMB_EXT_DOWNTOWNWALLA_DAY_1" | "AMB_EXT_DOWNTOWNWALLA_MORNING_1" | "AMB_EXT_DOWNTOWN_WALLA04" => &["AMB_EXT_DOWNTOWN_WALLA03", "AMB_EXT_DOWNTOWN_WALLA02"],
        "AMB_EXT_MUSEUM_MORNING_1" | "AMB_EXT_MUSEUM_DAY_1" => &["AMB_EXT_MUSEUM_WALLA02", "AMB_EXT_MUSEUM_WALLA01"],
        "AMB_EXT_UNIVERSITY_DISTRICT_2D" => &["AMB_EXT_DOWNTOWN_WALLA05", "AMB_EXT_DOWNTOWN_WALLA01"],
        "AMB_EXT_SUBEXP_DAY_LOOP_1" => &["AMB_EXT_SUBURB_MORNING_WALLA01", "AMB_EXT_SUBURB_MORNING_WALLA02"],
        "AMB_EXT_SUBEXP_NIGHT_LOOP_1" => &["AMB_EXT_SUBURB_NIGHT_WALLA01", "AMB_EXT_SUBURB_NIGHT_WALLA02"],
        "AMB_EXT_PRISON_NIGHT" => &["AMB_EXT_SUBURB_NIGHT_WALLA02"],
        _ => return None,
    })
}

fn tod_t(hour: f32) -> u32 { let h = hour.rem_euclid(24.0); h.floor() as u32 * 100 + ((h.fract() * 60.0) as u32).min(59) }
/// ToD window hhmm (0/0 and 0/2400 = always, wraps past midnight).
pub(crate) fn tod_on(a: u32, b: u32, hour: f32) -> bool {
    if a == b || (a == 0 && b >= 2400) { return true; }
    let t = tod_t(hour);
    if a < b { t >= a && t < b } else { t >= a || t < b }
}

#[derive(Default)]
struct Rt { h: i64, g: f32, tod: f32, idx: usize, until: f64, next_at: f64, cue: String, armed: bool, bad: u32, subst: bool }

struct State {
    rx: Option<std::sync::mpsc::Receiver<(Vec<Da>, Vec<(Vec3, usize)>, Vec<crate::sfx::sfx_amb::NegDef>)>>,
    das: Vec<Da>,
    pts: Vec<(Vec3, usize)>,
    negs: Vec<crate::sfx::sfx_amb::NegDef>,
    rt: Vec<Vec<Rt>>,
    dw: Vec<f32>,
    cur: Option<usize>,
    t: f64, look_t: f64, log_t: f64, rng: u64, plays: u64, neg: f32,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn load() -> Result<(Vec<Da>, Vec<(Vec3, usize)>, Vec<crate::sfx::sfx_amb::NegDef>), String> {
    let dir = crate::saves::sr2_install().ok_or("no SR2 install")?;
    let vpp = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("common.vpp_pc")).map_err(|e| e.to_string())?;
    let e = vpp.find("district_ambience.xtbl").ok_or("district_ambience.xtbl missing")?;
    let das = parse_da(&String::from_utf8_lossy(&vpp.read(e).map_err(|e| e.to_string())?));
    let mut pts = Vec::new();
    let mut negs = Vec::new();
    for e in vpp.entries.iter().filter(|e| { let l = e.name.to_ascii_lowercase(); l.starts_with("amb_") && l.ends_with(".cts") }) {
        let Ok(t) = vpp.read(e) else { continue };
        let mut w = crate::sfx::sfx_amb::AmbWorld::default();
        crate::sfx::sfx_amb::parse_into(&mut w, &e.name, &String::from_utf8_lossy(&t));
        negs.extend(w.negatives);
        let Some(dn) = district_of_file(&e.name) else { continue };
        let Some(di) = das.iter().position(|d| d.name.eq_ignore_ascii_case(dn)) else { continue };
        pts.extend(w.ambients.iter().map(|a| (a.pos, di)));
    }
    Ok((das, pts, negs))
}

impl State {
    fn rand(&mut self) -> f32 { self.rng ^= self.rng << 13; self.rng ^= self.rng >> 7; self.rng ^= self.rng << 17; (self.rng % 100_000) as f32 / 100_000.0 }

    /// GUESSED district lookup: distance-weighted vote of the nearest amb_<district>.cts navpoints (game space).
    fn district_at(&self, pg: Vec3) -> Option<usize> {
        let mut near: Vec<(f32, usize)> = self.pts.iter().map(|(p, d)| (Vec3::new(p.x - pg.x, 0.0, p.z - pg.z).length(), *d)).filter(|x| x.0 < 700.0).collect();
        if near.is_empty() { return None; }
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut votes = vec![0.0f32; self.das.len()];
        for (d, i) in near.iter().take(9) { votes[*i] += 1.0 / (d + 25.0); }
        votes.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).filter(|x| *x.1 > 0.0).map(|x| x.0)
    }

    fn frame(&mut self, ear: Vec3, live: bool, hour: f32, dt: f32) {
        if let Some(rx) = &self.rx && let Ok((das, pts, negs)) = rx.try_recv() {
            self.rx = None;
            log::info!("amb87: retail district_ambience.xtbl {} districts ({} emitters), {} district navpoints, {} negative regions", das.len(), das.iter().map(|d| d.ems.len()).sum::<usize>(), pts.len(), negs.len());
            self.rt = das.iter().map(|d| d.ems.iter().map(|_| Rt::default()).collect()).collect();
            self.dw = vec![0.0; das.len()];
            self.das = das; self.pts = pts; self.negs = negs;
        }
        if self.das.is_empty() { return; }
        let dt = dt.clamp(0.0, 0.25);
        self.t += dt as f64;
        let now = self.t;
        let pg = Vec3::new(-ear.x, ear.y, ear.z);
        if now - self.look_t > 0.5 || self.look_t == 0.0 {
            self.look_t = now;
            let c = if live { self.district_at(pg) } else { None };
            if c != self.cur { log::info!("amb87: district {} -> {} at game {:.0?}", self.cur.map_or("none", |i| self.das[i].name.as_str()), c.map_or("none", |i| self.das[i].name.as_str()), pg); if self.cur.is_none() && let Some(i) = c { self.dw[i] = 1.0; } /* GUESSED: spawn / teleport / after a cutscene = already in the district (no 15 s fade from silence) */ self.cur = c; }
            // retail amb_*.cts $Negative regions (store / church interiors): $Min Volume outside... applied as 'inside -> min volume'
            let mut n = 1.0f32;
            for r in &self.negs { let w = crate::sfx::sfx_amb::weight(&r.shape, r.pos, r.yaw, r.offset, pg); if w > 0.0 { n = n.min(1.0 - w * (1.0 - r.min_volume)); } }
            if (n - self.neg).abs() > 0.01 { log::info!("amb87: negative region scale {:.2} -> {n:.2}", self.neg); }
            self.neg = n;
        }
        let k = gain() * self.neg;
        let mut live_names = Vec::new();
        for di in 0..self.das.len() {
            let want = if live && self.cur == Some(di) { 1.0 } else { 0.0 };
            let (fi, fo) = (self.das[di].fin, self.das[di].fout);
            let w = &mut self.dw[di];
            if want > *w { *w = (*w + dt / fi).min(1.0) } else if want < *w { *w = (*w - dt / if live { fo } else { 1.0 }).max(0.0) }
            let dw = self.dw[di];
            for ei in 0..self.das[di].ems.len() {
                let (vol, dmin, dmax, on, efi, efo, nf, once) = { let e = &self.das[di].ems[ei]; (e.vol, e.dmin, e.dmax, tod_on(e.tod0, e.tod1, hour), e.fin, e.fout, e.files.len(), e.once) };
                if nf == 0 { continue; }
                {
                    let r = &mut self.rt[di][ei];
                    // first sight of an emitter = already at its ToD state (no 15-30 s fade on spawn)
                    if !r.armed { r.armed = true; r.tod = if on { 1.0 } else { 0.0 }; r.idx = 0; r.next_at = 0.0; }
                    if on { r.tod = (r.tod + dt / efi).min(1.0) } else { r.tod = (r.tod - dt / efo).max(0.0) }
                }
                let g = vol * dw * self.rt[di][ei].tod * k * if self.rt[di][ei].subst { 0.7 } else { 1.0 }; // GUESSED -3 dB: the stand-in wallas are louder sources than the loops they replace
                let bed = dmin <= 0.0 && dmax <= 0.0;
                if bed {
                    let h = self.rt[di][ei].h;
                    if g <= 0.002 {
                        if h > 0 { crate::sr2_sfx61::stop61(h); self.rt[di][ei].h = 0; }
                        continue;
                    }
                    // amb87: a file whose decode failed (some retail xWMA waves) never sounds -> next file of the list
                    let failed = h > 0 && crate::sr2_sfx61::bad87(h);
                    if failed { let r = &mut self.rt[di][ei]; r.bad |= 1u32 << ((r.idx + nf - 1) % nf).min(31); if r.bad.count_ones() as usize >= nf.min(32) {
                        crate::sr2_sfx61::stop61(h);
                        let first = self.das[di].ems[ei].files.first().cloned().unwrap_or_default();
                        match (r.subst, subst87(&first)) {
                            (false, Some(alt)) => { r.subst = true; r.bad = 0; r.idx = 0; r.h = 0; log::warn!("amb87: bed {} / {}: retail {first} does not decode (xWMA) -> GUESSED stand-in {alt:?}", self.das[di].name, self.das[di].ems[ei].name); self.das[di].ems[ei].files = alt.iter().map(|x| x.to_string()).collect(); }
                            _ => { r.h = -1; log::warn!("amb87: bed {} / {}: no decodable file", self.das[di].name, self.das[di].ems[ei].name); }
                        }
                        continue;
                    } }
                    if h < 0 { continue; }
                    let alive = h > 0 && !failed && crate::sr2_sfx61::is_playing61(h);
                    let expired = alive && once && nf > 1 && now >= self.rt[di][ei].until;
                    if !alive || expired {
                        let mut idx = self.rt[di][ei].idx % nf;
                        for _ in 0..nf { if self.rt[di][ei].bad & (1u32 << idx.min(31)) == 0 { break; } idx = (idx + 1) % nf; }
                        let cue = self.das[di].ems[ei].files[idx].clone();
                        let nh = crate::sr2_sfx61::play85(Some("Ambients"), &cue, None, g, 1.0, true, true, None);
                        if h > 0 { crate::sr2_sfx61::stop61(h); }
                        let r = &mut self.rt[di][ei];
                        r.idx = idx + 1;
                        match nh {
                            Some(nh) => { let d = crate::sr2_sfx61::dur87(nh); r.h = nh; r.g = g; r.until = now + d.max(5.0) as f64; r.cue = cue.clone(); self.plays += 1; log::info!("amb87: bed {} / {} -> {cue} {d:.1}s vol {g:.2}", self.das[di].name, self.das[di].ems[ei].name); }
                            None => { r.h = 0; }
                        }
                    } else if (g - self.rt[di][ei].g).abs() > 0.004 {
                        crate::sr2_sfx61::set85(h, None, g, 1.0);
                        self.rt[di][ei].g = g;
                    }
                    if self.rt[di][ei].h > 0 { live_names.push(format!("{}={:.2}", self.rt[di][ei].cue, g)); }
                } else {
                    // shots: one cue after rand(DelayMin, DelayMax) s, In Order
                    if g <= 0.01 { self.rt[di][ei].next_at = self.rt[di][ei].next_at.max(now + dmin as f64 * 0.5); continue; }
                    if self.rt[di][ei].next_at == 0.0 { let k = self.rand(); self.rt[di][ei].next_at = now + (dmin + k * (dmax - dmin).max(0.0)) as f64 * 0.5; }
                    if now < self.rt[di][ei].next_at { continue; }
                    let idx = self.rt[di][ei].idx % nf;
                    let cue = self.das[di].ems[ei].files[idx].clone();
                    let nh = crate::sr2_sfx61::play85(Some("Ambients"), &cue, None, g, 1.0, false, true, None);
                    let d = nh.map_or(0.0, crate::sr2_sfx61::dur87);
                    let kk = self.rand();
                    let r = &mut self.rt[di][ei];
                    r.idx = idx + 1;
                    r.next_at = now + d as f64 + (dmin + kk * (dmax - dmin).max(0.0)) as f64;
                    if nh.is_some() { self.plays += 1; log::info!("amb87: shot {} / {} -> {cue} vol {g:.2}", self.das[di].name, self.das[di].ems[ei].name); live_names.push(cue); }
                }
            }
        }
        if live && now - self.log_t > 10.0 {
            self.log_t = now;
            log::info!("amb87: hour {hour:.1} district {} neg {:.2} plays {} live [{}]", self.cur.map_or("none", |i| self.das[i].name.as_str()), self.neg, self.plays, live_names.join(","));
        }
    }
}

/// sr2_map update (every SR2 frame, after frame61): district ambience beds for the listener `ear` (engine space), `hour` = the visible SR2 clock.
/// `live` = gameplay (no cutscene / creator): beds fade out otherwise.
pub(crate) fn frame87(ear: Vec3, live: bool, hour: f32, dt: f32) {
    if !on() { return; }
    crate::sr2_sfx61::hour62(hour); // amb87: the amb_*.cts point emitters follow the visible SR2 clock too (was stuck at noon unless a save/mission set it)
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if g.is_none() {
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = std::thread::Builder::new().name("sr2-amb87-load".into()).spawn(move || match load() { Ok(v) => { let _ = tx.send(v); } Err(e) => log::warn!("amb87: {e}") });
        *g = Some(State { rx: Some(rx), das: Vec::new(), pts: Vec::new(), negs: Vec::new(), rt: Vec::new(), dw: Vec::new(), cur: None, t: 0.0, look_t: 0.0, log_t: 0.0, rng: 0x9e37_79b9_7f4a_7c15, plays: 0, neg: 1.0 });
        log::info!("amb87: SR2 district ambience on (STILWATER_AMB87=0 = off)");
    }
    if let Some(s) = g.as_mut() { s.frame(ear, live, hour, dt); }
}

/// SR2 mode left / all sounds stopped elsewhere: forget handles (sr2_sfx61 stop_all61 already stopped them).
/// traffic101: retail district the listener is in now (the GUESSED amb87 navpoint vote), None before the first vote. // traffic101
pub(crate) fn district101() -> Option<String> { STATE.lock().ok().and_then(|g| g.as_ref().and_then(|s| s.cur.and_then(|i| s.das.get(i).map(|d| d.name.clone())))) } // traffic101
pub(crate) fn reset87() { if let Ok(mut g) = STATE.lock() && let Some(s) = g.as_mut() { for r in s.rt.iter_mut().flatten() { r.h = 0; } s.dw.iter_mut().for_each(|w| *w = 0.0); s.cur = None; } }

#[cfg(test)]
mod tests {
    /// amb87: decode every district_ambience.xtbl file (Ambients bank); dump raw bytes + header of the failures (xWMA probe).
    #[test]
    #[ignore]
    fn amb87_waves() {
        let out = std::path::PathBuf::from("../../../_engine_scratch/s89/snd89/raw"); // snd89 (was s87/amb87/raw)
        std::fs::create_dir_all(&out).unwrap();
        let x = std::fs::read_to_string("../../../_engine_scratch/s87/amb87/x/district_ambience.xtbl").unwrap();
        let das = super::parse_da(&x);
        let mut names: Vec<String> = das.iter().flat_map(|d| d.ems.iter().flat_map(|e| e.files.clone())).collect();
        names.sort(); names.dedup();
        let mut sv = crate::sr2_audio::Sr2Voice::open().unwrap();
        let mut rep = String::new();
        let (mut ok, mut bad) = (0, 0);
        for n in &names {
            let Some(c) = sv.cue("Ambients", n) else { rep += &format!("{n}\tNOCUE\n"); continue };
            for &wi in &c.waves {
                let wi = wi as usize;
                let Some((file, at, w)) = sv.wave_src("Ambients", wi) else { continue };
                let r = crate::sr2_audio::decode_wave("Ambients", wi, &file, at, &w);
                let line = match &r {
                    Ok(cl) => { ok += 1; let rms = (cl.pcm.iter().map(|&s| (s as f64).powi(2)).sum::<f64>() / cl.pcm.len().max(1) as f64).sqrt(); format!("OK rms {:.1} dBFS", 20.0 * (rms / 32768.0 + 1e-9).log10()) }
                    Err(e) => {
                        bad += 1;
                        use std::io::{Read, Seek, SeekFrom};
                        let mut f = std::fs::File::open(&file).unwrap();
                        let mut d = vec![0u8; w.play_length as usize];
                        f.seek(SeekFrom::Start(at)).unwrap(); f.read_exact(&mut d).unwrap();
                        std::fs::write(out.join(format!("w{wi}.bin")), d).unwrap();
                        format!("FAIL {e}")
                    }
                };
                rep += &format!("{n}\t{wi}\ttag {} ch {} sr {} af {} ba {} avg {} dur {} len {}\tvol {}\t{line}\n", w.tag, w.channels, w.sample_rate, w.align_field, w.block_align(), w.avg_bytes(), w.duration_samples, w.play_length, c.volume);
            }
        }
        std::fs::write(out.join("waves.txt"), &rep).unwrap();
        println!("amb87_waves: {} names, {ok} ok, {bad} failed", names.len());
    }

    /// amb87: dump retail SR2 audio data relevant to world ambience into _engine_scratch/s87/amb87.
    #[test]
    #[ignore]
    fn amb87_probe() {
        use std::fmt::Write as _;
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let out = std::path::PathBuf::from("../../../_engine_scratch/s87/amb87");
        std::fs::create_dir_all(out.join("x")).unwrap();
        let mut ents = String::new();
        let keys = ["amb", "audio", "sound", "radio", "music", "walla", "crowd", "zone", "district", "foley", "idx_map", "xgs", "xsb", "station", "dj"];
        for v in &inst.vpps {
            let vn = v.path.as_ref().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let _ = writeln!(ents, "## {vn} {} entries", v.entries.len());
            for e in &v.entries {
                let l = e.name.to_ascii_lowercase();
                if !keys.iter().any(|k| l.contains(k)) { continue; }
                let _ = writeln!(ents, "{vn}\t{}\t{}", e.name, e.stored_len());
                if (l.ends_with(".xtbl") || l.ends_with(".idx_map") || l.ends_with(".txt")) && let Ok(d) = v.read(e) {
                    let _ = std::fs::write(out.join("x").join(&e.name), d);
                }
            }
        }
        std::fs::write(out.join("entries.txt"), ents).unwrap();
        match crate::sr2_audio::Sr2Voice::open() {
            Ok(mut sv) => {
                let mut s = String::new();
                let mut banks: Vec<_> = sv.idx.banks.iter().map(|(k, v)| (k.clone(), v.len())).collect();
                banks.sort();
                for (b, n) in &banks { let _ = writeln!(s, "BANK\t{b}\t{n}"); }
                for (b, _) in &banks {
                    let lb = b.to_ascii_lowercase();
                    if lb.starts_with("sr2_voc") || lb.starts_with("sr2_cut") { continue; }
                    let mut names: Vec<(String, usize)> = sv.idx.banks[b].iter().map(|(k, v)| (k.clone(), *v)).collect();
                    names.sort_by_key(|x| x.1);
                    for (n, i) in names {
                        let c = sv.cue(b, &n);
                        let (nw, lp) = c.map(|c| (c.waves.len(), c.looped)).unwrap_or((0, false));
                        let _ = writeln!(s, "{b}\t{i}\t{n}\tw{nw}\tloop {lp}");
                    }
                }
                std::fs::write(out.join("cues.txt"), s).unwrap();
            }
            Err(e) => println!("amb87: Sr2Voice: {e}"),
        }
        let dir = crate::saves::sr2_install().unwrap();
        let vpp = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("common.vpp_pc")).unwrap();
        let mut w = crate::sfx::sfx_amb::AmbWorld::default();
        for e in vpp.entries.iter().filter(|e| { let l = e.name.to_ascii_lowercase(); l.starts_with("amb_") && l.ends_with(".cts") }) {
            if let Ok(t) = vpp.read(e) { crate::sfx::sfx_amb::parse_into(&mut w, &e.name, &String::from_utf8_lossy(&t)); }
        }
        let mut s = String::new();
        for a in &w.ambients {
            for em in &a.emitters {
                let _ = writeln!(s, "{}\t{}\t{:.0} {:.0} {:.0}\t{:?}\tvol {:.2}\tdel {:.0}-{:.0}\ttod {}-{}\t{}", a.file, a.name, a.pos.x, a.pos.y, a.pos.z, a.shape, em.volume, em.min_delay, em.max_delay, em.min_tod, em.max_tod, em.files.join(","));
            }
        }
        for n in &w.negatives { let _ = writeln!(s, "NEG\t{}\t{:.0} {:.0} {:.0}\t{:?}\tmin {:.2}", n.name, n.pos.x, n.pos.y, n.pos.z, n.shape, n.min_volume); }
        std::fs::write(out.join("ambients.tsv"), s).unwrap();
        println!("amb87_probe done: {} ambients", w.ambients.len());
    }
}
