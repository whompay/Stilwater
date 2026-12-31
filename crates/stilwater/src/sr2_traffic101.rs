// SPDX-License-Identifier: Apache-2.0
//! traffic101 (s101, USER: "make the SR2 world more alive like the original Saints Row 2, a decent amount of vehicles"):
//! helpers for sr2_traffic77.rs (included there with #[path], no main.rs line):
//! - retail per-area vehicle mix: district the camera is in (sr2_amb87 navpoint vote, GUESSED lookup) -> retail
//!   spawn_info_categories.xtbl category (same names; aliases GUESSED) -> Sr2Tables::ambient_cars weights + CarDay/CarNight;
//! - many more car kinds: the union of every live category's road cars, loaded in the background (traffic83 loader);
//! - budgets x Traffic Density (sr2_density101 API, dens101) and Vehicle Draw Distance;
//! - parked kinds = retail _veh ParkingSpawn.
//! STILWATER_TRAFFIC101 default ON (=0 = traffic77/82/83 behaviour). STILWATER_TRAFFIC101_N="moving,parked" base budget at 100 %
//! density (36,20, GUESSED), _KINDS=n kinds loaded (32), _PHYS=m physics radius (70), STILWATER_TRAFFIC101_JUNC=0 no right-of-way.

use std::collections::HashMap;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_TRAFFIC101").map_or(true, |v| v.trim() != "0"))
}
/// junction right-of-way (path-conflict yield), =0 off
pub(crate) fn junc_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on() && std::env::var("STILWATER_TRAFFIC101_JUNC").map_or(true, |v| v.trim() != "0"))
}

/// traf103 (s103): deadlock-free junction right-of-way (strict frozen priority, a car inside the conflict clears it,
/// stalled-chain pass token). STILWATER_TRAF103 default ON, =0 = traffic101 yield rule + breaker.
pub(crate) fn t103() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_TRAF103").map_or(true, |v| v.trim() != "0"))
}

fn env_f(name: &str) -> Option<Vec<f32>> {
    std::env::var(name).ok().map(|v| v.split(',').filter_map(|x| x.trim().parse().ok()).collect())
}

/// (moving, parked) at 100 % Traffic Density (GUESSED: retail SR2 downtown noon shows ~10-20 moving cars in view).
pub(crate) fn base_budget() -> (f32, f32) {
    static V: std::sync::OnceLock<(f32, f32)> = std::sync::OnceLock::new();
    *V.get_or_init(|| env_f("STILWATER_TRAFFIC101_N").filter(|v| v.len() == 2).map(|v| (v[0], v[1])).unwrap_or((36.0, 20.0)))
}
pub(crate) fn n_kinds() -> usize { env_f("STILWATER_TRAFFIC101_KINDS").and_then(|v| v.first().copied()).map(|x| x as usize).unwrap_or(32) }
/// moving cars closer than this to the player are full physics; farther ones are kinematic lane followers (GUESSED 70 m).
pub(crate) fn phys_m() -> f32 {
    static V: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *V.get_or_init(|| env_f("STILWATER_TRAFFIC101_PHYS").and_then(|v| v.first().copied()).unwrap_or(70.0))
}

/// Traffic Density (dens101 sr2_density101::traffic_scale, eased; 1.0 = retail).
pub(crate) fn scale() -> f32 { crate::sr2_density101::traffic_scale() } // coord101: dens101 API
/// Vehicle Draw Distance (m; dens101 sr2_density101::car_draw_m, INFINITY when off).
pub(crate) fn draw_m() -> f32 { crate::sr2_density101::car_draw_m() } // coord101: dens101 API

/// retail district (amb87 DistrictAmbience name) -> spawn_info_categories category name. Same name when it exists
/// (Downtown, Barrio, Chinatown, Saints Row, Airport, Red Light, Truck Yard, Museum, High End Retail, Projects, Apartments,
/// Suburbs Expansion, Arena, ...), aliases GUESSED, else Default Spawn (Sr2Tables::category_for_sr1 handles 'live' check).
pub(crate) fn category_of(district: Option<&str>) -> String {
    let Some(t) = crate::sr2_cars::sr2_tables() else { return sr_formats::sr2_tables::SR2_DEFAULT_CATEGORY.to_string() };
    let Some(d) = district else { return sr_formats::sr2_tables::SR2_DEFAULT_CATEGORY.to_string() };
    let alias = match d.to_ascii_lowercase().as_str() {
        "docks and warehouses" => "Docks", // GUESSED
        "hotels and marina" => "Hotels", // GUESSED
        "nuclear power plant" => "Nuke", // GUESSED
        "factories" => "Factory", // GUESSED
        "trailer park" => "Trailer Park",
        _ => d,
    };
    let live = |c: &&sr_formats::sr2_tables::Sr2SpawnCategory| c.groups.iter().any(|g| g.day_chance > 0.0 || g.night_chance > 0.0);
    for n in [alias, d] {
        if let Some(c) = t.categories.iter().filter(live).find(|c| c.name.eq_ignore_ascii_case(n)) { return c.name.clone(); }
    }
    // prefix match ("Docks" vs "Docks And Warehouses", "Factory" vs "Factories")
    let first = d.split_whitespace().next().unwrap_or(d).to_ascii_lowercase();
    let stem = first.trim_end_matches('s').trim_end_matches("ie").to_string();
    if stem.len() >= 4 && let Some(c) = t.categories.iter().filter(live).find(|c| c.name.to_ascii_lowercase().starts_with(&stem)) { return c.name.clone(); }
    t.category_for_sr1(d).to_string()
}

fn usable(t: &sr_formats::sr2_tables::Sr2Tables, name: &str) -> bool {
    !name.starts_with("sp_") && !t.vehicle(name).is_some_and(|v| v.is_bike()) // as sr2cars42: no sp_* (bus variant parts), no bikes (own sim)
}

/// A city street category (not MP maps, test, activity, underground, ocean, start-up categories: VERIFIED names in 12721 log).
fn city_cat(n: &str) -> bool {
    let l = n.to_ascii_lowercase();
    !["mp -", "test", "art test", "start spawn", "activity", "sh -", "underground", "ocean"].iter().any(|p| l.starts_with(p))
}

/// Car kinds to load (names), most common first: the old traffic77 set (Default Spawn) first, then the union of every live
/// category's day+night road cars by summed share.
pub(crate) fn kind_names() -> Vec<String> {
    let mut names: Vec<String> = crate::sr2_cars::ambient_names().into_iter().filter(|n| !n.starts_with("stub_")).collect();
    names.truncate(6);
    let Some(t) = crate::sr2_cars::sr2_tables() else { return names };
    let mut acc: HashMap<String, f32> = HashMap::new();
    for c in t.categories.iter().filter(|c| city_cat(&c.name)) {
        for night in [false, true] {
            for a in t.ambient_cars(&c.name, night) {
                if usable(t, &a.name) { *acc.entry(a.name.clone()).or_default() += a.weight; }
            }
        }
    }
    let mut v: Vec<(String, f32)> = acc.into_iter().collect();
    v.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    for (n, _) in v { if !names.iter().any(|x| x.eq_ignore_ascii_case(&n)) { names.push(n); } }
    names.truncate(n_kinds().max(1));
    names
}

/// The retail mix of one area.
#[derive(Clone, Debug, Default)]
pub(crate) struct Mix {
    pub cat: String,
    pub night: bool,
    /// (car name lower-case, share)
    pub w: Vec<(String, f32)>,
    /// area car density factor (CarDay / CarNight relative to Default Spawn day, GUESSED meaning), 0.25..1.5
    pub k: f32,
}

pub(crate) fn mix(cat: &str, night: bool) -> Mix {
    let Some(t) = crate::sr2_cars::sr2_tables() else { return Mix { cat: cat.into(), night, w: Vec::new(), k: 1.0 } };
    let w: Vec<(String, f32)> = t.ambient_cars(cat, night).into_iter().filter(|a| usable(t, &a.name)).map(|a| (a.name.to_ascii_lowercase(), a.weight)).collect();
    let base = t.category(sr_formats::sr2_tables::SR2_DEFAULT_CATEGORY).map(|c| c.car_day).filter(|x| *x > 0.0);
    let own = t.category(cat).map(|c| if night { c.car_night } else { c.car_day });
    let k = match (own, base) { (Some(o), Some(b)) if o > 0.0 => (o / b).clamp(0.25, 1.5), _ => 1.0 };
    Mix { cat: cat.into(), night, w, k }
}

/// One-time log of every category (name, CarDay/CarNight, ParkingSpawn kinds) for the notes.
pub(crate) fn log_tables() {
    let Some(t) = crate::sr2_cars::sr2_tables() else { return };
    for c in &t.categories {
        let live = c.groups.iter().filter(|g| g.day_chance > 0.0 || g.night_chance > 0.0).count();
        if live == 0 { continue; }
        let m = mix(&c.name, false);
        let top: Vec<String> = m.w.iter().take(6).map(|(n, w)| format!("{n}:{w:.2}")).collect();
        log::info!("traffic101 table: category '{}' CarDay {:.2} CarNight {:.2} PedDay {:.2} live groups {live} k {:.2} cars {} top [{}]", c.name, c.car_day, c.car_night, c.ped_day, m.k, m.w.len(), top.join(" "));
    }
}

/// retail _veh ParkingSpawn (cars allowed as parked cars). Unknown name = true.
pub(crate) fn parking_ok(name: &str) -> bool {
    crate::sr2_cars::sr2_tables().and_then(|t| t.vehicle(name)).is_none_or(|v| v.parking_spawn)
}

/// Snapshot of a moving car for the junction right-of-way test.
pub(crate) struct Snap {
    pub uid: u32,
    pub pos: glam::Vec3,
    pub speed: f32,
    /// path points ahead (every ~2 m, up to ~30 m) with distance along the path
    pub ahead: Vec<(glam::Vec3, f32)>,
    /// traf103: frozen priority (estimated arrival time at the first conflict, counted down with dt; lower = first; player -1e9)
    pub rank: f32,
    /// traf103: holds the pass token (ignores right-of-way, the follow corridor still stops it)
    pub go: bool,
}

/// Path points ahead of `pos` on `path` from index `ri`: sampled every `step` m up to `len` m: (point, distance from pos).
pub(crate) fn sample_ahead(path: &[glam::Vec3], ri: usize, pos: glam::Vec3, len: f32, step: f32) -> Vec<(glam::Vec3, f32)> {
    let mut out = Vec::new();
    if path.len() < 2 { return out; }
    let flat = |v: glam::Vec3| glam::Vec3::new(v.x, 0.0, v.z);
    let mut prev = flat(pos);
    let mut s = 0.0f32;
    let mut next_s = step;
    for k in (ri + 1).min(path.len() - 1)..path.len() {
        let q = flat(path[k]);
        let seg = prev.distance(q);
        while seg > 1e-3 && next_s <= s + seg && next_s <= len {
            out.push((prev.lerp(q, (next_s - s) / seg), next_s));
            next_s += step;
        }
        s += seg;
        prev = q;
        if s >= len { break; }
    }
    out
}

/// Right-of-way: distance along my path (m) where I must stop for a car with priority, or None.
/// Conflict = a point of my path ahead within 2.2 m of a point of the other car's path ahead (or its body), not oncoming
/// (segments anti-parallel = the other side of the road) and not the car right ahead in my lane (the follow corridor does that).
/// Priority: earlier arrival at the conflict (distance / max(speed, 2 m/s)), ties by lower uid; a car already within 3 m
/// of the conflict always has it. GUESSED (no retail traffic-light / junction data decoded).
pub(crate) fn yield_at(me: &Snap, others: &[Snap]) -> Option<f32> {
    let mut best: Option<f32> = None;
    if me.ahead.len() < 2 { return None; }
    let flat = |v: glam::Vec3| glam::Vec3::new(v.x, 0.0, v.z);
    let my_fwd = (me.ahead[0].0 - flat(me.pos)).normalize_or_zero();
    let my_side = glam::Vec3::Y.cross(my_fwd);
    let reach = me.ahead.last().map(|a| a.1).unwrap_or(0.0) + 35.0;
    for o in others {
        if o.uid == me.uid || flat(o.pos - me.pos).length() > reach || (o.pos.y - me.pos.y).abs() > 4.0 { continue; }
        let mut pts: Vec<(glam::Vec3, f32)> = Vec::with_capacity(o.ahead.len() + 1);
        pts.push((flat(o.pos), 0.0));
        pts.extend(o.ahead.iter().map(|(p, s)| (*p, *s)));
        'mine: for (i, (p, s_me)) in me.ahead.iter().enumerate() {
            let dir_me = if i + 1 < me.ahead.len() { me.ahead[i + 1].0 - *p } else { *p - me.ahead[i.saturating_sub(1)].0 }.normalize_or_zero();
            for (j, (q, s_o)) in pts.iter().enumerate() {
                if p.distance(*q) > 2.2 { continue; }
                let dir_o = if j + 1 < pts.len() { pts[j + 1].0 - *q } else if j > 0 { *q - pts[j - 1].0 } else { glam::Vec3::ZERO }.normalize_or_zero();
                let dot = dir_me.dot(dir_o);
                if dot < -0.7 { continue; } // oncoming lane
                // same heading and the other car in my lane (ahead or behind) = the follow corridor's job, not a junction conflict
                if dot > 0.8 { let d = flat(o.pos - me.pos); if d.dot(my_side).abs() < 2.0 { continue; } }
                let t_me = s_me / me.speed.max(2.0);
                let t_o = s_o / o.speed.max(2.0);
                let theirs = *s_o < 3.0 || t_o + 0.3 < t_me || ((t_o - t_me).abs() <= 0.3 && o.uid < me.uid);
                if theirs && *s_me > 1.0 { best = Some(best.map_or(*s_me, |b: f32| b.min(*s_me))); }
                break 'mine;
            }
        }
    }
    best
}

/// traf103 result for one car: stop distance along my path, the car I yield to, distance to my nearest conflict (any).
pub(crate) struct Y103 { pub stop: Option<f32>, pub to: Option<u32>, pub first: Option<f32> }

/// traf103: conflict between my path ahead and the other car (body + path ahead): (my distance, its distance), first along MY path.
fn conflict103(me: &Snap, o: &Snap) -> Option<(f32, f32)> {
    let flat = |v: glam::Vec3| glam::Vec3::new(v.x, 0.0, v.z);
    let my_fwd = (me.ahead[0].0 - flat(me.pos)).normalize_or_zero();
    let my_side = glam::Vec3::Y.cross(my_fwd);
    let mut pts: Vec<(glam::Vec3, f32)> = Vec::with_capacity(o.ahead.len() + 1);
    pts.push((flat(o.pos), 0.0));
    pts.extend(o.ahead.iter().map(|(p, s)| (*p, *s)));
    for (i, (p, s_me)) in me.ahead.iter().enumerate() {
        let dir_me = if i + 1 < me.ahead.len() { me.ahead[i + 1].0 - *p } else { *p - me.ahead[i.saturating_sub(1)].0 }.normalize_or_zero();
        for (j, (q, s_o)) in pts.iter().enumerate() {
            if p.distance(*q) > 2.2 { continue; }
            let dir_o = if j + 1 < pts.len() { pts[j + 1].0 - *q } else if j > 0 { *q - pts[j - 1].0 } else { glam::Vec3::ZERO }.normalize_or_zero();
            let dot = dir_me.dot(dir_o);
            if dot < -0.7 { return None; } // oncoming lane
            if dot > 0.8 { let d = flat(o.pos - me.pos); if d.dot(my_side).abs() < 2.0 { return None; } } // same lane = follow corridor
            return Some((*s_me, *s_o));
        }
    }
    None
}

/// traf103: right-of-way without deadlocks (GUESSED rules, no retail junction / traffic-light data decoded):
/// - priority = frozen rank (ETA at the conflict when first seen, counted down; strict order with uid ties => no priority cycles);
/// - a car whose body is already at the conflict (< 3 m) blocks it: others stop (physical);
/// - a car already inside its conflict (< 3.5 m) never yields for priority - it clears the junction (no 'both wait');
/// - both at the conflict: the higher rank goes;
/// - a car holding the pass token (stalled chain > 5 s, see traffic77) ignores right-of-way; the follow corridor still stops it.
pub(crate) fn yield103(me: &Snap, others: &[Snap]) -> Y103 {
    let mut r = Y103 { stop: None, to: None, first: None };
    if me.ahead.len() < 2 { return r; }
    let flat = |v: glam::Vec3| glam::Vec3::new(v.x, 0.0, v.z);
    let reach = me.ahead.last().map(|a| a.1).unwrap_or(0.0) + 35.0;
    let before = |a: &Snap, b: &Snap| a.rank < b.rank || (a.rank == b.rank && a.uid < b.uid);
    for o in others {
        if o.uid == me.uid || flat(o.pos - me.pos).length() > reach || (o.pos.y - me.pos.y).abs() > 4.0 { continue; }
        let Some((s_me, s_o)) = conflict103(me, o) else { continue };
        r.first = Some(r.first.map_or(s_me, |f: f32| f.min(s_me)));
        if me.go { continue; }
        let o_at = s_o < 3.0;
        let me_in = s_me < 3.5;
        let theirs = if o_at && me_in { before(o, me) } else if o_at { true } else if me_in { false } else { o.go || before(o, me) };
        if theirs && s_me > 1.0 && r.stop.is_none_or(|b| s_me < b) { r.stop = Some(s_me); r.to = Some(o.uid); }
    }
    r
}
