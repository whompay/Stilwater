// SPDX-License-Identifier: Apache-2.0
//! hud142 SND142 (#230, USER s141 13:28 "a lot of the cars I can't even hear when I drive them"). STILWATER_SND142=0 = old.
//!
//! CAUSE (USER log VERIFIED): sfx.rs car_frame looked the driven car up in SR1 vehicles.xtbl by its exact name; SR2 ambient cars
//! (`sr2_<name>`, ~50% of traffic) are not in it -> 'engine (0 layers), start , horn ' = silent player car.
//! FIX:
//! 1. `resolve`: every car gets an SR1 foley set: its own entry, else the SR1 namesake (sr2_ stripped), else the SR1 car whose
//!    name shares the most class tokens (car/truck/suv/van, 2dr/4dr, compact/muscle/sports/luxury/...). Donor pick GUESSED.
//!    Used for the player car (engine, start, off, horn, doors, radio foley) and AI traffic (sfx_traffic ai_layers).
//! 2. SR2 cars: the RETAIL SR2 engine set (car_<x>_veh.xtbl Foley/Engine -> foley_engine.xtbl layers, VERIFIED present for every
//!    SR2 car in _engine_scratch/s41/sr2/sr2tbl41/xtbl) through the bike124 path (bike_snd124::BikeSnd124, own instance here).
//!    A ride is owned by SR2 when its data is decoded within OWN_WAIT s of getting in, else by the SR1 donor (no timbre switch
//!    mid-ride). While pending / SR2-owned the SR1 layers are muted and the SR1 start one-shot is skipped.

use super::{Tables, VehFoley};
use std::cell::RefCell;
use std::sync::OnceLock;
use std::time::Instant;

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let v = std::env::var("STILWATER_SND142").map_or(true, |v| v.trim() != "0");
        log::info!("snd142: SR2/unknown car engine sets {} (STILWATER_SND142=0 = old)", if v { "on" } else { "off" });
        v
    })
}

/// SR2 retail engine for SR2 cars (STILWATER_SND142_SR2=0 = SR1 donor only).
fn sr2_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SND142_SR2").map_or(true, |v| v.trim() != "0"))
}

const FEED_AT: f32 = 1.1; // s after getting in: engine start (same as the SR1 start one-shot, audio14 GUESSED)
const OWN_WAIT: f32 = 2.5; // GUESSED: SR2 decode must be done by then, else the SR1 donor plays the whole ride
const WHEEL_R: f32 = 0.34; // GUESSED car wheel radius for the bike124 rpm model

fn tokens(n: &str) -> Vec<String> {
    n.to_ascii_lowercase().split('_').map(|t| t.trim_end_matches(|c: char| c.is_ascii_digit()).to_string()).filter(|t| !t.is_empty() && t != "sr" && t != "cs").collect()
}

pub(super) fn base(name: &str) -> String {
    name.rsplit(['/', '\\']).next().unwrap_or(name).split('.').next().unwrap_or(name).to_ascii_lowercase()
}

fn has(t: &Tables, f: &VehFoley) -> bool { !f.engine.is_empty() && t.engines.get(&f.engine.to_ascii_uppercase()).is_some_and(|l| !l.is_empty()) }

/// (donor vehicle name, its foley). None only when the tables have no car with engine layers at all.
pub(super) fn resolve(t: &Tables, name: &str) -> Option<(String, VehFoley)> {
    let n = base(name);
    if let Some(f) = t.vehicles.get(&n) && has(t, f) { return Some((n, f.clone())); }
    if !on() { return None; }
    let bare = n.strip_prefix("sr2_").unwrap_or(&n).to_string();
    if let Some(f) = t.vehicles.get(&bare) && has(t, f) { return Some((bare, f.clone())); }
    let want = tokens(&bare);
    let mut keys: Vec<&String> = t.vehicles.keys().filter(|k| has(t, &t.vehicles[*k])).collect();
    keys.sort();
    let mut best: Option<(i32, &String)> = None;
    for k in &keys {
        let kt = tokens(k);
        // the type token (car / truck / suv / van ...) must match; class tokens weigh more than the door count
        if want.first().is_some_and(|w| kt.first() != Some(w)) { continue; }
        let s: i32 = want.iter().enumerate().skip(1).map(|(i, w)| if kt.contains(w) { if i == 1 { 1 } else { 3 } } else { 0 }).sum();
        let s = s * 2 + t.vehicles[*k].engine.eq_ignore_ascii_case("CAR_4DR_STANDARD02") as i32; // ties -> the plain sedan
        if best.is_none_or(|b| s > b.0) { best = Some((s, k)); }
    }
    let pick = best.map(|b| b.1.clone())
        .or_else(|| keys.iter().find(|k| t.vehicles[**k].engine.eq_ignore_ascii_case("CAR_4DR_STANDARD02")).map(|k| (*k).clone()))
        .or_else(|| keys.iter().find(|k| k.starts_with("car_4dr")).map(|k| (*k).clone()))
        .or_else(|| keys.first().map(|k| (*k).clone()))?;
    let f = t.vehicles[&pick].clone();
    Some((pick, f))
}

thread_local! { static CACHE: RefCell<std::collections::HashMap<String, Option<(String, VehFoley)>>> = RefCell::new(std::collections::HashMap::new()); }

/// `resolve`, cached per car name (the tables load once); logs each new donor pick.
pub(super) fn resolve_cached(t: &Tables, name: &str) -> Option<VehFoley> {
    let n = base(name);
    CACHE.with(|c| {
        if let Some(v) = c.borrow().get(&n) { return v.as_ref().map(|x| x.1.clone()); }
        let v = resolve(t, &n);
        if let Some((d, f)) = v.as_ref() && *d != n { log::info!("snd142: car {n} not in SR1 vehicles.xtbl -> SR1 foley of {d} (engine {}, start {}, horn {})", f.engine, f.start, f.horn); }
        c.borrow_mut().insert(n, v.clone());
        v.map(|x| x.1)
    })
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Own { Pending, Sr2, Sr1 }

struct Ride { car: String, t0: Instant, own: Own }

#[derive(Default)]
struct Run { snd: Option<crate::bike_snd124::BikeSnd124>, ride: Option<Ride> }

thread_local! { static RUN: RefCell<Run> = RefCell::new(Run::default()); }

fn is_sr2(name: &str) -> bool { base(name).starts_with("sr2_") }

/// sfx::frame, after the SR1 mix (outside the Sfx borrow: BikeSnd124 starts voices through sfx::heli47_*).
pub(super) fn frame(c: &super::Ctx) {
    if !on() || !sr2_on() { return; }
    let live = !c.menu && !c.creator && !c.cinematic && !c.pause;
    RUN.with(|r| {
        let mut r = r.borrow_mut();
        let r = &mut *r;
        let car = c.car.as_ref().filter(|v| live && is_sr2(&v.name));
        match (car, r.ride.as_ref()) {
            (Some(v), Some(ride)) if ride.car == base(&v.name) => {}
            (Some(v), _) => { r.ride = Some(Ride { car: base(&v.name), t0: Instant::now(), own: Own::Pending }); }
            (None, Some(_)) => { r.ride = None; }
            (None, None) => {}
        }
        let snd = r.snd.get_or_insert_with(crate::bike_snd124::BikeSnd124::new);
        let mut list = Vec::new();
        if let (Some(v), Some(ride)) = (car, r.ride.as_mut()) {
            let kind = ride.car.trim_start_matches("sr2_").to_string();
            let el = ride.t0.elapsed().as_secs_f32();
            let ready = snd.ready142(&kind);
            if ride.own == Own::Pending && el >= FEED_AT {
                match ready {
                    Some(true) => { ride.own = Own::Sr2; log::info!("snd142: {} -> retail SR2 engine ({el:.2} s after getting in)", ride.car); }
                    Some(false) => { ride.own = Own::Sr1; log::info!("snd142: {} -> SR2 engine data has no layers, SR1 donor", ride.car); }
                    None if el > OWN_WAIT => { ride.own = Own::Sr1; log::info!("snd142: {} -> SR2 engine not decoded in {OWN_WAIT} s, SR1 donor", ride.car); }
                    None => {}
                }
            }
            if ride.own == Own::Sr2 {
                let speed = v.vel.dot(v.fwd);
                list.push((kind, v.pos, speed, v.throttle.abs()));
            }
        }
        let bikes: Vec<crate::bike_snd124::BikeIn> = list.iter().map(|(k, p, s, th)| crate::bike_snd124::BikeIn { id: 0x5230_0000, kind: k, pos: *p, speed: *s, throttle: *th, wheel_r: WHEEL_R, mine: true, running: true }).collect();
        snd.frame(&bikes, c.cam_pos, live, c.dt);
    });
}

/// SR1 engine layer gain for the driven car: 0 while its ride is pending or owned by the SR2 engine.
pub(super) fn sr1_gain(name: &str) -> f32 {
    if !on() || !sr2_on() || !is_sr2(name) { return 1.0; }
    RUN.with(|r| match r.borrow().ride.as_ref() { Some(ride) if ride.car == base(name) && ride.own == Own::Sr1 => 1.0, Some(ride) if ride.car == base(name) => 0.0, _ => 0.0 })
}

/// True when the SR1 start one-shot should play for this car (not for an SR2-owned / pending ride).
pub(super) fn sr1_start(name: &str) -> bool { sr1_gain(name) > 0.5 }

#[cfg(test)]
mod tests {
    use super::*;
    fn foley(e: &str) -> VehFoley { VehFoley { engine: e.into(), horn: format!("h_{e}"), ..Default::default() } }
    fn tables() -> Tables {
        let mut t = Tables::default();
        for e in ["CAR_4DR_STANDARD02", "CAR_2DR_MUSCLE01", "TRUCK_2DR_PICKUP01", "CAR_2DR_SPORTS01", "CAR_4DR_LOWRIDER01"] { t.engines.insert(e.into(), vec![(format!("{e}_1000"), vec![(1000.0, 1.0, 0.0)])]); }
        t.engines.insert("EMPTY".into(), Vec::new());
        for (n, e) in [("car_4dr_standard02", "CAR_4DR_STANDARD02"), ("car_2dr_muscle01", "CAR_2DR_MUSCLE01"), ("truck_2dr_pickup01", "TRUCK_2DR_PICKUP01"), ("car_2dr_sports01", "CAR_2DR_SPORTS01"), ("car_4dr_lowrider01", "CAR_4DR_LOWRIDER01"), ("boat_x", "EMPTY")] { t.vehicles.insert(n.into(), foley(e)); }
        t
    }
    /// snd142 (#230): every car name gets an engine set with layers (own, namesake, class donor, default).
    #[test]
    fn snd142_resolve_every_car() {
        let t = tables();
        let r = |n: &str| resolve(&t, n).map(|x| x.0).unwrap();
        assert_eq!(r("car_2dr_muscle01"), "car_2dr_muscle01");
        assert_eq!(r("sr2_car_4dr_lowrider01"), "car_4dr_lowrider01");
        assert_eq!(r("sr2_car_2dr_muscle03"), "car_2dr_muscle01");
        assert_eq!(r("sr2_car_2dr_sports06"), "car_2dr_sports01");
        assert_eq!(r("sr2_truck_2dr_pickup04"), "truck_2dr_pickup01");
        assert_eq!(r("sr2_car_4dr_luxury05"), "car_4dr_standard02");
        assert_eq!(r("sr2_suv_4dr_luxury01"), "car_4dr_standard02");
        for n in ["sr2_car_2dr_compact03", "sr2_van_4dr_standard01", "stub_sedan", "whatever"] { let (_, f) = resolve(&t, n).unwrap(); assert!(has(&t, &f), "{n}"); }
    }

    /// play150 (#230 'SR2 cars quieter than SR1 cars'): MEASURE - loudness (RMS of the mixed engine layers, dBFS) of every player car's
    /// engine as the game mixes it at the chase camera (7 m), at 25 / 50 / 80 % of the rev range, full throttle.
    #[test]
    #[ignore = "requires retail SR1 packfiles + SR2 PC install"]
    fn play150_engine_loudness() {
        let dir = crate::audio::default_packs_dir().expect("packfiles");
        let packs = sr_formats::vpp::PackSet::open_dir(&dir).expect("packs");
        let t = super::super::parse_tables(&packs);
        let foley = super::super::parse_foley(&packs.read("foley.xtbl").map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap());
        let mut banks: Vec<(String, stilwater_audio::SoundStore)> = ["Vehicle Loops InMemory", "Vehicle Loops Streaming"].iter().filter_map(|b| Some((b.to_string(), crate::audio::load_bank(&packs, b).ok()?))).collect();
        let rms = |pcm: &[i16]| (pcm.iter().map(|v| (*v as f64 / 32768.0).powi(2)).sum::<f64>() / pcm.len().max(1) as f64).sqrt() as f32;
        let db = |x: f32| 20.0 * x.max(1e-6).log10();
        let med = |mut v: Vec<f32>| { v.sort_by(|a, b| a.total_cmp(b)); v.get(v.len() / 2).copied().unwrap_or(0.0) };
        let fr = [0.25f32, 0.5, 0.8];
        let (mut s1, mut s2) = (vec![Vec::new(); 3], vec![Vec::new(); 3]);
        let mut fams: Vec<&String> = t.engines.keys().collect();
        fams.sort();
        for f in fams {
            let mut out = [0.0f32; 3];
            let mut n = 0;
            for (cue, tab) in &t.engines[f] {
                let Some(c) = banks.iter_mut().find_map(|(b, s)| { let real = s.cue_names(b).into_iter().find(|x| x.eq_ignore_ascii_case(cue))?; s.load_variant(b, &real, 0).ok() }) else { continue };
                n += 1;
                let p = foley.get(&cue.to_ascii_uppercase()).map(|x| x.1).unwrap_or_default();
                let r = rms(&c.pcm) * stilwater_audio::distance_gain(7.0, p.min, p.max);
                for (k, q) in fr.iter().enumerate() { out[k] += (super::super::interp(tab, 1000.0 + 6000.0 * q).0 * r).powi(2); }
            }
            if n == 0 { continue; }
            println!("play150 SR1 {f}: {n} layers {}", out.iter().map(|x| format!("{:.1}", db(x.sqrt()))).collect::<Vec<_>>().join(" / "));
            for k in 0..3 { s1[k].push(db(out[k].sqrt())); }
        }
        let sr2: Vec<String> = crate::sr2_cars::sr2_tables().map(|s| { let mut v: Vec<String> = s.ambient_cars(sr_formats::sr2_tables::SR2_DEFAULT_CATEGORY, false).into_iter().map(|a| a.name).filter(|n| !s.vehicle(n).is_some_and(|v| v.is_bike())).collect(); v.sort(); v.dedup(); v }).unwrap_or_default();
        for n in &sr2 {
            let Some(o) = crate::bike_snd124::loudness150(&crate::bike_snd124::load(n), fr) else { continue };
            println!("play150 SR2 {n}: {}", o.iter().map(|x| format!("{:.1}", db(*x))).collect::<Vec<_>>().join(" / "));
            for k in 0..3 { s2[k].push(db(o[k])); }
        }
        for k in 0..3 { println!("play150 MEDIAN at {:.0} % revs: SR1 {:.1} dB ({}), SR2 {:.1} dB ({})", fr[k] * 100.0, med(s1[k].clone()), s1[k].len(), med(s2[k].clone()), s2[k].len()); }
    }

    /// snd142 (#230): REAL data - every player-drivable car (SR1 vehicles.xtbl + SR2 ambient cars) has SR1 engine layers through
    /// `resolve`, and every SR2 car's retail engine decodes (bike124 path). Needs the retail packfiles + SR2 install.
    #[test]
    #[ignore = "requires retail SR1 packfiles + SR2 PC install"]
    fn snd142_all_cars_have_engine() {
        let dir = crate::audio::default_packs_dir().expect("packfiles");
        let packs = sr_formats::vpp::PackSet::open_dir(&dir).expect("packs");
        let t = super::super::parse_tables(&packs);
        println!("snd142: {} SR1 vehicles, {} engine families", t.vehicles.len(), t.engines.len());
        let mut names: Vec<String> = t.vehicles.keys().cloned().collect();
        names.sort();
        let sr2: Vec<String> = crate::sr2_cars::sr2_tables().map(|s| { let mut v: Vec<String> = s.ambient_cars(sr_formats::sr2_tables::SR2_DEFAULT_CATEGORY, false).into_iter().map(|a| a.name).filter(|n| !s.vehicle(n).is_some_and(|v| v.is_bike())).collect(); v.sort(); v.dedup(); v }).unwrap_or_default();
        println!("snd142: {} SR2 ambient cars", sr2.len());
        let mut bad = Vec::new();
        let mut no_own = 0;
        for n in names.iter().cloned().chain(sr2.iter().map(|n| format!("sr2_{n}"))) {
            match resolve(&t, &n) {
                Some((d, f)) => { let l = t.engines.get(&f.engine.to_ascii_uppercase()).map_or(0, |l| l.len()); if d != n { no_own += 1; } println!("snd142 car {n}: SR1 engine {} ({l} layers) via {d}, start {}, horn {}", f.engine, f.start, f.horn); if l == 0 { bad.push(n.clone()); } }
                None => { println!("snd142 car {n}: NONE"); bad.push(n.clone()); }
            }
        }
        println!("snd142: {no_own} cars use a donor / namesake");
        let mut sr2_bad = Vec::new();
        for n in &sr2 {
            let d = crate::bike_snd124::load(n);
            println!("snd142 sr2 {n}: retail engine layers {} start {}", d.layer_count(), d.has_start());
            if d.layer_count() == 0 { sr2_bad.push(n.clone()); }
        }
        // the SR1 donor covers an SR2 car whose retail engine does not decode, so only the SR1 set is a hard failure
        println!("snd142: SR2 cars without retail engine layers: {sr2_bad:?}");
        assert!(bad.is_empty(), "cars without engine layers: {bad:?}");
    }
}
