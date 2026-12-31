// SPDX-License-Identifier: Apache-2.0
//! sr2play55: SR2-mode start switch + QA harness (SR2 mode only; SR1 qa_live is not used there).
//! STILWATER_SR2_MAP=1 opens 'map sr2' at start. With STILWATER_QA_LIVE=<secs> (offscreen renderer)
//! a screenshot `out/<STILWATER_QA_TAG>_NN.png` every STILWATER_QA_EVERY s, then exit.
//! STILWATER_SR2_QA_ROUTE = stand | walk | spin | fly | creator (scripted keys / camera).

use std::collections::HashSet;
thread_local! { static SEQ70: std::cell::RefCell<std::collections::HashMap<usize, (usize, f32, f32)>> = Default::default(); } // story70: goto chain progress (item -> index, best dist, since)
use winit::keyboard::KeyCode;

#[derive(Default)]
pub(crate) struct Qa {
    tried: bool,
    t: f32,
    next: f32,
    n: u32,
    pending: Option<String>,
    started: bool,
    step: u32,
    creator_t61: Option<f32>, // qa61: QA clock when the creator opened / closed (anchors 'c' / 'g' in QA_KEYS61)
    game_t61: Option<f32>,
    done61: Vec<usize>,
    play_t61: Option<f32>,
}

fn live_secs() -> Option<f32> { if crate::envc146::on() { static C146: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new(); return *C146.get_or_init(live_secs_raw146); } live_secs_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn live_secs_raw146() -> Option<f32> {
    std::env::var("STILWATER_QA_LIVE").ok().and_then(|v| v.trim().parse().ok())
}

impl Qa {
    /// true once if STILWATER_SR2_MAP=1.
    pub(crate) fn want_auto_start(&mut self) -> bool {
        if self.tried { return false; }
        self.tried = true;
        std::env::var("STILWATER_SR2_MAP").is_ok_and(|v| v.trim() == "1")
    }

    /// QA harness renderer is offscreen (STILWATER_QA_LIVE set).
    pub(crate) fn offscreen(&self) -> bool {
        std::env::var_os("STILWATER_QA_LIVE").is_some() && !sr_render::qa_win95() // flicker95: QA_WIN95 = real window
    }

    pub(crate) fn capture_label(&mut self) -> Option<String> {
        self.pending.take()
    }

    /// Scripted input for this frame. True = the QA run is over (exit).
    pub(crate) fn frame(&mut self, map: &mut crate::sr2_map::WalkMap, keys: &mut HashSet<KeyCode>, dt: f32) -> bool {
        let Some(total) = live_secs() else { return false };
        // wait for the SR2 player body before the clock starts (max 20 s)
        if !self.started {
            self.t += dt;
            if !map.player.ready() && self.t < 20. { return false; }
            self.started = true;
            self.t = 0.;
            let every: f32 = std::env::var("STILWATER_QA_EVERY").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(3.);
            self.next = every.min(1.);
            log::info!("sr2play55 QA: start (body ready {}), {total} s, every {every} s", map.player.ready());
        }
        self.t += dt;
        let t = self.t;
        let route = std::env::var("STILWATER_SR2_QA_ROUTE").unwrap_or_else(|_| "stand".into());
        let hold = |keys: &mut HashSet<KeyCode>, k: KeyCode, on: bool| { if on { keys.insert(k); } else { keys.remove(&k); } };
        match route.trim() {
            "walk" => {
                // jog 2-6 s, sprint 6-10 s, walk (Alt) 10-13 s, then stand; jump at 14 s
                hold(keys, KeyCode::KeyW, (2. ..13.).contains(&t));
                hold(keys, KeyCode::ShiftLeft, (6. ..10.).contains(&t));
                hold(keys, KeyCode::AltLeft, (10. ..13.).contains(&t));
                hold(keys, KeyCode::Space, (14. ..14.2).contains(&t));
                // turn left a little while jogging (camera), the body follows
                if (4. ..5.).contains(&t) { map.camera.rotate(40. * dt, 0.); }
            }
            "creator" => {
                // F2, then retail option changes on every tab, Enter = save
                const STEPS: [(f32, &[KeyCode]); 12] = [
                    (1.0, &[KeyCode::F2]),
                    (3.0, &[KeyCode::ArrowDown, KeyCode::ArrowRight]),                       // race -> black
                    (5.0, &[KeyCode::ArrowDown, KeyCode::ArrowRight, KeyCode::ArrowRight, KeyCode::ArrowRight]), // skin
                    (7.0, &[KeyCode::ArrowDown, KeyCode::ArrowRight, KeyCode::ArrowRight, KeyCode::ArrowRight]), // body fat +0.3
                    (9.0, &[KeyCode::ArrowDown, KeyCode::ArrowRight, KeyCode::ArrowRight, KeyCode::ArrowRight, KeyCode::ArrowRight, KeyCode::ArrowRight]), // muscle
                    (11.0, &[KeyCode::KeyE, KeyCode::ArrowDown, KeyCode::ArrowDown, KeyCode::ArrowDown, KeyCode::ArrowLeft, KeyCode::ArrowLeft, KeyCode::ArrowLeft, KeyCode::ArrowLeft]), // face tab
                    (14.0, &[KeyCode::KeyE, KeyCode::ArrowRight, KeyCode::ArrowRight, KeyCode::ArrowRight]), // hair style
                    (16.0, &[KeyCode::ArrowDown, KeyCode::ArrowRight, KeyCode::ArrowRight, KeyCode::ArrowRight, KeyCode::ArrowRight]), // hair colour
                    (18.0, &[KeyCode::ArrowDown, KeyCode::ArrowDown, KeyCode::ArrowRight, KeyCode::ArrowRight]), // facial hair
                    (20.0, &[KeyCode::KeyE, KeyCode::ArrowRight, KeyCode::ArrowRight]), // headwear
                    (22.0, &[KeyCode::ArrowDown, KeyCode::ArrowDown, KeyCode::ArrowRight, KeyCode::ArrowRight, KeyCode::ArrowRight]), // coat
                    (25.0, &[KeyCode::Enter]),
                ];
                let female = std::env::var("STILWATER_SR2_QA_FEMALE").is_ok_and(|v| v.trim() == "1");
                if female && self.step >= 1 && self.step < 100 && t > 2.0 { self.step += 100; map.key(KeyCode::ArrowRight); log::info!("sr2play55 QA creator: gender -> female"); } // gender -> female first (after F2; was never hit: step is 1 by then)
                for (i, (at, ks)) in STEPS.iter().enumerate() {
                    let i = i as u32 + 1;
                    if t >= *at && (self.step % 100) < i {
                        self.step = (self.step / 100) * 100 + i;
                        for k in ks.iter() { map.key(*k); }
                        log::info!("sr2play55 QA creator step {i} at {t:.1} s keys {ks:?}");
                    }
                }
            }
            "spin" => { map.camera.rotate(36. * dt, 0.); }
            "fly" => {
                if self.step == 0 && t > 1. { self.step = 1; map.key(KeyCode::KeyV); }
                hold(keys, KeyCode::KeyW, (2. ..6.).contains(&t));
                hold(keys, KeyCode::Space, (2. ..4.).contains(&t));
                if (6. ..8.).contains(&t) { map.camera.rotate(90. * dt, 0.); }
                if self.step == 1 && t > 9. { self.step = 2; map.key(KeyCode::KeyV); } // land = walk again
            }
            _ => {}
        }
        // story75 AUTOESC75: STILWATER_QA_AUTOESC75=<s> - a retail tutorial popup up for <s> s -> tap Esc (re-tap every <s> s), like the
        // user closes it; a fixed key timeline can not know when a popup comes (8784: melee popup froze the world for most of the run).
        if let Some(w) = std::env::var("STILWATER_QA_AUTOESC75").ok().and_then(|v| v.trim().parse::<f32>().ok()) {
            thread_local! { static UP75: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) }; }
            if crate::sr2_hud59::ui62_open() & 1 != 0 {
                let u = UP75.with(|c| { c.set(c.get() + dt); c.get() });
                if u >= w { UP75.with(|c| c.set(0.0)); let used = map.key(KeyCode::Escape); log::info!("qa75 autoesc: {t:.1} s tutorial popup up {u:.1} s -> Esc (used {used})"); }
            } else { UP75.with(|c| c.set(0.0)); }
        }
        // qa61: STILWATER_QA_KEYS61 = key timeline on the QA clock, play like the user (no AUTO57 teleports):
        // "t:Key" tap (map.key, like a key press), "t:Key*d" hold d s (held keys = movement), "t:turn=deg" camera yaw,
        // "t:pitch=deg" camera pitch. Keys: W A S D E Q F R C V Shift Alt Ctrl Space Enter Esc Tab Up Down Left Right F1..F4 1..4
        // "c12:Enter" = 12 s after the creator opened, "g5:W*3" = 5 s after the creator closed (gameplay start).
        if map.creator.is_some() && self.creator_t61.is_none() { self.creator_t61 = Some(t); log::info!("qa61 keys: creator open at {t:.1} s"); }
        if map.creator.is_none() && self.creator_t61.is_some() && self.game_t61.is_none() { self.game_t61 = Some(t); log::info!("qa61 keys: creator closed at {t:.1} s (gameplay anchor)"); }
        // 'm<t>' = after mission gameplay started (mission running, no cutscene, no creator)
        if self.play_t61.is_none() && map.creator.is_none() && map.cutscene.as_ref().is_none_or(|c| !c.playing) && map.mission.as_ref().is_some_and(|m| { let io = m.io.borrow(); !io.cutscene_running && (io.objective.is_some() || crate::sr2_hud59::pause66()) }) { self.play_t61 = Some(t); log::info!("qa61 keys: mission gameplay at {t:.1} s (anchor m)"); if let Some(m) = map.mission.as_ref() { let io = m.io.borrow(); let mut v: Vec<String> = io.triggers.iter().map(|(n, g)| format!("{n} {:.1} {:.1} {:.1} {}", g.pos.x, g.pos.y, g.pos.z, g.enabled)).collect(); v.sort(); log::info!("qa62 triggers: {v:?}"); } } // qa62: trigger dump (game coords) // look66: + PAUSE66 popup (world frozen before the objective is set)
        // fix64: QAHOLD64 - hold items ('W*d') only press while active and release ONCE at their end edge
        // (old: every inactive hold item removed its key every frame -> broke goto / other holds of the same key).
        let hold64 = std::env::var("STILWATER_QAHOLD64").map_or(true, |v| v.trim() != "0");
        let mut want64: Vec<KeyCode> = Vec::new();
        let mut end64: Vec<KeyCode> = Vec::new();
        if let Ok(spec) = std::env::var("STILWATER_QA_KEYS61") {
            for (i, item) in spec.split([',', ' ']).filter(|x| !x.trim().is_empty()).enumerate() {
                let Some((at, what)) = item.split_once(':') else { continue };
                let at = at.trim();
                let (base, at) = if let Some(r) = at.strip_prefix('c') { (self.creator_t61, r) } else if let Some(r) = at.strip_prefix('g') { (self.game_t61, r) } else if let Some(r) = at.strip_prefix('m') { (self.play_t61, r) } else { (Some(0.0), at) };
                let Some(base) = base else { continue };
                let Ok(at) = at.parse::<f32>().map(|a| a + base) else { continue };
                if let Some(d) = what.strip_prefix("turn=").and_then(|v| v.parse::<f32>().ok()) { if t >= at && t - dt < at { map.camera.rotate(d, 0.); log::info!("qa61 keys: {t:.1} s turn {d}"); } continue; }
                if let Some(v) = what.strip_prefix("spin=") { let (r, d) = v.split_once('*').map_or((v, 1.0), |(a, b)| (a, b.parse::<f32>().unwrap_or(1.0))); if let Ok(r) = r.parse::<f32>() && t >= at && t < at + d { map.camera.rotate(r * dt, 0.); } continue; } // aim83: continuous camera turn r deg/s for d s (mouse turning)
                if let Some(d) = what.strip_prefix("yaw=").and_then(|v| v.parse::<f32>().ok()) { if t >= at && t - dt < at { map.camera.yaw_deg = d.rem_euclid(360.0); log::info!("qa61 keys: {t:.1} s yaw {d}"); } continue; } // col65: absolute camera yaw
                if let Some(v) = what.strip_prefix("aim=") { let f: Vec<f32> = v.split(';').filter_map(|x| x.parse().ok()).collect(); if f.len() == 3 && t >= at && t - dt < at { let d = glam::Vec3::new(f[0], f[1], f[2]) - map.feet55(); map.camera.yaw_deg = (-d.x).atan2(-d.z).to_degrees().rem_euclid(360.0); log::info!("qa61 keys: {t:.1} s aim {v} from feet {:?} dist {:.1}", map.feet55(), d.length()); } continue; } // col65: face an engine-space point
                if let Some(v) = what.strip_prefix("mouse=") { let f: Vec<f32> = v.split(';').filter_map(|x| x.parse().ok()).collect(); if f.len() == 2 && t >= at && t - dt < at { if crate::sr2_wheel82::on84() { crate::sr2_wheel82::qa_mouse84(f[0], f[1]); log::info!("qa61 keys: {t:.1} s mouse {v} (wheel84: queued for the real app mouse handler)"); } else { let used = crate::sr2_wheel82::mouse82(f[0], f[1]); log::info!("qa61 keys: {t:.1} s mouse {v} (wheel82 used {used})"); } } continue; } // wheel82: QA mouse move (radial)
                if let Some(d) = what.strip_prefix("pitch=").and_then(|v| v.parse::<f32>().ok()) { if t >= at && t - dt < at { map.camera.rotate(0., d); log::info!("qa61 keys: {t:.1} s pitch {d}"); } continue; }
                // "t:LMB" = attack click; "t:face=name" camera yaw toward an actor / navpoint (mouse aim);
                // "t:goto=name*d" steer (camera yaw) + hold W toward it for max d s until within 1.2 m (no teleport)
                if let Some(n) = what.strip_prefix("mission77=") { if t >= at && t - dt < at { log::info!("qa61 keys: {t:.1} s QA mission77 start {n}"); map.start_mission55(n); } continue; } // npc77: QA mission change in one process (RELOAD77 test)
                if let Some(c) = what.strip_prefix("m92=") { if t >= at && t - dt < at { log::info!("qa61 keys: {t:.1} s melee92 {c}"); crate::sr2_combat::qa92(&c.replace('%', "$")); } continue; } // melee92: QA melee lab commands
                if let Some(n) = what.strip_prefix("kill=") { if t >= at && t - dt < at && let Some(m) = map.mission.as_ref() { m.qa_kill65(&n.replace('%', "$")); log::info!("qa61 keys: {t:.1} s QA kill {n}"); } continue; } // story65: QA kill (test past a fight)
                // fight66: 'LMB' / 'RMB' click, 'LMB*d' / 'RMB*d' hold d s (charged attack), 'LRB*d' both held (block)
                if let Some(rest) = what.strip_prefix("LMB").or_else(|| what.strip_prefix("RMB")).or_else(|| what.strip_prefix("LRB")) {
                    let bs: &[winit::event::MouseButton] = if what.starts_with("LMB") { &[winit::event::MouseButton::Left] } else if what.starts_with("RMB") { &[winit::event::MouseButton::Right] } else { &[winit::event::MouseButton::Left, winit::event::MouseButton::Right] };
                    let d = rest.strip_prefix('*').and_then(|v| v.parse::<f32>().ok());
                    if t >= at && t - dt < at { for &b in bs { crate::sr2_wheel82::qa_button84(b, true); if d.is_none() { crate::sr2_wheel82::qa_button84(b, false); } } log::info!("qa61 keys: {t:.1} s {what}"); }
                    if let Some(d) = d && t >= at + d && t - dt < at + d { for &b in bs { crate::sr2_wheel82::qa_button84(b, false); } log::info!("qa61 keys: {t:.1} s release {what}"); }
                    continue;
                }
                let aim = |map: &crate::sr2_map::WalkMap, n: &str| -> Option<(glam::Vec3, glam::Vec3)> {
                    let n = &n.replace('%', "$"); // qa61: '%' = '$' (job files)
                    if let Some(d) = n.strip_prefix("door61=") { let p = map.feet55(); return crate::sr2_door61::qa_target(&map.door61, d, p).map(|e| (e, p)); } // door61: walk through a door
                    if let Some(c) = n.strip_prefix("xyz=") { let f: Vec<f32> = c.split([',', '/']).filter_map(|v| v.trim().parse().ok()).collect(); return (f.len() == 3).then(|| (glam::Vec3::new(f[0], f[1], f[2]), map.feet55())); } // story69: engine coords x/y/z (route waypoints off the navpoints)
                    if n == "@marker" { // story65: the active objective marker (enabled trigger / npc / nav), like the user follows it
                        let m = map.mission.as_ref()?;
                        let io = m.io.borrow();
                        let mut ms: Vec<(&String, bool)> = io.markers.iter().filter(|(k, _)| io.triggers.get(*k).is_none_or(|t| t.enabled)).map(|(k, v)| (k, *v)).collect();
                        ms.sort_by_key(|m| (!m.1, m.0.clone())); // same order as the AUTO57 autopilot
                        let g = ms.iter().find_map(|(k, _)| io.pos_of(k))?;
                        return Some((glam::Vec3::new(-g.x, g.y, g.z), glam::Vec3::new(-io.player.x, io.player.y, io.player.z)));
                    }
                    if let Some(id) = n.strip_prefix("story64=") { let p = map.feet55(); return crate::sr2_story64::available64().into_iter().find(|m| m.id == id).and_then(|m| m.pos).map(|r| (glam::Vec3::new(-r.x, r.y, r.z), p)); } // story65: walk to a retail mission start marker (free roam)
                    let m = map.mission.as_ref()?;
                    let io = m.io.borrow();
                    let g = io.actors.get(n).map(|a| a.pos).or_else(|| io.navs.get(&n.to_lowercase()).map(|v| v.0)).or_else(|| io.triggers.get(&n.to_lowercase()).map(|v| v.pos))?; // qa62: + triggers
                    Some((glam::Vec3::new(-g.x, g.y, g.z), glam::Vec3::new(-io.player.x, io.player.y, io.player.z)))
                };
                if let Some(d) = what.strip_prefix("enear95").map(|r| r.trim_start_matches('*').parse::<f32>().unwrap_or(10.0)) { // pose95: tap E the first frame the store prompt shows (pressed while still walking, like the user)
                    static LAST95: std::sync::Mutex<Option<glam::Vec3>> = std::sync::Mutex::new(None);
                    let f = map.feet55(); let v = LAST95.lock().ok().and_then(|mut g| g.replace(f)).map_or(0.0, |p| glam::Vec2::new(f.x - p.x, f.z - p.z).length() / dt.max(1e-4));
                    if t >= at && t < at + d && !self.done61.contains(&i) && crate::sr2_store67::prompt94().is_some() { self.done61.push(i); let used = map.key(KeyCode::KeyE); log::info!("pose95 QA: {t:.1} s store prompt -> E while moving (speed {v:.2} m/s, W held {}) used {used} store open {}", keys.contains(&KeyCode::KeyW), crate::sr2_store89::open89()); }
                    continue;
                }
                if let Some(n) = what.strip_prefix("face=") {
                    if t >= at && t - dt < at { match aim(map, n) { Some((e, p)) => { let d = e - p; map.camera.yaw_deg = (-d.x).atan2(-d.z).to_degrees().rem_euclid(360.0); log::info!("qa61 keys: {t:.1} s face {n} dist {:.1}", d.length()); } None => log::info!("qa61 keys: {t:.1} s face {n}: not found"), } }
                    continue;
                }
                if let Some(g) = what.strip_prefix("goto=") {
                    let (n, d) = match g.split_once('*') { Some((n, d)) => (n, d.parse::<f32>().unwrap_or(10.0)), None => (g, 10.0) };
                    // story70 SEQ70: 'goto=a|b|c*d' = walk the points in order (next one when within 2.5 m, or after 8 s without
                    // 0.3 m progress while closer than 8 m), d s for the whole chain - a fixed-time goto list falls apart after the first slow leg
                    let seq: Vec<&str> = n.split('|').collect();
                    let (si, best, since) = SEQ70.with(|s| *s.borrow().get(&i).unwrap_or(&(0, f32::MAX, t)));
                    let last = si + 1 >= seq.len();
                    let n = seq[si.min(seq.len() - 1)];
                    if t >= at && t < at + d && !self.done61.contains(&i) {
                        match aim(map, n) {
                            Some((e, p)) if !last && { let v = e - p; let dist = glam::Vec2::new(v.x, v.z).length(); if dist < best - 0.3 { SEQ70.with(|s| { s.borrow_mut().insert(i, (si, dist, t)); }); } dist < 2.5 || (t - since > 8.0 && dist < 8.0) || (t - since > 10.0 && std::env::var("STILWATER_QA_SKIP78").is_ok_and(|v| v.trim() == "1")) /* tss78 SKIP78: no progress 10 s at any distance -> next point */ } => {
                                log::info!("qa70 keys: {t:.1} s goto seq {}/{} {n} {}", si + 1, seq.len(), if t - since > 8.0 { "STUCK (<8 m) -> next" } else { "reached" });
                                SEQ70.with(|s| { s.borrow_mut().insert(i, (si + 1, f32::MAX, t)); });
                            }
                            Some((e, p)) => { let v = e - p; let dist = glam::Vec2::new(v.x, v.z).length(); if dist < 1.2 { self.done61.push(i); keys.remove(&KeyCode::KeyW); log::info!("qa61 keys: {t:.1} s goto {n} reached"); } else { let v = crate::sr2_nav65::qa_corner(map.physics65(), p, e) - p; /* story65: walk around walls (NAV65) */ map.camera.yaw_deg = (-v.x).atan2(-v.z).to_degrees().rem_euclid(360.0); keys.insert(KeyCode::KeyW); if std::env::var("STILWATER_QA_SKIP78").is_ok_and(|v| v.trim() == "1") { /* tss78: no progress 3 s -> jump (user hops over a car hood / kerb) */ if t - since > 3.0 && ((t - since) % 2.0) < 0.25 { if !keys.contains(&KeyCode::Space) { log::info!("qa78 keys: {t:.1} s goto {n} no progress {:.1} s -> jump", t - since); } keys.insert(KeyCode::Space); } else { keys.remove(&KeyCode::Space); } } if (t % 1.0) < dt { log::info!("qa61 keys: {t:.1} s goto {n} dist {dist:.1} corner {:.1} {:.1} yaw {:.0} feet {:.1} {:.1} {:.1}", v.x, v.z, map.camera.yaw_deg, p.x, p.y, p.z); } /* tss78: + corner/yaw */ if n.starts_with("door61=") && (t % 1.0) < dt && crate::sr2_door65::prompt_on() && std::env::var("STILWATER_QA_NOE65").is_err() { /* c65d: QA_NOE65 = walk into the door without E */ let f = map.feet55(); let u = map.door61.interact63(f); log::info!("qa65 keys: {t:.1} s goto {n}: door prompt on screen -> E (used {u})"); } } } // door65: QA user presses E at the door prompt
                            None => { self.done61.push(i); log::info!("qa61 keys: {t:.1} s goto {n}: not found"); }
                        }
                    } else if t >= at + d && t - dt < at + d && !self.done61.contains(&i) { self.done61.push(i); keys.remove(&KeyCode::KeyW); log::info!("qa61 keys: {t:.1} s goto {n} TIMEOUT"); }
                    continue;
                }
                let (name, hold_s) = match what.split_once('*') { Some((n, d)) => (n, d.parse::<f32>().ok()), None => (what, None) };
                let Some(k) = key61(name.trim()) else { continue };
                match hold_s {
                    Some(d) if hold64 => { let on = t >= at && t < at + d; if on { if !keys.contains(&k) { log::info!("qa61 keys: {t:.1} s hold {name} (#{i})"); } want64.push(k); } else if t >= at + d && t - dt < at + d { end64.push(k); log::info!("qa61 keys: {t:.1} s release {name} (#{i})"); } }
                    Some(d) => { let on = t >= at && t < at + d; let was = keys.contains(&k); hold(keys, k, on); if on != was && (on || t < at + d + 0.5) { log::info!("qa61 keys: {t:.1} s {} {name} (#{i})", if on { "hold" } else { "release" }); } }
                    None => if t >= at && t - dt < at { let used = map.key(k); log::info!("qa61 keys: {t:.1} s tap {name} used {used} (#{i})"); },
                }
            }
        }
        for k in end64 { if !want64.contains(&k) { keys.remove(&k); } } // fix64
        for k in want64 { keys.insert(k); } // fix64
        if std::env::var("STILWATER_QA_FIGHT75").is_ok_and(|v| v.trim() == "1") && !crate::sr2_hud59::modal67() { fight75(map, keys, t); } // story75
        // qa61: state log every 2 s (player pos game coords, help text, dialog, mode)
        if (t % 2.0) < dt && std::env::var_os("STILWATER_QA_KEYS61").is_some() {
            let c = map.camera.pos;
            if let Some(m) = map.mission.as_ref() {
                let io = m.io.borrow();
                log::info!("qa61 state: t {t:.1} cam {:.1} {:.1} {:.1} yaw {:.0} player(game) {:.1} {:.1} {:.1} help {:?} obj {:?} dialog {:?} cut {} creator {} ended {:?}", c.x, c.y, c.z, map.camera.yaw_deg, io.player.x, io.player.y, io.player.z, io.help.as_ref().map(|h| h.0.as_str()), io.objective, io.dialog.as_ref().map(|d| d[0].as_str()), io.cutscene_running, map.creator.is_some(), io.ended);
                let mut near: Vec<(f32, String)> = io.actors.iter().map(|(n, a)| ((a.pos - io.player).length(), format!("{n}{} {:.1} {:.1} {:.1}", if a.dead { "(dead)" } else { "" }, a.pos.x, a.pos.y, a.pos.z))).collect();
                near.sort_by(|a, b| a.0.total_cmp(&b.0));
                log::info!("qa61 actors: {:?}", near.iter().take(6).map(|(d, s)| format!("{s} d{d:.1}")).collect::<Vec<_>>());
            } else { log::info!("qa61 state: t {t:.1} cam {:.1} {:.1} {:.1} no mission creator {}", c.x, c.y, c.z, map.creator.is_some()); }
        }
        if t >= self.next {
            let every: f32 = std::env::var("STILWATER_QA_EVERY").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(3.);
            self.next += crate::sr2_move82::burst84(t).or_else(|| self.play_t61.and_then(|m| crate::sr2_combat::burst92(t - m))).unwrap_or(every.max(0.2)); // move84 // melee92: + mission-clock burst
            let tag = std::env::var("STILWATER_QA_TAG").unwrap_or_else(|_| "sr2qa55".into());
            self.pending = Some(format!("{tag}_{:02}", self.n));
            self.n += 1;
        }
        t > total
    }
}

thread_local! {
    /// story75 FIGHT75: (next LMB press at, LMB down, last log t, last target)
    static F75: std::cell::RefCell<(f32, bool, f32, String)> = std::cell::RefCell::new((0.0, false, 0.0, String::new()));
}

/// story75 FIGHT75 (QA bot only, STILWATER_QA_FIGHT75=1): play the fights like a user instead of GOD68 / QA kills.
/// Hostile = police66 engaged cop or a fighter whose order is Attack(player). Armed (player gun): aim the camera at the nearest
/// hostile within 28 m (chest) and click LMB; the route direction from the goto timeline is kept by turning W into W/A/S/D
/// relative to the aim (strafe). Unarmed: a hostile within 3 m -> face it and punch (LMB every 0.45 s, stand still);
/// no hostile close + a dropped firearm (sr2_gun70 drops75, gun75 walk-over pickup) within 12 m -> walk over it.
fn fight75(map: &mut crate::sr2_map::WalkMap, keys: &mut HashSet<KeyCode>, t: f32) {
    use crate::sr2_combat as c;
    let feet = map.feet55();
    let armed = crate::sr2_gun70::armed();
    let range = if armed { 28.0 } else { 3.0 };
    let mut best: Option<(String, glam::Vec3, f32)> = None;
    for (n, p, friend) in c::targets70() {
        if friend { continue; }
        let hostile = crate::sr2_police66::engaged(&n) || matches!(c::state66(&n), Some((c::Order::Attack(ref x), _)) if x.eq_ignore_ascii_case(c::PLAYER));
        if !hostile { continue; }
        let d = p - feet;
        let dist = glam::Vec2::new(d.x, d.z).length();
        if dist < range && d.y.abs() < 6.0 && best.as_ref().is_none_or(|b| dist < b.2) { best = Some((n, p, dist)); }
    }
    let yaw_to = |from: glam::Vec3, to: glam::Vec3| { let d = to - from; (-d.x).atan2(-d.z).to_degrees().rem_euclid(360.0) };
    let (mut next, mut down, mut logt, mut last) = F75.with(|f| f.borrow().clone());
    if down && t >= next - 0.17 { c::mouse57(winit::event::MouseButton::Left, false); down = false; }
    let mut what = String::new();
    if let Some((n, p, dist)) = best.clone() {
        if armed {
            let route = keys.contains(&KeyCode::KeyW).then_some(map.camera.yaw_deg);
            let cam = map.camera.pos;
            let chest = p + glam::Vec3::Y * 1.2;
            let aim = yaw_to(cam, chest);
            let h = glam::Vec2::new(chest.x - cam.x, chest.z - cam.z).length().max(0.1);
            map.camera.yaw_deg = aim;
            map.camera.pitch_deg = (chest.y - cam.y).atan2(h).to_degrees().clamp(-40.0, 40.0);
            for k in [KeyCode::KeyW, KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyD] { keys.remove(&k); }
            if let Some(r) = route { // keep walking the route, relative to the aim (strafe)
                let rel = (r - aim + 540.0).rem_euclid(360.0) - 180.0; // + = left of the aim
                if rel.abs() < 67.5 { keys.insert(KeyCode::KeyW); }
                if rel.abs() > 112.5 { keys.insert(KeyCode::KeyS); }
                if (22.5..157.5).contains(&rel) { keys.insert(KeyCode::KeyA); }
                if (-157.5..-22.5).contains(&rel) { keys.insert(KeyCode::KeyD); }
            }
            if !down && t >= next { c::mouse57(winit::event::MouseButton::Left, true); down = true; next = t + 0.25; }
            what = format!("shoot {n} d {dist:.1} gun {:?}", crate::sr2_gun70::current());
        } else {
            map.camera.yaw_deg = yaw_to(feet, p);
            for k in [KeyCode::KeyW, KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyD, KeyCode::ShiftLeft] { keys.remove(&k); }
            if !down && t >= next { c::mouse57(winit::event::MouseButton::Left, true); down = true; next = t + 0.45; }
            what = format!("punch {n} d {dist:.1}");
        }
    } else if !armed && crate::sr2_weap75::on() {
        let fire = |i: &str| { let i = i.to_ascii_lowercase(); !(i.contains("nightstick") || i.contains("baton") || i.contains("bat")) };
        if let Some((who, item, p)) = crate::sr2_gun70::drops75().into_iter().filter(|d| fire(&d.1)).map(|d| { let l = glam::Vec2::new(d.2.x - feet.x, d.2.z - feet.z).length(); (d, l) }).filter(|(_, l)| *l < 12.0).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(d, _)| d) {
            map.camera.yaw_deg = yaw_to(feet, p);
            keys.insert(KeyCode::KeyW);
            what = format!("pickup {item} of {who} d {:.1}", glam::Vec2::new(p.x - feet.x, p.z - feet.z).length());
        }
    }
    if !what.is_empty() && (t - logt > 1.0 || best.as_ref().is_some_and(|b| b.0 != last)) {
        log::info!("qa75 fight: {t:.1} s {what} (hp {:?})", c::health(c::PLAYER));
        logt = t;
    }
    if let Some(b) = &best { last = b.0.clone(); }
    F75.with(|f| *f.borrow_mut() = (next, down, logt, last));
}

/// qa61: key names for STILWATER_QA_KEYS61.
fn key61(n: &str) -> Option<KeyCode> {
    Some(match n {
        "W" => KeyCode::KeyW, "A" => KeyCode::KeyA, "S" => KeyCode::KeyS, "D" => KeyCode::KeyD, "E" => KeyCode::KeyE, "Q" => KeyCode::KeyQ,
        "F" => KeyCode::KeyF, "R" => KeyCode::KeyR, "C" => KeyCode::KeyC, "V" => KeyCode::KeyV, "M" => KeyCode::KeyM, /* map64 */ "H" => KeyCode::KeyH, /* vsnd87: horn */ "Shift" => KeyCode::ShiftLeft, "Alt" => KeyCode::AltLeft,
        "Ctrl" => KeyCode::ControlLeft, "Space" => KeyCode::Space, "Enter" => KeyCode::Enter, "Esc" => KeyCode::Escape, "Tab" => KeyCode::Tab,
        "Up" => KeyCode::ArrowUp, "Down" => KeyCode::ArrowDown, "Left" => KeyCode::ArrowLeft, "Right" => KeyCode::ArrowRight,
        "F1" => KeyCode::F1, "F2" => KeyCode::F2, "F3" => KeyCode::F3, "F4" => KeyCode::F4,
        "1" => KeyCode::Digit1, "2" => KeyCode::Digit2, "3" => KeyCode::Digit3, "4" => KeyCode::Digit4, "5" => KeyCode::Digit5, "6" => KeyCode::Digit6, // gun75: weapon slots
        _ => return None,
    })
}

/// PNG write off the main thread (as the SR1 live harness).
pub(crate) fn save(label: &str, w: u32, h: u32, rgba: Vec<u8>) {
    let path = std::path::Path::new("out").join(format!("{label}.png"));
    if let Some(d) = path.parent() { let _ = std::fs::create_dir_all(d); }
    // main waits for PNG_PENDING == 0 before exit (the last shots were cut off otherwise)
    crate::app::PNG_PENDING.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    std::thread::spawn(move || {
        match sr_render::save_png(&path, w, h, &rgba) {
            Ok(()) => log::info!("sr2play55 QA: screenshot {}", path.display()),
            Err(e) => log::error!("sr2play55 QA: screenshot {e:#}"),
        }
        crate::app::PNG_PENDING.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    });
}
