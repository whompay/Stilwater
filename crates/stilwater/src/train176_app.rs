// SPDX-License-Identifier: Apache-2.0
//! fix176 TRAIN176 (#252): "ride the train" at the 8 El stations (child of app.rs).
//!
//! RETAIL (VERIFIED): 8 ticket points per station in sr_city.bbcity (record 0x1D8, points at +72 step 48: position + 3x3), trigger box
//! +-0.8 m x 0..10 m (sub_8212C7A0), prompt HUD_RIDE_TRAIN 'ride the train', screen TRAIN_TITLE 'STILWATER TRANSIT DEPOT', fare $100
//! flat (global 0x827AF5C8 = 100), travel time in game minutes per direction from train_stations.xtbl, 'Do you wish to purchase this
//! ride for %s?', 'You are already at this station!', 'You do not have enough money to purchase this trip.', SFX_TRAIN_PULLAWAY_1.
//! OURS: a list instead of the retail map screen, black fade with the pull-away sound for the ride, the shorter direction (GUESSED),
//! not during a mission / activity (GUESSED).

use std::cell::RefCell;
use std::collections::HashSet;

use glam::Vec3;
use winit::keyboard::KeyCode;

const FARE: i64 = 100;
const TITLE: &str = "STILWATER TRANSIT DEPOT";
const FADE: f32 = 0.6;
const HOLD: f32 = 2.6;

struct Station {
    tag: &'static str,
    name: &'static str,
    pts: Vec<(Vec3, f32)>,
    /// minutes to station tag (shorter way round)
    time: Vec<(String, f32)>,
}

const NAMES: [(&str, &str); 8] = [
    ("EL_ARENA", "Arena Station"),
    ("EL_BARRIO", "Barrio Station"),
    ("EL_SAINTS_ROW", "Saint's Row Station"),
    ("EL_SUBURBS", "Suburbs Station"),
    ("EL_DOCKS", "Docks Station"),
    ("EL_DOWNTOWN_A", "Downtown Station"),
    ("EL_DOWNTOWN_B", "Business District Station"),
    ("EL_MUSEUM", "Museum Station"),
];

fn parse(city: &[u8], times: &str) -> Vec<Station> {
    const END: usize = 0x2C7D68;
    let f = |o: usize| city.get(o..o + 4).map(|b| f32::from_be_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(0.0);
    let n = city.get(END + 0x18..END + 0x1C).map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]])) as usize;
    let tag = |x: &str, t: &str| -> Option<String> { let a = x.find(&format!("<{t}>"))? + t.len() + 2; Some(x[a..a + x[a..].find('<')?].trim().to_string()) };
    let mut out = Vec::new();
    for k in 0..n.min(64) {
        let r = END + 0x1C + k * 0x1D8;
        let Some(nb) = city.get(r..r + 32) else { break };
        let nm = String::from_utf8_lossy(nb.split(|&b| b == 0).next().unwrap_or(&[])).into_owned();
        let Some(&(t, name)) = NAMES.iter().find(|x| x.0 == nm) else { continue };
        let pts = (0..8).map(|j| {
            let o = r + 72 + 48 * j;
            // third matrix row = forward (engine x mirrored); facing 0 = -Z
            (Vec3::new(-f(o), f(o + 4), f(o + 8)), f(o + 36).atan2(-f(o + 44)))
        }).collect();
        let mut time = Vec::new();
        for s in times.split("<Train_Station>").skip(1) {
            if !s.trim_start().starts_with(&format!("<Name>{t}<")) { continue; }
            for e in s.split("<Time_To_Station>").skip(1) {
                if let (Some(to), Some(a), Some(b)) = (tag(e, "Station"), tag(e, "Time_CW").and_then(|v| v.parse::<f32>().ok()), tag(e, "Time_CCW").and_then(|v| v.parse::<f32>().ok())) { time.push((to, a.min(b))); }
            }
        }
        out.push(Station { tag: t, name, pts, time });
    }
    out
}

#[derive(Default)]
struct St {
    load: bool,
    rx: Option<std::sync::mpsc::Receiver<Vec<Station>>>,
    stations: Vec<Station>,
    prev: HashSet<KeyCode>,
    near: Option<usize>,
    menu: Option<usize>,
    msg: Option<(&'static str, f32)>,
    /// (from, to, seconds, moved)
    ride: Option<(usize, usize, f32, bool)>,
    qa: (f32, u32),
}

thread_local! { static ST: RefCell<St> = RefCell::new(St::default()); }

/// Menu open or on the train: the player gets no keys.
pub(super) fn busy() -> bool { crate::train176::on() && ST.with(|s| { let s = s.borrow(); s.menu.is_some() || s.ride.is_some() }) }

fn rows(st: &St, i: usize) -> Vec<String> {
    st.stations.iter().enumerate().map(|(k, s)| {
        if k == i { return format!("YOU ARE HERE - {}", s.name); }
        let m = st.stations[i].time.iter().find(|t| t.0 == s.tag).map_or(0.0, |t| t.1) as i32;
        format!("TRAVEL TIME {}:{:02}   ${FARE} - {}", m / 60, m % 60, s.name)
    }).collect()
}

impl super::Running {
    pub(super) fn train176_station(&mut self, dt: f32, cinematic: bool) {
        if !crate::train176::on() { return; }
        ST.with(|s| {
            let mut st = std::mem::take(&mut *s.borrow_mut());
            self.train176_inner(&mut st, dt.clamp(0.0, 0.1), cinematic);
            st.prev = self.keys.clone();
            *s.borrow_mut() = st;
        });
    }

    fn train176_inner(&mut self, st: &mut St, dt: f32, cinematic: bool) {
        if !st.load {
            st.load = true;
            let Some(dir) = self.packs_dir143.clone() else { return };
            let (tx, rx) = std::sync::mpsc::channel();
            st.rx = Some(rx);
            std::thread::Builder::new().name("train176st".into()).spawn(move || {
                let Ok(p) = sr_formats::vpp::PackSet::open_dir(&dir) else { return };
                if let (Ok(c), Ok(t)) = (p.read("sr_city.bbcity_xbox2"), p.read("train_stations.xtbl")) { tx.send(parse(&c, &String::from_utf8_lossy(&t))).ok(); }
            }).ok();
        }
        if let Some(v) = st.rx.as_ref().and_then(|r| r.try_recv().ok()) {
            log::info!("train176: {} stations: {:?}", v.len(), v.iter().map(|s| (s.tag, s.pts[0].0, s.time.len())).collect::<Vec<_>>());
            st.stations = v;
            st.rx = None;
        }
        if let Some(m) = st.msg.as_mut() { m.1 -= dt; if m.1 <= 0.0 { st.msg = None; } }
        if let Some((from, to, t, moved)) = st.ride {
            let t = t + dt;
            let mut done = moved;
            let mut clock = t;
            if !moved && t >= FADE {
                done = true;
                let (p, yaw) = st.stations[to].pts[0];
                self.player.place(p + Vec3::Y * 0.1, yaw);
                self.camera.yaw_deg = yaw.to_degrees();
                self.camera.pitch_deg = -8.0;
                let m = st.stations[from].time.iter().find(|x| x.0 == st.stations[to].tag).map_or(0.0, |x| x.1);
                self.step_time(m / 60.0);
                log::info!("train176: rode {} -> {} ({m:.0} min, ${FARE})", st.stations[from].tag, st.stations[to].tag);
            }
            // stay black until the station is there (at most 8 s)
            if moved && t >= HOLD && t < 8.0 && !(self.world.settled_here147(self.camera.pos) && self.player.on_ground()) { clock = HOLD; st.ride = Some((from, to, t, true)); }
            else if moved && t >= HOLD && t < 8.0 { clock = 8.0; }
            let _ = clock;
            st.ride = if clock >= 8.0 + FADE { None } else { Some((from, to, if clock >= 8.0 { clock } else { t }, done)) };
            return;
        }
        st.near = None;
        if std::env::var("STILWATER_TRAIN176_STQA").is_ok() { self.train176_qa(st, dt); }
        if cinematic || self.mission.active() || !self.player.active || self.player.in_vehicle() || self.bikes.riding() || self.helis.flying() || self.combat.ctl.health.health.is_dead() || self.shops.menu_open() { st.menu = None; return; }
        let me = self.player.position();
        st.near = st.stations.iter().position(|s| s.pts.iter().any(|(p, _)| (me.x - p.x).abs() < 0.8 && (me.z - p.z).abs() < 0.8 && me.y > p.y - 1.0 && me.y < p.y + 10.0));
        let Some(i) = st.near else { st.menu = None; return };
        let keys = self.keys.clone();
        let hit = |k: KeyCode| keys.contains(&k) && !st.prev.contains(&k);
        let pad = self.pad.pad.last();
        let e = hit(KeyCode::KeyE);
        let Some(sel) = st.menu else {
            if e { st.menu = Some((i + 1) % st.stations.len()); crate::sfx::play_ui("SYS_MENU_SELECT"); }
            return;
        };
        let n = st.stations.len();
        let sel = if hit(KeyCode::KeyW) || hit(KeyCode::ArrowUp) { (sel + n - 1) % n } else if hit(KeyCode::KeyS) || hit(KeyCode::ArrowDown) { (sel + 1) % n } else { sel };
        st.menu = Some(sel);
        if hit(KeyCode::Backspace) || hit(KeyCode::KeyQ) { st.menu = None; return; }
        if e || hit(KeyCode::Enter) || hit(KeyCode::Space) || pad.pressed & crate::input_device::A != 0 {
            if sel == i { st.msg = Some(("You are already at this station!", 3.0)); }
            else if self.combat.ctl.wallet.cash < FARE { st.msg = Some(("You do not have enough money to purchase this trip.", 3.0)); }
            else {
                self.combat.ctl.wallet.remove(FARE);
                crate::sfx::play("SFX_TRAIN_PULLAWAY_1", None, 1.0);
                st.menu = None;
                st.ride = Some((i, sel, 0.0, false));
            }
        }
    }

    /// QA: STILWATER_TRAIN176_STQA=<from>,<to> (station numbers of NAMES order in the file): to the platform at 1 s, menu at 9 s, ride at 11 s.
    fn train176_qa(&mut self, st: &mut St, dt: f32) {
        if st.stations.is_empty() || !self.player.active { return; }
        let v: Vec<usize> = std::env::var("STILWATER_TRAIN176_STQA").unwrap_or_default().split(',').filter_map(|x| x.trim().parse().ok()).collect();
        let (Some(&a), Some(&b)) = (v.first(), v.get(1)) else { return };
        st.qa.0 += dt;
        let step = st.qa.1;
        self.keys.remove(&KeyCode::KeyE);
        match step {
            0 if st.qa.0 > 1.0 => {
                let (p, yaw) = st.stations[a].pts[0];
                self.player.place(p + Vec3::Y * 0.1, yaw);
                self.combat.ctl.wallet.cash = self.combat.ctl.wallet.cash.max(500);
                log::info!("train176 qa: at {} {p:.1}", st.stations[a].tag);
                st.qa.1 = 1;
            }
            1 if st.qa.0 > 9.0 => { self.keys.insert(KeyCode::KeyE); st.prev.remove(&KeyCode::KeyE); st.qa.1 = 2; }
            2 if st.qa.0 > 11.0 => { st.menu = st.menu.map(|_| b); self.keys.insert(KeyCode::KeyE); st.prev.remove(&KeyCode::KeyE); st.qa.1 = 3; }
            _ => {}
        }
    }
}

pub(super) fn hud(h: &mut crate::mission::hud::MissionHud) {
    if !crate::train176::on() { return; }
    ST.with(|s| {
        let st = s.borrow();
        if let Some((_, _, t, _)) = st.ride {
            h.fade = if t < FADE { t / FADE } else if t < 8.0 { 1.0 } else { 1.0 - ((t - 8.0) / FADE).min(1.0) };
            h.prompt = None;
            return;
        }
        let Some(i) = st.near else { return };
        if let Some(sel) = st.menu {
            h.look174 = Some(crate::mission::hud::LookHud174 { menu: Some((TITLE.into(), rows(&st, i), sel)), train176: true, ..Default::default() });
            h.prompt = st.msg.map(|m| m.0.to_string());
        } else {
            h.prompt = Some("Press E to ride the train".into());
        }
    });
}
