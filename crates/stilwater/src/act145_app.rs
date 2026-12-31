// SPDX-License-Identifier: Apache-2.0
//! act145 (#254): activities in the running game (child module of app.rs so it can reach `Running`).
//! Walk into an activity marker (Hitman / Chop Shop / Insurance Fraud icons on the map), press the action key: the
//! level runs as the generated mission `act145` (activity145.rs) in place of the idle story mission, which is kept
//! aside untouched and put back afterwards. This file: start markers + prompt, start, the judges the mission script
//! cannot do (weapon of the kill, car delivered, fraud dives / money / timer), reward, respect, cancel, QA.
//! Keys: E (pad Y) = start, [ and ] = pick an already reachable level, hold Backspace 1 s = cancel (GUESSED keys).
//! STILWATER_ACT145=0 = off. QA: STILWATER_ACT145_QA="<id>[:level[:mode]]" mode = win | fail | cancel | bot.
#[path = "race176_app.rs"]
mod race176_app; // act176 (#254): Racing
#[path = "hijack176_app.rs"]
mod hijack176_app; // act176 (#254): Hijacking
#[path = "traffick178_app.rs"]
mod traffick178_app; // act178 (#254): Drug Trafficking
use crate::activity145 as act;
use act::{Activity, Dive, Kind, Place, Progress, Run};
use glam::Vec3;
use std::cell::RefCell;
use winit::keyboard::KeyCode;

/// Action key range around the start marker (GUESSED; the story marker radius is 2.5 m).
const START_M: f32 = 2.8;
/// The car counts as delivered this close to the retail delivery point, nearly stopped (GUESSED).
const DELIVER_M: f32 = 5.0;
const CANCEL_S: f32 = 1.0;
/// "Every minute, the Scoring Area moves" (HELP_TEXT_FRAUD, VERIFIED).
const AREA_S: f32 = 60.0;

#[derive(Default)]
struct Fraud {
    /// seconds left; None until the first area is reached.
    left: f32,
    money: i64,
    /// order of the areas of this run and where we are in it.
    order: Vec<usize>,
    idx: usize,
    inside: bool,
    /// the timer runs once the area was reached.
    running: bool,
    area_t: f32,
    /// running dive: (data, start point, air time running, last pelvis velocity, cooldown after a car hit, in the area)
    dive: Option<(Dive, Vec3, Vec3, f32, bool)>,
    last: Option<(i64, String, f32)>,
    told: bool,
    /// act149 Mayhem: street-prop knock counter at the start / last frame, traffic cars already counted (or wrecked before).
    knocks0: u32,
    wrecked: std::collections::HashSet<u32>,
}

#[derive(Default)]
struct State {
    acts: Option<Vec<Activity>>,
    rx: Option<std::sync::mpsc::Receiver<Vec<Activity>>>,
    prev_e: bool,
    prev_br: (bool, bool),
    /// level picked at a marker with [ ].
    pick: Option<(String, usize)>,
    near: Option<(usize, usize)>,
    run: Option<Run>,
    prior: Option<crate::mission::Mission>,
    started: bool,
    rewarded: bool,
    cancel_t: f32,
    t: f32,
    /// Hitman: last time (State::t) each weapon was in the hand, target alive last frame, judged.
    held: std::collections::HashMap<String, f32>,
    alive: bool,
    flee_t: f32,
    mag: u32,
    hot: bool,
    slots: Option<crate::combat::WeaponInventory>,
    /// Chop Shop: 0 = no car, 1 = driving it, 2 = delivered.
    car: u8,
    fraud: Fraud,
    armed_limp: bool,
    qa: Option<Qa>,
    marker_t: f32,
    race: race176_app::RaceRun, // act176
    hijack: hijack176_app::HijackRun, // act176
    drug: traffick178_app::DrugRun, // act178
    paid: Option<String>, // act176: story mission whose respect price was taken
    price: crate::respect178::Price, // act178
    slow: f32,
}

struct Qa { id: String, level: usize, mode: String, t: f32, step: u32, n: u32, st_t: f32, last_shot: f32 }

thread_local! { static ST: RefCell<State> = RefCell::new(State::default()); }

/// act149 (#254): STILWATER_ACTFIX149=0 = old fraud dive bookkeeping (paid out in the frame it started).
fn fix149_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ACTFIX149").map_or(true, |v| v.trim() != "0"))
}

pub(super) fn qa_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ACT145_QA").is_ok_and(|v| !v.trim().is_empty()))
}

/// act149: key offset of drivable cars in the Mayhem "already counted" set (traffic ids are small).
const DRV149: u32 = 1 << 30;

/// Weapons that kill after they left the hand.
fn lingering(w: &str) -> bool { matches!(w, "grenade" | "molotov" | "pipe_bomb" | "rpg_launcher") }

/// Prompt at a marker, fraud timer + money, respect arc (app.rs, right after `Mission::hud`).
pub(super) fn act145_hud(h: &mut crate::mission::hud::MissionHud, mission: &crate::mission::Mission, respect: &mut f32) {
    if !act::on() { return; }
    let p = act::progress();
    *respect = p.bar();
    if crate::respect176::take_needs() && h.prompt.is_none() { h.prompt = Some(mission.string("HUD_TRIGGER_NEEDS_RESPECT").unwrap_or_else(|| "Fill up your respect bar to play this mission.".into())); } // act176
    ST.with(|s| {
        let st = s.borrow();
        if let (Some((i, lv)), Some(acts)) = (st.near, st.acts.as_ref()) {
            let a = &acts[i];
            let l = &a.levels[lv];
            let start = mission.string(a.kind.start_tag()).unwrap_or_else(|| format!("start {}", a.kind.name()));
            let t = format!("Press {{Interact}} to {start}.");
            h.prompt = Some(if crate::input_device::glyph122_on() { t } else { crate::input_device::plain(&t) });
            let what = match a.kind {
                Kind::Hitman => format!("target {}, {}", l.name, crate::combat::weapon_display125(&l.weapon)),
                Kind::Chop => l.name.clone(),
                Kind::Fraud | Kind::Mayhem => act::money(l.goal),
                Kind::Race => format!("{}, {} opponents", l.name, l.race.as_ref().map_or(0, |r| r.foes.len())), // act176
                Kind::Hijack => l.name.clone(), // act176
                Kind::Drug => format!("{} deals", l.goal), // act178
            };
            let done = if p.next(&a.id, a.levels.len()).is_none() { " - all levels completed" } else { "" };
            let pick = if p.count(&a.id) > 0 { "   [ ] = level" } else { "" };
            h.help = Some(format!("{} - LVL {} of {}: {what}. Reward {} and {} respect{done}.{pick}", a.title, lv + 1, a.levels.len(), act::money(l.cash), l.respect));
            h.help_rich = None;
            h.help_alpha = Some(1.0);
        }
        if h.comp110.is_some() || h.end.is_some() { return; }
        if st.cancel_t > 0.05 { h.help = Some("Hold to cancel the activity...".into()); h.help_rich = None; h.help_alpha = Some(1.0); }
        if let Some(r) = st.run.as_ref().filter(|r| r.act.kind == Kind::Race && h.cutscene.is_none()) { race176_app::hud(h, mission, &st.race, r); return; } // act176
        if let Some(r) = st.run.as_ref().filter(|r| r.act.kind == Kind::Hijack && h.cutscene.is_none()) { hijack176_app::hud(h, mission, &st.hijack, r); return; } // act176
        if let Some(r) = st.run.as_ref().filter(|r| r.act.kind == Kind::Drug && h.cutscene.is_none()) { traffick178_app::hud(h, mission, &st.drug, r); return; } // act178
        let Some(r) = st.run.as_ref().filter(|r| matches!(r.act.kind, Kind::Fraud | Kind::Mayhem) && !st.fraud.order.is_empty() && h.cutscene.is_none()) else { return };
        let f = &st.fraud;
        h.timer34 = Some(f.left.max(0.0));
        h.bars35 = vec![(format!("{} / {}", act::money(f.money), act::money(r.lv().goal)), (f.money as f32 / r.lv().goal.max(1) as f32).min(1.0))];
        if let Some((m, b, _)) = &f.last {
            h.help = Some(if b.is_empty() { format!("+{}", act::money(*m)) } else { format!("+{}   {b}", act::money(*m)) });
            h.help_rich = None;
            h.help_alpha = Some(1.0);
        }
    });
}


impl super::Running {
    /// Once per unpaused frame, after `Mission::update`. Some(label) = QA screenshot.
    pub(super) fn act145_frame(&mut self, dt: f32, cinematic: bool) -> Option<String> {
        if !act::on() { return None; }
        ST.with(|s| {
            let mut st = std::mem::take(&mut *s.borrow_mut());
            let shot = self.act145_inner(&mut st, dt, cinematic);
            *s.borrow_mut() = st;
            shot
        })
    }

    fn act145_inner(&mut self, st: &mut State, dt: f32, cinematic: bool) -> Option<String> {
        st.t += dt;
        st.marker_t += dt;
        if st.acts.is_none() {
            if let Some(rx) = &st.rx { if let Ok(mut a) = rx.try_recv() { if !act::more() { a.retain(|x| matches!(x.kind, Kind::Hitman | Kind::Mayhem)); } st.acts = Some(a); st.rx = None; } }
            else if let Some(dir) = self.cs_packs.clone() {
                let (tx, rx) = std::sync::mpsc::channel();
                st.rx = Some(rx);
                let _ = std::thread::Builder::new().name("act145".into()).spawn(move || {
                    let a = match sr_formats::vpp::PackSet::open_dir(&dir) { Ok(p) => act::load(&|n| p.read(n).ok()), Err(e) => { log::warn!("act145: {e}"); Vec::new() } };
                    let _ = tx.send(a);
                });
            }
        }
        let shot = if qa_on() { { let raw = self.pace.raw_dt.clamp(0.0, 0.1); self.act145_qa(st, raw, cinematic) } } else { None };
        // act176: a completed story mission uses its respect price (only with STILWATER_RESPECT176=1)
        if crate::respect178::on() {
            st.slow -= dt;
            if st.slow <= 0.0 { st.slow = 2.0; crate::respect178::set_style(self.shops.style178()); crate::respect178::set_open(qa_on() || self.saves.missions_done.iter().any(|m| m.eq_ignore_ascii_case("tss01"))); }
            if st.run.is_none() { let (n, a, o) = (self.mission.name().to_owned(), self.mission.active(), self.mission.outcome()); st.price.frame(&n, a, matches!(o, Some(crate::mission::script::Outcome::Failure(_)))); }
        }
        if crate::respect176::lock_on() && !crate::respect178::on() && st.run.is_none() {
            if self.mission.outcome() == Some(crate::mission::script::Outcome::Success) {
                let n = self.mission.name().to_owned();
                if st.paid.as_deref() != Some(n.as_str()) { crate::respect176::pay(&n); st.paid = Some(n); }
            } else { st.paid = None; }
        }
        if st.run.is_none() && crate::race176::on() { crate::race176::set_barrels(Vec::new()); } // act176
        // An activity is loaded.
        if st.run.is_some() {
            if !self.mission.name().eq_ignore_ascii_case(act::ID) {
                // New game / load game replaced the mission: forget the activity and the mission put aside.
                log::info!("act145: activity dropped ({} took over)", self.mission.name());
                self.act145_weapons_back(st);
                st.run = None; st.prior = None;
                act::register(None);
            } else if st.started && !self.mission.active() {
                self.act145_over(st);
            } else if self.mission.active() {
                st.started = true;
                if !cinematic { self.act145_run(st, dt); }
            } else if st.t > 3.0 { log::error!("act145: the activity mission did not start"); self.act145_over(st); }
            return shot;
        }
        st.near = None;
        let e = self.keys.contains(&KeyCode::KeyE);
        let e_hit = e && !st.prev_e;
        st.prev_e = e;
        let br = (self.keys.contains(&KeyCode::BracketLeft), self.keys.contains(&KeyCode::BracketRight));
        let br_hit = (br.0 && !st.prev_br.0, br.1 && !st.prev_br.1);
        st.prev_br = br;
        if cinematic || self.mission.active() || !self.player.active || !self.act145_open() { return shot; }
        let Some(acts) = st.acts.as_ref() else { return shot };
        let me = self.player.position();
        // start markers in the world (the retail mission-start light cylinder; retail activities use the same effect family, GUESSED colour)
        for a in acts { if a.start.pos.distance(me) < 300.0 { crate::mission::act145_marker(&mut self.combat.extra_cards, a.start.pos, me, st.marker_t); } }
        if self.player.in_vehicle() || self.bikes.riding() || self.helis.flying() || self.combat.ctl.health.health.is_dead() { return shot; }
        let Some(i) = acts.iter().position(|a| (a.start.pos - me).with_y(0.0).length() < START_M && (a.start.pos.y - me.y).abs() < 3.0) else { st.pick = None; return shot };
        let a = &acts[i];
        let p = act::progress();
        let top = p.next(&a.id, a.levels.len()).unwrap_or(a.levels.len() - 1);
        let mut lv = st.pick.as_ref().filter(|x| x.0 == a.id).map_or(top, |x| x.1);
        if br_hit.0 { lv = lv.saturating_sub(1); }
        if br_hit.1 { lv = (lv + 1).min(top); }
        st.pick = Some((a.id.clone(), lv));
        st.near = Some((i, lv));
        if e_hit { let a = a.clone(); self.act145_start(st, a, lv); }
        shot
    }

    /// Retail gate: every activity opens with Julius' call after tss01a (radar_pois.rs map30, VERIFIED).
    fn act145_open(&self) -> bool { qa_on() || crate::radar_pois::activities_unlocked(&self.saves.missions_done) }

    fn act145_start(&mut self, st: &mut State, a: Activity, level: usize) {
        let p = act::progress();
        let mut a = a;
        if crate::respect178::on() && p.next(&a.id, a.levels.len()).is_none() { a.levels[level].respect = 0; } // act178: VERIFIED text, all levels done = money but no respect
        let run = Run {
            level,
            cutscene: p.count(&a.id) == 0 && std::env::var("STILWATER_ACT145_NOCS").is_err(), // retail plays the contact's cutscene the first time
            last: p.next(&a.id, a.levels.len()) == Some(level) && p.count(&a.id) as usize == a.levels.len() - 1,
            act: a,
        };
        log::info!("act145: START {} level {} ({:?}) cutscene {} - story mission {} put aside", run.act.id, level + 1, run.objective(), run.cutscene, self.mission.name());
        act::register(Some(run.clone()));
        let m = crate::mission::Mission::new(self.cs_packs.clone(), act::ID, true);
        let prior = std::mem::replace(&mut self.mission, m);
        let qa = st.qa.take();
        let acts = st.acts.take();
        *st = State { acts, qa, run: Some(run), prior: Some(prior), marker_t: st.marker_t, ..Default::default() };
    }

    /// The activity mission ended (after its end screen): story mission back.
    fn act145_over(&mut self, st: &mut State) {
        log::info!("act145: over ({}) -> story mission {:?} back", if st.rewarded { "completed" } else { "not completed" }, st.prior.as_ref().map(|m| m.name().to_owned()));
        self.act145_weapons_back(st);
        self.saves.missions_done.retain(|m| !m.eq_ignore_ascii_case(act::ID));
        act::register(None);
        self.mission = st.prior.take().unwrap_or_else(|| crate::mission::Mission::new(self.cs_packs.clone(), "tss01", false));
        st.run = None;
        st.started = false;
        st.cancel_t = 0.0; // act176: the "Hold to cancel" line stayed on the screen afterwards
    }

    /// Hitman: the contact's weapon goes back, the player's own one returns to its slot.
    fn act145_weapons_back(&mut self, st: &mut State) {
        let Some(old) = st.slots.take() else { return };
        // act149 Mayhem: every handed weapon goes back, the player's own inventory as it was before the level (GUESSED)
        if st.run.as_ref().is_some_and(|r| matches!(r.act.kind, Kind::Mayhem | Kind::Drug)) { crate::traffick178::set(false, None); self.combat.ctl.inventory = old; log::info!("act149: mayhem weapons handed back"); return; }
        let Some(w) = st.run.as_ref().map(|r| r.lv().weapon.clone()) else { return };
        for (i, s) in self.combat.ctl.inventory.slots.iter_mut().enumerate() {
            if s.as_ref().is_some_and(|s| s.state.weapon.name.eq_ignore_ascii_case(&w)) { *s = old.slots[i].clone(); }
        }
        let inv = &mut self.combat.ctl.inventory;
        if inv.selected.is_some_and(|i| inv.slots[i].is_none()) { inv.selected = None; }
        log::info!("act145: {w} handed back");
    }

    fn act145_run(&mut self, st: &mut State, dt: f32) {
        // reward bookkeeping once, at the success itself (the cash comes from the mission runtime)
        match self.mission.outcome() {
            Some(crate::mission::script::Outcome::Success) if !st.rewarded => {
                st.rewarded = true;
                let r = st.run.as_ref().unwrap();
                let l = r.lv();
                let mut p: Progress = act::progress();
                if crate::respect178::on() { // act178: the award with the clothing bonus, capped; the level's own record keeps the plain sum
                    p.complete(&r.act.id, r.level, l.cash, l.respect);
                    p.respect -= l.respect as i32;
                    act::set_progress(p);
                    crate::respect178::add(l.respect as i32, &r.act.id);
                    p = act::progress();
                } else { p.complete(&r.act.id, r.level, l.cash, l.respect); }
                log::info!("act145: COMPLETED {} level {}: ${} + {} respect (total respect {}, levels done {}/{})", r.act.id, r.level + 1, l.cash, l.respect, p.respect, p.count(&r.act.id), r.act.levels.len());
                act::set_progress(p);
                return;
            }
            Some(_) => return,
            None => {}
        }
        // the script sets its first objective after the intro cutscene
        if self.mission.script().is_none_or(|s| s.view().objective.is_none()) { return; }
        st.cancel_t = if self.keys.contains(&KeyCode::Backspace) { st.cancel_t + dt } else { 0.0 };
        if st.cancel_t > CANCEL_S { self.mission.act145_fail("ACTIVITY_FAILURE_CANCEL_TEXT"); return; }
        let run = st.run.clone().unwrap();
        match run.act.kind {
            Kind::Hitman => self.act145_hitman(st, &run, dt),
            Kind::Chop => self.act145_chop(st, &run),
            Kind::Fraud => self.act145_fraud(st, &run, dt),
            Kind::Mayhem => self.act145_mayhem(st, &run, dt),
            Kind::Race => self.act145_race(&mut st.race, &run, dt), // act176
            Kind::Hijack => self.act145_hijack(&mut st.hijack, &run, dt), // act176
            Kind::Drug => { // act178: the level's weapons (retail: endless pistol rounds, the rest as in the table), then the ride
                if st.slots.is_none() && let Some(d) = run.lv().drug.clone() {
                    st.slots = Some(self.combat.ctl.inventory.clone());
                    let mut pick = None;
                    for (g, n) in &d.weapons { let s = self.combat.give_weapon(crate::traffick178::weapon(g), if *n < 0 { 9999 } else { *n as u32 }, true); if g == "SMG" || pick.is_none() { pick = s; } }
                    if pick.is_some() { self.combat.ctl.inventory.selected = pick; }
                }
                self.act145_drug(&mut st.drug, &run, dt);
            }
        }
    }

    fn act145_hitman(&mut self, st: &mut State, run: &Run, dt: f32) {
        let want = run.lv().weapon.to_ascii_lowercase();
        if st.slots.is_none() {
            // GUESSED: the contact hands the weapon over (retail text: "... with the provided %s").
            let before = self.combat.ctl.inventory.clone();
            let have = before.slots.iter().flatten().any(|s| s.state.weapon.name.eq_ignore_ascii_case(&want) && s.state.reserve + s.state.magazine > 0);
            let ammo = if lingering(&want) { 8 } else { 60 };
            let slot = if have { None } else { self.combat.give_weapon(&want, ammo, true) };
            log::info!("act145: hitman weapon {want}: {}", if have { "player has it".into() } else { format!("handed over, slot {slot:?}") });
            if let Some(i) = slot { self.combat.ctl.inventory.selected = Some(i); }
            st.slots = if slot.is_some() { Some(before) } else { Some(self.combat.ctl.inventory.clone()) };
        }
        let holding = if self.player.in_vehicle() { None } else { self.combat.ctl.inventory.current().map(|s| s.state.weapon.name.to_ascii_lowercase()) };
        if let Some(h) = holding { st.held.insert(h, st.t); }
        let me = self.player.position();
        // Mission::update already took this frame's shots: a smaller magazine = a shot
        let mag = self.combat.ctl.inventory.current().map_or(0, |s| s.state.magazine);
        let fired = mag < st.mag;
        st.mag = mag;
        let hurt = self.mission.actors.list.iter().find(|a| a.name.eq_ignore_ascii_case("act145_target")).is_some_and(|a| { let f = self.combat.target_hp_frac(a.id); (0.0..0.99).contains(&f) || self.mission.actors.down138(a.id) > 0 });
        let Some(a) = self.mission.actors.find_mut("act145_target") else { return };
        if a.alive {
            st.alive = true;
            a.friendly36 = true; // GUESSED: the targets are civilians, they run instead of shooting back
            let d = a.pos - me;
            if hurt || (fired && d.length() < 30.0) { st.hot = true; }
            st.flee_t -= dt;
            if st.hot && st.flee_t <= 0.0 {
                st.flee_t = 1.2;
                let from = a.pos + Vec3::Y * 0.9;
                let away = d.with_y(0.0).normalize_or(Vec3::X);
                let phys = self.player.physics();
                let best = (0..9).map(|k| {
                    let ang = (k as f32 - 4.0) * 0.45;
                    let v = Vec3::new(away.x * ang.cos() - away.z * ang.sin(), 0.0, away.x * ang.sin() + away.z * ang.cos());
                    let free = phys.raycast_static(from, v, 16.0).map_or(16.0, |h| h.distance);
                    (free * (1.2 - 0.08 * (k as f32 - 4.0).abs()), v, free)
                }).max_by(|x, y| x.0.total_cmp(&y.0)).unwrap();
                let to = a.pos + best.1 * (best.2 - 0.8).max(1.0);
                self.mission.actors.move_to("act145_target", to, 2.0);
            }
        } else if st.alive {
            st.alive = false;
            let last = st.held.get(&want).map(|t| st.t - t);
            let ok = last.is_some_and(|s| s < if lingering(&want) { 12.0 } else { 0.6 });
            log::info!("act145: target down, ordered {want}, last held {last:?} s ago, now {:?}, in vehicle {} -> {}", self.combat.ctl.inventory.current().map(|s| s.state.weapon.name.clone()), self.player.in_vehicle(), if ok { "AS ORDERED" } else { "WRONG" });
            if !ok { self.mission.act145_fail("act145_wrong"); }
        }
    }

    fn act145_chop(&mut self, st: &mut State, run: &Run) {
        if st.car == 2 { return; }
        let id = self.drive.driving_id();
        let mine = id.is_some() && (self.mission.veh_id47("act145_car") == id || self.drive.driving_name145().is_some_and(|n| n.eq_ignore_ascii_case(&run.lv().ty)));
        if mine && st.car == 0 { st.car = 1; log::info!("act145: player has the wanted car ({:?})", self.drive.driving_name145()); self.mission.act145_call("act145_have"); }
        if !mine && st.car == 1 { st.car = 0; self.mission.act145_call("act145_left"); }
        if st.car != 1 { return; }
        let Some(v) = id.and_then(|i| self.player.physics().vehicle(i)) else { return };
        let (p, speed) = (v.sim.position, v.sim.velocity.length());
        if (p - run.act.delivery).with_y(0.0).length() < DELIVER_M && (p.y - run.act.delivery.y).abs() < 4.0 && speed < 2.5 {
            st.car = 2;
            log::info!("act145: car delivered at {p:.1?} ({speed:.1} m/s)");
            self.drive.exit(&mut self.player);
            self.mission.act145_call("act145_deliver");
        }
    }

    // ------------------------------------------------------------ act149: mayhem (retail Vandalism)

    fn act145_mayhem(&mut self, st: &mut State, run: &Run, dt: f32) {
        let lv = run.lv().clone();
        let me = self.player.position();
        if st.slots.is_none() {
            // "Using the weapons provided destroy objects, vehicles, and people" (ACT_VANDAL_IN_DISTRICT_MSG): the level's groups
            st.slots = Some(self.combat.ctl.inventory.clone());
            let mut first = None;
            for w in &lv.mods { if let Some(i) = self.combat.give_weapon(w, if lingering(w) { 10 } else { 240 }, true) { first.get_or_insert(i); } }
            if let Some(i) = first { self.combat.ctl.inventory.selected = Some(i); }
            log::info!("act149: mayhem level {} goal {} in {:.0} s, weapons {:?} (first slot {first:?})", run.level + 1, act::money(lv.goal), lv.duration, lv.mods);
        }
        let knocks = self.props27.knocks;
        let f = &mut st.fraud;
        if f.order.is_empty() {
            f.order.push(0);
            f.running = true;
            f.left = lv.duration;
            f.knocks0 = knocks;
            self.props27.knocked150.clear(); // play150
            f.wrecked = self.traffic.director.cars.iter().filter(|c| c.is_wreck()).map(|c| c.id).collect();
            f.wrecked.extend(self.drive.cars149(self.player.physics()).filter(|c| c.3).map(|c| DRV149 + c.0));
            self.mission.act145_call("act145_msg_how");
        }
        if !f.running { return; }
        if let Some(l) = &mut f.last { l.2 -= dt; if l.2 <= 0.0 { f.last = None; } }
        let mut gain = 0i64;
        let mut what = Vec::new();
        if knocks > f.knocks0 {
            let n = (knocks - f.knocks0) as i64;
            f.knocks0 = knocks;
            let rows = std::mem::take(&mut self.props27.knocked150); // play150 MAYVAL150
            let sum: i64 = rows.iter().map(|r| act::object_value150(r)).sum::<i64>() + (n - rows.len() as i64).max(0) * act::PROP_VALUE;
            log::info!("play150: mayhem objects {rows:?} -> {}", act::money(sum));
            gain += sum;
            what.push(if n == 1 { "object".to_owned() } else { format!("{n} objects") });
        }
        for c in self.traffic.director.cars.iter().filter(|c| c.is_wreck() && c.sim.position.distance(me) < 250.0) {
            if f.wrecked.insert(c.id) {
                let v = act::vandal_value(&c.resource);
                gain += v;
                what.push("vehicle".to_owned());
                log::info!("act149: mayhem car {} {} wrecked at {:.0?} -> {}", c.id, c.resource, c.sim.position, act::money(v));
            }
        }
        // parked / entered cars (drive.rs, the ones that take damage and burn)
        for (id, name, p, w) in self.drive.cars149(self.player.physics()) {
            if w && p.distance(me) < 250.0 && f.wrecked.insert(DRV149 + id) {
                let v = act::vandal_value(name);
                gain += v;
                what.push("vehicle".to_owned());
                log::info!("act149: mayhem car {name} (drive {id}) wrecked at {p:.0?} -> {}", act::money(v));
            }
        }
        if gain > 0 {
            f.money += gain;
            log::info!("act149: mayhem +{} ({}) total {} / {}", act::money(gain), what.join(", "), act::money(f.money), act::money(lv.goal));
            f.last = Some((gain, what.join(", "), 3.0));
        }
        if f.money >= lv.goal { f.running = false; log::info!("act149: mayhem goal reached with {:.0} s left", f.left); self.mission.act145_call("act145_win"); return; }
        f.left -= dt;
        if f.left <= 0.0 { f.running = false; log::info!("act149: mayhem out of time at {}", act::money(f.money)); self.mission.act145_fail("ACT_VANDAL_TIME_FAIL_MSG"); }
    }

    // ------------------------------------------------------------ insurance fraud

    fn act145_fraud(&mut self, st: &mut State, run: &Run, dt: f32) {
        let lv = run.lv().clone();
        let me = self.player.position();
        let f = &mut st.fraud;
        if f.order.is_empty() {
            // GUESSED: which areas and in which order: the nearest to the player first, then always the nearest unused one.
            let mut left: Vec<usize> = (0..run.act.areas.len()).collect();
            let mut at = me;
            while f.order.len() < lv.spots.max(1) && !left.is_empty() {
                let k = (0..left.len()).min_by(|a, b| run.act.areas[left[*a]].0.distance(at).total_cmp(&run.act.areas[left[*b]].0.distance(at))).unwrap();
                at = run.act.areas[left[k]].0;
                f.order.push(left.remove(k));
            }
            f.left = lv.duration;
            log::info!("act145: fraud level {}: goal {} in {:.0} s, areas {:?}", run.level + 1, act::money(lv.goal), lv.duration, f.order);
            if let Some(i) = f.order.first() { self.mission.act145_call(&format!("act145_to{i}")); }
        }
        self.combat.ctl.inventory.selected = None; // no gun in the hand: both triggers are the dive
        let Some(&ai) = f.order.get(f.idx) else { return };
        let (c, r) = run.act.areas[ai];
        let inside = (me - c).with_y(0.0).length() < r;
        if inside && !f.inside {
            self.mission.act145_call(&format!("act145_in{ai}"));
            if !f.running { f.running = true; f.area_t = 0.0; }
            if !f.told { f.told = true; self.mission.act145_call("act145_msg_how"); } else { self.mission.act145_call("act145_msg_area"); }
        } else if !inside && f.inside {
            self.mission.act145_call("act145_go");
            self.mission.act145_call(&format!("act145_to{ai}"));
        }
        f.inside = inside;
        if let Some(l) = &mut f.last { l.2 -= dt; if l.2 <= 0.0 { f.last = None; } }
        // dive input: fire / aim (mouse buttons, pad triggers)
        let press = self.lmb || self.rmb;
        self.lmb = false; self.rmb = false;
        self.combat_in = Default::default();
        let limp = self.bikes.limp145();
        if limp.is_none() && f.dive.is_none() && press && !self.player.in_vehicle() && !self.combat.ctl.health.health.is_dead()
            && let Some(g) = self.entities.player_global().map(|g| g.to_vec()) {
            let model = self.entities.player_model();
            let v = self.player.velocity();
            let fwd = { let a = self.player.facing(); Vec3::new(-a.sin(), 0.0, -a.cos()) };
            let vel = if self.player.on_ground() { v.with_y(0.0) * 1.1 + fwd * 1.5 + Vec3::Y * 1.6 } else { v }; // GUESSED dive push
            if self.bikes.foot_crash124(g, model, vel, &mut self.player) {
                f.dive = Some((Dive::default(), me, vel, 0.0, inside));
                log::info!("act145: dive at {me:.1?} v {vel:.1?} (in the area {inside})");
            }
        }
        // act149: re-read after a dive started this frame (the stale None paid the dive out at once: every QA dive was $0)
        let limp = if fix149_on() { self.bikes.limp145() } else { limp };
        // the limp body: car hits and falls are money
        if let (Some((pel, alive_rag)), Some((d, from, last_v, cool, _))) = (limp, f.dive.as_mut()) {
            let v = self.ragdolls.player_vel145().unwrap_or(*last_v);
            *cool -= dt;
            d.t_ms += dt * 1000.0; // play150
            if alive_rag {
                let g = self.player.physics().raycast_static(pel, Vec3::NEG_Y, 60.0).map_or(0.0, |h| h.distance);
                if g > 0.8 { d.air_ms += dt * 1000.0; }
                d.distance = d.distance.max((pel - *from).with_y(0.0).length());
                if *cool <= 0.0 && let Some(h) = self.traffic.foot_hit124(pel - Vec3::Y * 0.5, v) && h.speed > 2.0 {
                    let n = h.push.normalize_or_zero();
                    // the car hands the body most of its speed (like CARHIT124: 0.6 of the car + a push out + up), GUESSED
                    let kick = h.vel * 0.75 + n * 1.5 + Vec3::Y * (1.5 + h.speed * 0.22).min(6.0);
                    self.ragdolls.player_kick145(kick);
                    let kg = self.traffic.director.cars.iter().find(|c| c.id == h.id).map_or(1500.0, |c| c.sim.mass);
                    { // play150 FRAUD150: retail contact money
                        let res = self.traffic.director.cars.iter().find(|c| c.id == h.id).map(|c| c.resource.to_ascii_lowercase()).unwrap_or_default();
                        d.base += act::contact150(h.speed, Some(kg), d.t_ms);
                        if act::combo150(h.speed, Some(kg)) { d.combo += 1; }
                        d.value = d.value.max(act::car_value150(&res));
                        d.civil |= ["police", "ambulance", "fire", "garbage"].iter().any(|k| res.contains(k));
                        log::info!("play150: fraud contact {res} {:.1} m/s {kg:.0} kg t {:.0} ms -> base {:.0} combo {} value {}", h.speed, d.t_ms, d.base, d.combo, d.value);
                    }
                    d.damage += h.speed * 2.237 * act::CRUSH_PER_SPEED * act::mass_mult(kg);
                    d.car = d.car.max(h.speed);
                    *cool = 0.5;
                    log::info!("act145: car {} hits the limp player at {:.1} m/s ({kg:.0} kg)", h.id, h.speed);
                } else {
                    // a fall / a wall: sudden loss of speed
                    let dv = (last_v.length() - v.length()).max(0.0);
                    if dv > 3.0 && *cool <= 0.25 { d.damage += dv * 2.237 * act::CRUSH_PER_SPEED; *cool = 0.3; d.base += act::contact150(dv, None, d.t_ms); if act::combo150(dv, None) { d.combo += 1; } } // play150
                }
                *last_v = v;
                let w = self.peds.positions().iter().filter(|p| p.distance(pel) < if act::fraud150_on() { 30.0 } else { 20.0 }).count() as u32; // play150: 30 m VERIFIED (exe, also: within ~47 deg of their view + line of sight, at most 10; not checked here)
                d.witnesses = d.witnesses.max(w);
                d.cop |= self.police.actors.list.iter().any(|a| a.alive && a.pos.distance(pel) < 30.0);
            }
        }
        // settled (get-up started) or over: pay
        if f.dive.is_some() && (limp.is_none() || limp.is_some_and(|l| !l.1)) {
            let (d, .., was_in) = f.dive.take().unwrap();
            let (m, bonus) = act::dive_money(&d);
            log::info!("act145: dive over {d:?} in area {was_in} -> {} {bonus:?}", act::money(m));
            if m > 0 && !was_in { self.mission.act145_call("act145_msg_no"); }
            else if m > 0 && f.running {
                f.money += m;
                let b: Vec<String> = bonus.iter().filter_map(|(t, v)| self.mission.string(t).map(|s| s.replace("\\n", "").replace("%ix", &format!("{v}x")).replace("%i", &v.to_string()).replace('\n', " ").trim().to_owned())).collect();
                f.last = Some((m, b.join(", "), 4.5));
            }
        }
        // limp = no health loss: "any damage that would be applied to you is instead turned into money"
        if limp.is_some() && !self.combat.ctl.health.health.is_dead() { self.combat.ctl.health.health.revive_full(); }
        if f.running {
            if f.money >= lv.goal { self.mission.act145_call("act145_win"); f.running = false; return; }
            if inside || f.idx == 0 { f.left -= dt; f.area_t += dt; } // "The Timer stops until you enter the new Scoring Area"
            if f.left <= 0.0 && f.dive.is_none() { f.running = false; self.mission.act145_fail("ACT_FRAUD_NO_TIME"); return; }
            if f.area_t >= AREA_S && f.idx + 1 < f.order.len() && f.dive.is_none() {
                f.idx += 1; f.area_t = 0.0; f.inside = false;
                self.mission.act145_call(&format!("act145_off{ai}"));
                self.mission.act145_call("act145_go");
                self.mission.act145_call(&format!("act145_to{}", f.order[f.idx]));
                self.mission.act145_call("act145_msg_move");
            }
        }
    }

    // ------------------------------------------------------------ QA (STILWATER_ACT145_QA only)

    fn act145_qa(&mut self, st: &mut State, dt: f32, cinematic: bool) -> Option<String> {
        let spec = std::env::var("STILWATER_ACT145_QA").unwrap_or_default();
        let q = st.qa.get_or_insert_with(|| {
            let mut p = spec.split(':');
            Qa { id: p.next().unwrap_or("").trim().to_ascii_lowercase(), level: p.next().and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).max(1) - 1, mode: p.next().unwrap_or("win").to_owned(), t: 0.0, step: 0, n: 0, st_t: 0.0, last_shot: -9.0 }
        });
        q.t += dt;
        q.st_t += dt;
        let tag = std::env::var("STILWATER_QA_TAG").unwrap_or_else(|_| "s145/act145/qa".into());
        macro_rules! shot { ($l:expr) => {{ q.n += 1; q.last_shot = q.t; Some(format!("{tag}_{:02}_{}", q.n, $l)) }}; }
        macro_rules! step { ($n:expr) => {{ log::info!("act145 qa: step {} -> {} at {:.1} s", q.step, $n, q.t); q.step = $n; q.st_t = 0.0; }}; }
        if q.t > std::env::var("STILWATER_ACT145_QA_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(260.0) { log::error!("act145 qa: TIMEOUT in step {}", q.step); self.flow_done = true; return None; }
        self.keys.remove(&KeyCode::KeyE);
        self.keys.remove(&KeyCode::Enter);
        let Some(acts) = st.acts.as_ref() else { return None };
        match q.step {
            0 => {
                // seed: the levels before the wanted one are done
                let Some(a) = acts.iter().find(|a| a.id == q.id) else { log::error!("act145 qa: no activity {}", q.id); self.flow_done = true; return None };
                if q.t < 3.0 { return None; }
                let mut p = Progress::default();
                for i in 0..q.level { p.complete(&a.id, i, a.levels[i].cash, a.levels[i].respect); }
                act::set_progress(p);
                let s: Place = a.start;
                // play177: look at the marker from a side with a free view (the hijack one had a warehouse wall at +Z)
                let o = s.pos + Vec3::Y * 1.2;
                let side = [Vec3::Z, Vec3::X, Vec3::NEG_X, Vec3::NEG_Z].into_iter().find(|d| self.player.physics().raycast_static(o, *d, 10.5).is_none() && self.player.physics().raycast_static(o + *d * 9.0, Vec3::Y, 30.0).is_none()).unwrap_or(Vec3::Z);
                crate::mission::Mission::teleport(&mut self.player, &mut self.camera, s.pos + side * 9.0 + Vec3::Y * 0.3, (-side.x).atan2(-side.z));
                self.camera.yaw_deg = side.x.atan2(side.z).to_degrees();
                step!(1);
            }
            1 => { if q.st_t > 9.0 && self.player.on_ground() { step!(2); return shot!("marker"); } }
            2 => {
                let a = acts.iter().find(|a| a.id == q.id).unwrap();
                if q.st_t < 0.6 { return None; }
                crate::mission::Mission::teleport(&mut self.player, &mut self.camera, a.start.pos + Vec3::new(0.3, 0.2, 0.8), 0.0);
                step!(3);
            }
            3 => { if q.st_t > 1.6 { step!(4); return shot!("prompt"); } }
            4 => { if q.st_t > 0.4 { self.keys.insert(KeyCode::KeyE); } if st.run.is_some() || q.st_t > 1.0 { self.keys.remove(&KeyCode::KeyE); step!(5); } }
            5 => {
                if st.run.is_none() { if q.st_t > 4.0 { log::error!("act145 qa: did not start"); self.flow_done = true; } return None; }
                if cinematic { if q.st_t > 6.0 && q.n < 4 && q.t - q.last_shot > 5.0 { return shot!("cutscene"); } if q.st_t > 14.0 { self.keys.insert(KeyCode::Enter); self.flow_skip = true; } return None; }
                if self.mission.script().is_some_and(|s| s.view().objective.is_some()) { step!(6); }
            }
            6 => { if q.st_t > 2.5 { step!(7); return shot!("started"); } }
            7 if q.mode == "cancel" => { self.keys.insert(KeyCode::Backspace); if self.mission.outcome().is_some() { self.keys.remove(&KeyCode::Backspace); step!(20); } }
            7 => {
                let r = st.run.as_ref()?;
                let (kind, l, del) = (r.act.kind, r.lv().clone(), r.act.delivery);
                if self.mission.outcome().is_some() { step!(20); return None; }
                match kind {
                    Kind::Hitman => {
                        let Some(a) = self.mission.actors.list.iter().find(|a| a.name.eq_ignore_ascii_case("act145_target")).map(|a| (a.pos, a.id, a.alive)) else {
                            if q.st_t > 1.0 && q.st_t < 1.0 + dt * 1.5 { crate::mission::Mission::teleport(&mut self.player, &mut self.camera, l.at.pos + Vec3::new(0.0, 0.3, 12.0), 0.0); }
                            return None;
                        };
                        if !a.2 { self.keys.remove(&KeyCode::KeyZ); self.lmb = false; if q.t - q.last_shot > 1.2 { return shot!("down"); } return None; }
                        if q.mode == "bot" { return None; }
                        // look at the target, then a real pull of the trigger (fire key) until it is dead
                        let me = self.player.position();
                        let to = a.0 - me;
                        if q.st_t < 6.0 { return None; }
                        if q.st_t < 6.0 + dt * 1.5 || to.length() > 14.0 && q.t - q.last_shot > 3.0 { let side = to.with_y(0.0).normalize_or(Vec3::Z); let at = a.0 - side * 5.0; crate::mission::Mission::teleport(&mut self.player, &mut self.camera, at + Vec3::Y * 0.3, (-side.x).atan2(-side.z)); return shot!("target_near"); }
                        let eye = self.camera.pos;
                        let aim = a.0 + Vec3::Y * 1.15 - eye;
                        self.camera.yaw_deg = (-aim.x).atan2(-aim.z).to_degrees();
                        self.camera.pitch_deg = (aim.y / aim.length().max(0.1)).asin().to_degrees();
                        if q.mode == "fail" { self.combat.ctl.inventory.selected = None; st.held.clear(); if q.st_t > 9.0 { self.mission.actors.on_hit(a.1, true, me); } return None; }
                        self.keys.insert(KeyCode::KeyZ);
                        if q.t - q.last_shot > 1.9 { log::info!("act145 qa: aim cam {:.2?} yaw {:.1} pitch {:.1} target {:.2?} hp {:.2}", eye, self.camera.yaw_deg, self.camera.pitch_deg, a.0, self.combat.target_hp_frac(a.1)); }
                        let k = (q.st_t * 2.5) as i32 % 2 == 0;
                        if k && !self.lmb { self.combat_in.fire_pressed = true; }
                        self.lmb = k;
                        if q.st_t > 25.0 { log::warn!("act145 qa: real shots did not kill in 19 s -> hit forced"); self.mission.actors.on_hit(a.1, true, me); }
                        if q.t - q.last_shot > 2.0 && q.n < 12 { return shot!("hunt"); }
                    }
                    Kind::Chop => {
                        if st.car == 1 {
                            let Some(id) = self.drive.driving_id() else { return None };
                            if q.mode == "fail" { if q.st_t < 4.0 { return None; } let p = if fix149_on() { self.player.physics().vehicle(id).map_or(self.player.position(), |v| v.sim.position + Vec3::Y * 0.6) } else { self.player.position() }; if fix149_on() { crate::drive::QA_PARK132.store(id.0 + 1, std::sync::atomic::Ordering::Relaxed); crate::drive::QA_KILL132.store(true, std::sync::atomic::Ordering::Relaxed); let _ = p; } else { self.combat.world_hits.push((p, 100000.0)); } /* act149: world hits from here never reached drive.rs -> phys132 QA kill */ return if q.t - q.last_shot > 1.0 && q.n < 14 { shot!("wreck") } else { None }; }
                            if q.st_t < 5.0 { return None; }
                            if q.last_shot < q.t - q.st_t { return shot!("have_car"); }
                            let p = self.player.physics().vehicle(id).map(|v| v.sim.position).unwrap_or_default();
                            if (p - del).length() > 60.0 { let y = del + Vec3::new(0.0, 0.6, 14.0); self.player.physics_mut().place_vehicle(id, y, 0.0); q.st_t = 3.0; return None; }
                            if q.t - q.last_shot < 4.0 { return None; }
                            if (p - del).length() > 4.0 { let n = shot!("at_shop"); self.player.physics_mut().place_vehicle(id, del + Vec3::Y * 0.5, 0.0); return n; }
                            return None;
                        }
                        let car = self.mission.veh_id47("act145_car").and_then(|id| self.player.physics().vehicle(id).map(|v| v.sim.position));
                        match car {
                            None => { if q.st_t > 1.0 && q.st_t < 1.0 + dt * 1.5 { crate::mission::Mission::teleport(&mut self.player, &mut self.camera, l.at.pos + Vec3::new(0.0, 0.3, 14.0), 0.0); } None::<String> }
                            Some(p) => {
                                let me = self.player.position();
                                if (p - me).length() > 5.0 { let s = (me - p).with_y(0.0).normalize_or(Vec3::Z); let at = p + s * 3.2; crate::mission::Mission::teleport(&mut self.player, &mut self.camera, at + Vec3::Y * 0.3, s.x.atan2(s.z)); q.last_shot = q.t; q.st_t = 6.0; return None; }
                                if q.t - q.last_shot < 2.5 { return None; }
                                let first = q.n < 5 || q.mode == "x";
                                if st.car == 0 && !self.player.in_vehicle() { crate::veh_enter::toggle_nearest53(&mut self.drive, &mut self.bikes, &mut self.helis, &self.player); }
                                q.st_t = 2.0;
                                return if first { shot!("car_found") } else { q.last_shot = q.t; None };
                            }
                        };
                    }
                    Kind::Hijack => { // act176
                        let (run, mode) = (r.clone(), q.mode.clone());
                        if let Some(l) = self.hijack176_qa(&mut st.hijack, &run, &mode, dt) && q.n < 30 { return shot!(l); }
                    }
                    Kind::Drug => { // act178
                        let mode = q.mode.clone();
                        if let Some(l) = self.traffick178_qa(&mut st.drug, &mode, dt) && q.n < 40 { return shot!(l); }
                    }
                    Kind::Race => { // act176
                        let (run, mode) = (r.clone(), q.mode.clone());
                        if let Some(l) = self.race176_qa(&mut st.race, &run, &mode, dt) && q.n < 24 { return shot!(l); }
                    }
                    Kind::Mayhem => {
                        // act149 QA: fail = the clock runs out; win = a heavy hit at a traffic car 12-45 m away every 2 s (vehdamage world hit)
                        if q.mode == "fail" { if st.fraud.running { st.fraud.left = st.fraud.left.min(if q.st_t < 6.0 { 8.0 } else { 0.0 }); } return if q.t - q.last_shot > 2.0 && q.n < 12 { shot!("mayhem") } else { None }; }
                        if q.st_t < 3.0 || !st.fraud.running { return None; }
                        if q.st_t > 5.0 {
                            q.st_t = 3.0;
                            let me = self.player.position();
                            // traffic cars take no damage here (director damage_* is never called): the drivable / parked cars do
                            let car = self.drive.cars149(self.player.physics()).filter(|c| !c.3 && (10.0..80.0).contains(&c.2.distance(me))).min_by(|a, b| a.2.distance(me).total_cmp(&b.2.distance(me))).map(|c| (c.0, c.1.to_owned(), c.2));
                            match car {
                                Some((id, n, p)) => {
                                    // world hits pushed here are cleared before drive.rs reads them: the phys132 QA kill switch instead
                                    log::info!("act149 qa: QA kill on drivable car {id} {n} at {p:.0?}");
                                    crate::drive::QA_PARK132.store(id as usize + 1, std::sync::atomic::Ordering::Relaxed);
                                    crate::drive::QA_KILL132.store(true, std::sync::atomic::Ordering::Relaxed);
                                    if p.distance(me) > 30.0 { let s = (me - p).with_y(0.0).normalize_or(Vec3::Z); crate::mission::Mission::teleport(&mut self.player, &mut self.camera, p + s * 14.0 + Vec3::Y * 0.3, s.x.atan2(s.z)); }
                                }
                                None => log::info!("act149 qa: no drivable car 10-80 m away"),
                            }
                            if q.n < 14 { return shot!("mayhem"); }
                        } else if st.fraud.last.as_ref().is_some_and(|l| l.2 > 2.6) && q.t - q.last_shot > 0.4 && q.n < 16 { return shot!("paid"); }
                    }
                    Kind::Fraud => {
                        if q.mode == "fail" { if st.fraud.running { st.fraud.left = st.fraud.left.min(if q.st_t < 14.0 { 8.0 } else { 0.0 }); } }
                        let f = &st.fraud;
                        if !f.running { if q.st_t > 1.0 && q.st_t < 1.0 + dt * 1.5 { let r = st.run.as_ref()?; let c = r.act.areas[*f.order.first()?].0; crate::mission::Mission::teleport(&mut self.player, &mut self.camera, c + Vec3::Y * 0.5, 0.0); } return None; }
                        // stand in front of the nearest moving car and dive
                        let limp = self.bikes.limp145().is_some();
                        if limp { if q.t - q.last_shot > 0.45 && q.n < 26 { return shot!("dive"); } return None; }
                        if f.last.as_ref().is_some_and(|l| l.2 > 4.0) && q.t - q.last_shot > 0.4 { return shot!("paid"); }
                        if q.st_t < 8.0 || !self.player.on_ground() { return None; }
                        let r = st.run.as_ref()?;
                        let c = r.act.areas[f.order[f.idx]];
                        let car = self.traffic.director.cars.iter().filter(|k| !k.kinematic && k.sim.velocity.length() > 7.0 && (k.sim.position - c.0).with_y(0.0).length() < c.1 - 15.0).max_by(|a, b| a.sim.velocity.length().total_cmp(&b.sim.velocity.length())).map(|k| (k.sim.position, k.sim.velocity));
                        if let Some((p, v)) = car {
                            let spot = p + v * if fix149_on() { 0.4 } else { 0.75 }; // act149: 0.75 s ahead = traffic braked before the hit
                            let y = self.player.physics().raycast_static(spot + Vec3::Y * 3.0, Vec3::NEG_Y, 8.0).map_or(p.y, |h| h.point.y);
                            let fwd = v.normalize_or(Vec3::Z);
                            self.player.place(Vec3::new(spot.x, y + 0.05, spot.z), fwd.x.atan2(fwd.z));
                            self.lmb = true;
                            q.st_t = 4.0;
                        } else if q.t - q.last_shot > 6.0 && q.n < 30 { return shot!("waiting"); }
                    }
                }
            }
            20 => { if q.st_t > 1.0 { step!(21); return shot!("end_a"); } }
            21 => { if q.st_t > 4.2 { step!(22); return shot!("end_b"); } }
            22 => { if q.st_t > 1.0 && q.st_t % 1.5 < dt * 1.2 { self.keys.insert(KeyCode::Enter); } if st.run.is_none() { self.keys.remove(&KeyCode::Enter); step!(23); } else if q.st_t > 3.0 && q.st_t < 3.0 + dt * 1.2 { return shot!("end_c"); } }
            23 => { if q.st_t > 2.5 { let p = act::progress(); log::info!("act145 qa: RESULT {} {} levels done {} respect {} cash {} mission back {} active {} missions_done {:?}", q.id, q.mode, p.count(&q.id), p.respect, self.combat.ctl.wallet.cash, self.mission.name(), self.mission.active(), self.saves.missions_done); step!(24); return shot!("freeroam"); } }
            // act176: save + load in the live game (snapshot -> file -> forget everything -> apply), then the marker shows the next level
            24 if std::env::var("STILWATER_ACT176_SAVE").is_ok_and(|v| v.trim() == "1") => {
                if q.st_t < 1.0 { return None; }
                let path = std::path::Path::new("out/s176/act176/qa_live.save");
                let g = self.saves.snapshot(&self.player, &self.combat, &self.shops, self.look.hour, crate::savefile::SaveSource::PauseMenu);
                let was = (act::progress(), self.combat.ctl.wallet.cash);
                let ok = crate::savefile::encode(&g).ok().and_then(|b| std::fs::write(path, &b).ok()).is_some();
                act::set_progress(Progress::default());
                self.combat.ctl.wallet.cash = 0;
                match std::fs::read(path).ok().and_then(|b| crate::savefile::decode(&b).ok()) {
                    Some(g) => { self.saves.apply(&g, &mut self.player, &mut self.camera, &mut self.combat, &mut self.shops); }
                    None => log::error!("act176 qa: the save file could not be read"),
                }
                let now = (act::progress(), self.combat.ctl.wallet.cash);
                log::info!("act176 qa: SAVE + LOAD written {ok}, same {}: levels {} respect {} cash {}", was == now, now.0.count(&q.id), now.0.respect, now.1);
                let a = acts.iter().find(|a| a.id == q.id)?;
                crate::mission::Mission::teleport(&mut self.player, &mut self.camera, a.start.pos + Vec3::new(0.3, 0.2, 0.8), 0.0);
                step!(25);
            }
            25 => { if q.st_t > 4.0 { step!(26); return shot!("after_load"); } }
            _ => { if q.st_t > 1.5 { self.flow_done = true; } }
        }
        None
    }
}
