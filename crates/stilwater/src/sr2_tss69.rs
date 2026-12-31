// SPDX-License-Identifier: Apache-2.0
//! next69: retail natives the story missions after tss02 need (tss03 'Down Payment' first). New file, owner next69.
//! Registered from sr2_store67::natives67 (every mission). STILWATER_TSS69=0 = old (stubs).
//!
//! RETAIL (VERIFIED, tss03.lua s55 dump): objective_text(0, tag, n, total) = HUD counter ('tss03_samedi_left' 3/14);
//! on_mover_destroyed(cb, mover) -> cb(mover, human) when a mesh mover (shanty) is destroyed; marker_add_mover /
//! marker_remove_mover = kill marker on a mover.
//! GUESSED: the objective counter text = the string with its %d / {0} {1} filled (or ' n/total' appended when the
//! string has no slot); mover destruction itself is not simulated yet (QA: STILWATER_TSS69_QA_DESTROY="t:mover,..."
//! on the mission clock fires the retail callback like a destroyed mover).
use crate::sr2_mission::Io;
use mlua::{MultiValue, Value};
use sr_script::ScriptHost;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_TSS69").map_or(true, |v| v.trim() != "0"))
}

thread_local! {
    /// lowercase mover -> (callback, original name)
    static MOVERS: RefCell<HashMap<String, (String, String)>> = RefCell::new(HashMap::new());
    static QA_DONE: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
    /// story75 FIRED75: human (lowercase) -> (callback, human as given, player shots at registration)
    static FIRED75: RefCell<HashMap<String, (String, String, u32)>> = RefCell::new(HashMap::new());
}

fn s(a: &MultiValue, i: usize) -> Option<String> {
    match a.get(i)? { Value::String(x) => Some(x.to_string_lossy().to_string()), Value::Integer(n) => Some(n.to_string()), Value::Number(n) => Some(format!("{}", *n as i64)), _ => None }
}

pub(crate) fn fill(text: &str, args: &[String]) -> String {
    let mut t = text.to_string();
    let mut used = false;
    for (i, a) in args.iter().enumerate() {
        for slot in [format!("{{{i}}}"), format!("[{i}]")] { if t.contains(&slot) { t = t.replace(&slot, a); used = true; } }
        for slot in ["%d", "%s", "%i"] { if let Some(p) = t.find(slot) { t.replace_range(p..p + 2, a); used = true; break; } }
    }
    if !used && !args.is_empty() { t = format!("{t} {}", args.join("/")); }
    t
}

/// story75: STILWATER_FIRED75 (=0 old stub; default OFF until a verified user-path run) - retail on_weapon_fired for the player.
pub(crate) fn fired75_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FIRED75").is_ok_and(|v| v.trim() == "1"))
}

pub(crate) fn natives69(h: &ScriptHost, io: &Rc<RefCell<Io>>) -> mlua::Result<()> {
    if !on() { return Ok(()); }
    MOVERS.with(|m| m.borrow_mut().clear());
    HP72.with(|h| h.borrow_mut().clear()); // story72: mission (re)start - shanties whole again
    DOWN72.with(|d| d.borrow_mut().clear());
    let back: Vec<String> = HIDE72.with(|h| h.borrow_mut().drain().map(|(c, _)| c).collect());
    DIRTY72.with(|d| d.borrow_mut().extend(back));
    QA_DONE.with(|q| q.borrow_mut().clear());
    let io2 = io.clone();
    h.register("objective_text", move |_, a| {
        let tag = s(&a, 1).unwrap_or_default();
        let args: Vec<String> = (2..a.len()).filter_map(|i| s(&a, i)).collect();
        let mut st = io2.borrow_mut();
        let text = st.text(&tag).map(|t| fill(&t, &args)).unwrap_or_else(|| format!("{tag} {}", args.join("/")));
        log::info!("tss69 lua: objective_text({tag}, {args:?}) = {text:?}");
        st.objective = Some(text);
        Ok(MultiValue::new())
    })?;
    h.register("on_mover_destroyed", move |_, a| {
        let cb = s(&a, 0).unwrap_or_default();
        let mv = s(&a, 1).unwrap_or_default();
        log::info!("tss69 lua: on_mover_destroyed({cb:?}, {mv})");
        MOVERS.with(|m| { let mut m = m.borrow_mut(); if cb.is_empty() { m.remove(&mv.to_ascii_lowercase()); } else { m.insert(mv.to_ascii_lowercase(), (cb, mv.clone())); } });
        Ok(MultiValue::new())
    })?;
    let io3 = io.clone();
    h.register("ingame_effect_add_mover", move |_, a| {
        if let Some(mv) = s(&a, 0) { io3.borrow_mut().markers.insert(mv.to_ascii_lowercase(), true); }
        Ok(MultiValue::new())
    })?;
    let io4 = io.clone();
    h.register("ingame_effect_remove_mover", move |_, a| {
        if let Some(mv) = s(&a, 0) { io4.borrow_mut().markers.remove(&mv.to_ascii_lowercase()); }
        Ok(MultiValue::new())
    })?;
    // tss03 bums (tss03_regenerate_bums / tss03_eliminate_bums): character_hidden / npc_in_player_fov / character_show
    let io5 = io.clone();
    h.register("character_hidden", move |_, a| {
        let n = s(&a, 0).unwrap_or_default().to_ascii_lowercase();
        let st = io5.borrow();
        Ok(MultiValue::from_iter([Value::Boolean(st.chars.contains_key(&n) && !st.shown.contains(&n))]))
    })?;
    h.register("npc_in_player_fov", move |_, _| Ok(MultiValue::from_iter([Value::Boolean(false)])))?; // GUESSED: never in view (no camera here)
    let io6 = io.clone();
    h.register("character_show", move |_, a| {
        let n = s(&a, 0).unwrap_or_default().to_ascii_lowercase();
        let mut st = io6.borrow_mut();
        if st.chars.contains_key(&n) && st.shown.insert(n.clone()) {
            st.spawn.push(n.clone());
            if let Some((_, _, nav, grp)) = st.chars.get(&n).cloned() && let Some(&(p, yaw)) = st.navs.get(&nav.to_ascii_lowercase()) {
                st.actors.insert(n.clone(), crate::sr2_mission::Actor { pos: p, yaw, group: grp, ..Default::default() });
            }
            log::info!("tss69 lua: character_show({n})");
        }
        Ok(MultiValue::new())
    })?;
    // story75 FIRED75: retail on_weapon_fired(cb, human) - cb(human, weapon, "firearm") on the player's next firearm shot (tss01 blazing /
    // tutorial callbacks, tss03_attack_now: the Samedi patrol attacks on the first shot). Melee swings do not call it (GUESSED; every
    // retail callback returns unless name == "firearm"). Player only (NPC humans stay stubs). "" = unregister. =0 old (stub).
    FIRED75.with(|f| f.borrow_mut().clear());
    h.register("on_weapon_fired", move |_, a| {
        let cb = s(&a, 0).unwrap_or_default();
        let who = s(&a, 1).unwrap_or_default();
        if !fired75_on() || !who.eq_ignore_ascii_case(crate::sr2_combat::PLAYER) { return Ok(MultiValue::new()); }
        let n = crate::sr2_gun70::shots75();
        log::info!("story75 lua: on_weapon_fired({cb:?}, {who}) at player shot {n}");
        FIRED75.with(|f| { let mut f = f.borrow_mut(); if cb.is_empty() { f.remove(&who.to_ascii_lowercase()); } else { f.insert(who.to_ascii_lowercase(), (cb, who.clone(), n)); } });
        Ok(MultiValue::new())
    })?;
    // story72 SHANTY72: retail tss03_destroy_the_shanties set_current_hit_points(shanty, 375 | 2) - movers get hit points here,
    // everything else goes to sr2_combat as before (sr2_mission.rs registration).
    h.register("set_current_hit_points", move |_, a| {
        let n = s(&a, 0).unwrap_or_default();
        let v = match a.get(1) { Some(Value::Integer(i)) => *i as f32, Some(Value::Number(x)) => *x as f32, _ => return Ok(MultiValue::new()) };
        if shanty72_on() && MOVERS.with(|m| m.borrow().contains_key(&n.to_ascii_lowercase())) {
            HP72.with(|h| { h.borrow_mut().insert(n.to_ascii_lowercase(), v.max(1.0)); });
            log::info!("tss69 lua: set_current_hit_points(mover {n}, {v})");
        } else { crate::sr2_combat::set_health(&n, v); }
        Ok(MultiValue::new())
    })?;
    Ok(())
}

/// story72: STILWATER_SHANTY72 (=0 old). The player can destroy the tss03 shanties (retail objective 'Destroy the shanties',
/// tss03_destroy_the_shanties: marker_add_mover + on_mover_destroyed + set_current_hit_points 375 (2 with human shields)).
/// RETAIL (VERIFIED): mover -> object name -> chunk from <mission>.cts #Movers; the object is a level instance of that chunk
/// (story71 probe: ShantyA08 .. in sr2_ug_chunk104_st). GUESSED: damage = each player melee swing / thrown or hit NPC
/// within 4.5 m of the shanty origin (75 hp a swing, 125 a thrown body), a player gunshot hit is not traced against
/// movers yet; a destroyed shanty is hidden (its chunk re-installs without the instance, no debris / fire yet).
pub(crate) fn shanty72_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SHANTY72").map_or(false, |v| v.trim() == "1")) // story72: default OFF until verified
}

#[derive(Clone)]
struct Mv72 { chunk: String, inst: Option<usize>, pos: Option<glam::Vec3> }

thread_local! {
    static MV72: RefCell<HashMap<String, Mv72>> = RefCell::new(HashMap::new());
    static MV72_DONE: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static HP72: RefCell<HashMap<String, f32>> = RefCell::new(HashMap::new());
    static HIDE72: RefCell<HashMap<String, std::collections::HashSet<usize>>> = RefCell::new(HashMap::new());
    static DIRTY72: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static SWING72: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static DOWN72: RefCell<std::collections::HashSet<String>> = RefCell::new(std::collections::HashSet::new());
}

/// story72: resolve the movers of `<mission>.cts` (mission = mover prefix before '_') to chunk instances (engine-space origin).
fn mv72(mover: &str) -> Option<Mv72> {
    let lo = mover.to_ascii_lowercase();
    if let Some(m) = MV72.with(|m| m.borrow().get(&lo).cloned()) { return Some(m); }
    let mission = lo.split('_').next()?.to_string();
    if MV72_DONE.with(|d| d.borrow().contains(&mission)) { return None; }
    MV72_DONE.with(|d| d.borrow_mut().push(mission.clone()));
    let inst = sr_formats::sr2_tables::Sr2Install::find_default()?;
    let d = inst.read(&format!("{mission}.cts"))?;
    let mut rows: Vec<(String, String, String)> = Vec::new(); // mover, object, chunk
    for line in String::from_utf8_lossy(&d).lines() {
        let l = line.trim();
        let ll = l.to_ascii_lowercase(); // retail: '$Mover:' '$Object Name:' '$Chunk:' (8782: case differs per file)
        let val = |p: &str| ll.starts_with(p).then(|| l[p.len()..].trim().trim_matches('"').to_string());
        if let Some(v) = val("$mover:") { rows.push((v.to_ascii_lowercase(), String::new(), String::new())); }
        else if let Some(v) = val("$object name:") { if let Some(r) = rows.last_mut() && r.1.is_empty() { r.1 = v; } }
        else if let Some(v) = val("$chunk:") { if let Some(r) = rows.last_mut() && r.2.is_empty() { r.2 = v.to_ascii_lowercase(); } }
    }
    let mut cpus: HashMap<String, Option<Vec<u8>>> = HashMap::new();
    for (mv, obj, ch) in rows {
        if obj.is_empty() || ch.is_empty() { continue; }
        let cpu = cpus.entry(ch.clone()).or_insert_with(|| inst.read(&format!("{ch}.chunk_pc")));
        let (mut idx, mut pos) = (None, None);
        if let Some(cpu) = cpu.as_ref() {
            let ip = crate::sr2_cutscene::chunk_instance_positions(cpu);
            if let Some((_, i)) = crate::sr2_cutscene::chunk_hide_instances(cpu, &[obj.clone()]).first() { idx = Some(*i); pos = ip.get(*i).map(|p| glam::Vec3::new(-p.x, p.y, p.z)); }
        }
        log::info!("story72: mover {mv} = {obj} in {ch}: instance {idx:?} pos {pos:?}");
        MV72.with(|m| { m.borrow_mut().insert(mv, Mv72 { chunk: ch, inst: idx, pos }); });
    }
    MV72.with(|m| m.borrow().get(&lo).cloned())
}

/// story72: hide a destroyed mover's level instance (sr2_map re-installs the chunk without it).
fn hide72(mover: &str) {
    if !shanty72_on() { return; }
    let Some(m) = mv72(mover) else { return };
    let Some(i) = m.inst else { return };
    HIDE72.with(|h| { h.borrow_mut().entry(m.chunk.clone()).or_default().insert(i); });
    DIRTY72.with(|d| { let mut d = d.borrow_mut(); if !d.contains(&m.chunk) { d.push(m.chunk.clone()); } });
    log::info!("story72: shanty {mover} hidden (instance {i} of {})", m.chunk);
}

/// story72 (sr2_map install hook): level instances of `chunk` hidden because their mover was destroyed.
pub(crate) fn hidden72(chunk: &str) -> std::collections::HashSet<usize> { HIDE72.with(|h| h.borrow().get(chunk).cloned().unwrap_or_default()) }
/// story72 (sr2_map hook): chunks to re-install (a mover in them was destroyed).
pub(crate) fn take_dirty72() -> Vec<String> { DIRTY72.with(|d| std::mem::take(&mut *d.borrow_mut())) }

/// story72: per mission frame - player melee swings near a live shanty mover take its hit points; 0 = destroyed (retail callback).
fn damage72(io: &Rc<RefCell<Io>>) {
    if !shanty72_on() { return; }
    let live: Vec<String> = MOVERS.with(|m| m.borrow().values().map(|(_, o)| o.clone()).collect());
    if live.is_empty() { return; }
    let atk = crate::sr2_combat::attack69(crate::sr2_combat::PLAYER).is_some();
    let swing = atk && !SWING72.with(|s| s.get());
    SWING72.with(|s| s.set(atk));
    // NPCs downed (thrown / knocked) next to a shanty count as a human-shield toss (retail: 2 hp with human shields)
    let downed: Vec<(String, glam::Vec3)> = crate::sr2_combat::walkers69().into_iter().filter(|w| w.3 && w.0 != crate::sr2_combat::PLAYER).map(|w| (w.0, w.1)).collect();
    let thrown: Vec<glam::Vec3> = DOWN72.with(|d| { let mut d = d.borrow_mut(); let new: Vec<glam::Vec3> = downed.iter().filter(|w| !d.contains(&w.0)).map(|w| w.1).collect(); *d = downed.iter().map(|w| w.0.clone()).collect(); new }); // just went down
    let Some((pp, _)) = crate::sr2_combat::pos(crate::sr2_combat::PLAYER) else { return };
    for mv in live {
        let Some(m) = mv72(&mv) else { continue };
        let Some(p) = m.pos else { continue };
        let near = |q: glam::Vec3, r: f32| glam::Vec2::new(q.x - p.x, q.z - p.z).length() < r && (q.y - p.y).abs() < 4.0;
        let mut dmg = 0.0;
        if swing && near(pp, 4.5) { dmg += 75.0; }
        if thrown.iter().any(|q| near(*q, 3.0)) { dmg += 125.0; }
        if dmg <= 0.0 { continue; }
        let lo = mv.to_ascii_lowercase();
        let hp = HP72.with(|h| { let mut h = h.borrow_mut(); let e = h.entry(lo).or_insert(375.0); *e -= dmg; *e });
        log::info!("story72: shanty {mv} hit {dmg} -> hp {hp:.0}");
        if hp <= 0.0 { mover_destroyed(io, &mv, "#PLAYER1#"); }
    }
}

/// A mover was destroyed (QA now; later the combat / explosion code): fire the retail callback(mover, human).
pub(crate) fn mover_destroyed(io: &Rc<RefCell<Io>>, mover: &str, by: &str) -> bool {
    let Some((cb, orig)) = MOVERS.with(|m| m.borrow_mut().remove(&mover.to_ascii_lowercase())) else { return false };
    log::info!("tss69: mover {orig} destroyed by {by} -> {cb}");
    hide72(&orig); // story72: the destroyed shanty disappears
    io.borrow_mut().fire.push((cb, vec![orig, by.to_string()]));
    true
}

/// per mission frame (called from sr2_store67::frame67): QA destroy timeline.
pub(crate) fn frame69(io: &Rc<RefCell<Io>>) {
    if !on() { return; }
    damage72(io); // story72
    if fired75_on() { // story75 FIRED75: the player fired a firearm since on_weapon_fired was registered -> queue the callback
        let n = crate::sr2_gun70::shots75();
        let hits: Vec<(String, String)> = FIRED75.with(|f| f.borrow_mut().iter_mut().filter(|(_, v)| n > v.2).map(|(_, v)| { v.2 = n; (v.0.clone(), v.1.clone()) }).collect());
        for (cb, who) in hits {
            let w = crate::sr2_gun70::current().unwrap_or_default();
            log::info!("story75: player fired {w} (shot {n}) -> on_weapon_fired {cb}");
            io.borrow_mut().fire.push((cb, vec![who, w, "firearm".into()]));
        }
    }
    let Ok(spec) = std::env::var("STILWATER_TSS69_QA_DESTROY") else { return };
    let t = io.borrow().t;
    for (i, it) in spec.split(',').enumerate() {
        let Some((at, mv)) = it.split_once(':') else { continue };
        let Ok(at) = at.trim().parse::<f32>() else { continue };
        if t < at || QA_DONE.with(|q| q.borrow().contains(&i)) { continue; }
        QA_DONE.with(|q| q.borrow_mut().push(i));
        let ok = mover_destroyed(io, mv.trim(), "#PLAYER1#");
        log::info!("tss69 QA: destroy {mv} at mission t {t:.1}: callback {ok}");
    }
}

thread_local! {
    /// mission name -> its underground / interior chunks (retail <mission>.cts `$Chunk:` of movers etc.)
    static CHUNKS69: RefCell<HashMap<String, Vec<String>>> = RefCell::new(HashMap::new());
}

/// next69: chunks a mission needs resident that the city stream never loads (tss03 shantytown = sr2_ug_chunk104_ST:
/// without it the player falls through the world at the shantytown trigger, job cutscene10_8168). RETAIL (VERIFIED
/// tss03.cts #Movers `$Chunk: "sr2_ug_chunk104_ST"`). GUESSED: every `$Chunk` of the mission cts named sr2_ug_* /
/// sr2_int* is installed + pinned while the mission runs. Hook: sr2_map update (installs, pins).
pub(crate) fn want_chunks69(m: Option<&crate::sr2_mission::Sr2Mission>) -> Vec<String> {
    if !on() { return Vec::new(); }
    let Some(m) = m else { return Vec::new() };
    let name = m.name.to_ascii_lowercase();
    if let Some(v) = CHUNKS69.with(|c| c.borrow().get(&name).cloned()) { return v; }
    let mut v: Vec<String> = Vec::new();
    if let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() && let Some(d) = inst.read(&format!("{name}.cts")) {
        for line in String::from_utf8_lossy(&d).lines() {
            let l = line.trim();
            let Some(r) = l.strip_prefix("$Chunk:") else { continue };
            let c = r.trim().trim_matches('"').to_ascii_lowercase();
            if (c.starts_with("sr2_ug_") || c.starts_with("sr2_int")) && !v.contains(&c) { v.push(c); }
        }
    }
    if ug71() { // story71: the neighbouring underground chunks (job 8600 probe, retail chunk data)
        for (base, extra) in UG71 { if v.iter().any(|c| c == base) { for e in *extra { if !v.iter().any(|c| c == e) { v.push(e.to_string()); } } } }
    }
    log::info!("tss69: mission {name} keeps chunks resident: {v:?}");
    CHUNKS69.with(|c| c.borrow_mut().insert(name, v.clone()));
    v
}

/// story71: STILWATER_UG71 (=0 old). RETAIL (VERIFIED, job cutscene10_8600 offline probe of the chunk archives): the tss03
/// shantytown floor under tss03_$trig_shanty / the Samedi + bum navpoints is NOT in sr2_ug_chunk104_ST (it has a hole there)
/// but in sr2_ug_chunk104_st_hq (coll 662 tris within 6 m of trig_shanty, y -24..-12.7); the stairs / tunnel of $t000..$t002
/// are sr2_ug_chunk093_st (coll 139 tris at $t002, y -9.6). _hq2 / _hq3 = the same room in later states (Saints HQ crib
/// upgrades; GUESSED from their shape: ring/fountain floor). sr2_ug_chunk104b_st = the adjoining west caverns.
/// GUESSED: which hq state retail streams is decided outside the mission (crib upgrade level); before / during tss03 = _hq.
pub(crate) const UG71: &[(&str, &[&str])] = &[("sr2_ug_chunk104_st", &["sr2_ug_chunk093_st", "sr2_ug_chunk104_st_hq", "sr2_ug_chunk104b_st"])];
pub(crate) fn ug71() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_UG71").map_or(true, |v| v.trim() != "0")) // story72: default ON (=0 old) - VERIFIED job 8782 walk church -> stairs -> trig_shanty, no GOD68, no fall
}

thread_local! { static PROBE70: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) }; }

/// next70: STILWATER_TSS70_PROBE=1 - every 2 s while a mission pins chunks: are their statics in the physics world,
/// what is under the player and under fixed tss03 shantytown points (job cutscene10_8169: player fell through at trig_shanty).
pub(crate) fn probe70(ph: &sr_physics::PhysicsWorld, pos: glam::Vec3, grounded: bool, m: Option<&crate::sr2_mission::Sr2Mission>, dt: f32) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("STILWATER_TSS70_PROBE").is_ok_and(|v| v.trim() == "1")) { return; }
    let t = PROBE70.with(|c| { let t = c.get() + dt; c.set(if t > 2.0 { 0.0 } else { t }); t });
    if t <= 2.0 { return; }
    let chunks = want_chunks69(m);
    let st: Vec<(String, bool)> = chunks.iter().flat_map(|c| [c.clone(), format!("{c}#r70")]).map(|c| { let h = ph.has_static(&c); (c, h) }).collect();
    let down = |p: glam::Vec3| ph.raycast_static(p, glam::Vec3::NEG_Y, 120.).map(|h| (h.point.y * 10.).round() / 10.);
    let pts = [glam::Vec3::new(-192.85, 0., -34.39), glam::Vec3::new(-166.9, 0., -88.6), glam::Vec3::new(-148.9, 0., -81.6), glam::Vec3::new(-162.2, 0., -10.9)];
    let under: Vec<_> = pts.iter().map(|p| (p.x, p.z, down(*p + glam::Vec3::Y * -5.), down(*p + glam::Vec3::Y * -12.), down(*p + glam::Vec3::Y * -19.))).collect();
    log::info!("tss70 probe: player {:.1} {:.1} {:.1} grounded {grounded} under {:?} statics {st:?} n {} | pts(y-5,-12,-19) {under:?}", pos.x, pos.y, pos.z, down(pos + glam::Vec3::Y * 1.0), ph.static_count());
}

thread_local! { static RCOL70: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) }; static FAIL70: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) }; }

/// next70: STILWATER_TSS70 (=0 old). Job cutscene10_8380 probe: sr2_ug_chunk104_ST's decoded static collision has NO
/// floor under tss03_$trig_shanty / $t002 (raycasts from y-5 down 120 m hit nothing) while the cavern is rendered there ->
/// the player falls through the shantytown. GUESSED stand-in (retail = havok shapes we do not decode yet): a
/// mission-pinned underground chunk also gets its render triangles as a static collider '<chunk>#r70'.
pub(crate) fn on70() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_TSS70").map_or(false, |v| v.trim() == "1")) // coord70: default OFF (=1 on) - job 8381: still falls through at trig_shanty (y -52)
}

/// next70: does mission chunk `c` still need its render collider (sr2_map hook)?
pub(crate) fn need70(ph: &sr_physics::PhysicsWorld, c: &str) -> bool {
    if !on70() || !c.starts_with("sr2_ug_") { return false; }
    let key = format!("{c}#r70");
    !ph.has_static(&key) && !FAIL70.with(|f| f.borrow().contains(&key))
}

pub(crate) fn ug_col70(ph: &mut sr_physics::PhysicsWorld, name: &str, ch: &crate::sr2_chunk::CityChunk) {
    let key = format!("{name}#r70");
    let near = |p: &[f32; 3]| (p[0] + 192.85).abs() < 12. && (p[2] + 34.39).abs() < 12.;
    let bb = |v: &[[f32; 3]]| v.iter().fold((glam::Vec3::splat(f32::MAX), glam::Vec3::splat(f32::MIN)), |(lo, hi), p| (lo.min((*p).into()), hi.max((*p).into())));
    let cn = ch.collision_triangles.iter().filter(|t| near(&ch.collision_vertices[t[0] as usize])).count();
    let rn = ch.mesh.indices.chunks_exact(3).filter(|t| near(&ch.mesh.positions[t[0] as usize])).count();
    log::info!("tss70: {name}: collision bbox {:?} ({} tris, {cn} near trig_shanty) render bbox {:?} ({} tris, {rn} near trig_shanty)",
        bb(&ch.collision_vertices), ch.collision_triangles.len(), bb(&ch.mesh.positions), ch.mesh.indices.len() / 3);
    let tris: Vec<[u32; 3]> = ch.mesh.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
    let t0 = std::time::Instant::now();
    match ph.add_static_mesh(&key, &ch.mesh.positions, &tris) {
        Ok(n) => { log::info!("tss70: {key}: render collider {n} tris in {:.2} s", t0.elapsed().as_secs_f32()); RCOL70.with(|r| r.borrow_mut().push(key)); ph.sync(); }
        Err(e) => { log::warn!("tss70: {key}: {e}"); FAIL70.with(|f| f.borrow_mut().push(key)); }
    }
}

/// next70: drop '<chunk>#r70' colliders whose chunk is no longer resident.
pub(crate) fn ug_col70_gc(ph: &mut sr_physics::PhysicsWorld) {
    if RCOL70.with(|r| r.borrow().is_empty()) { return; }
    RCOL70.with(|r| r.borrow_mut().retain(|k| {
        let c = k.trim_end_matches("#r70");
        if ph.has_static(c) { true } else { ph.remove_static(k); log::info!("tss70: {k} removed (chunk gone)"); false }
    }));
}

/// story71: offline probe (cargo test -p stilwater story71_ug -- --ignored --nocapture): which SR2 chunk holds the tss03
/// shantytown floor under tss03_$trig_shanty (job 8381: sr2_ug_chunk104_ST has no collision / render tris within 12 m).
#[cfg(test)]
mod story71_probe {
    #[test]
    #[ignore]
    fn story71_ug() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("story71: no SR2 install"); return };
        let out = std::path::PathBuf::from(r"..\..\..\_engine_scratch\s71\story71");
        let _ = std::fs::create_dir_all(&out);
        let mut stems: Vec<String> = Vec::new();
        for v in &inst.vpps {
            let vn = v.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            for e in &v.entries {
                let n = e.name.to_ascii_lowercase();
                if n.contains("_ug") || n.contains("chunk104") || n.contains("shanty") || n.contains("tss03") {
                    println!("story71 member {vn} {} {}", e.name, e.size);
                    if let Some(s) = n.strip_suffix(".chunk_pc") && !stems.contains(&s.to_string()) { stems.push(s.to_string()); }
                }
            }
        }
        // retail tss03.cts navpoints (engine = -x)
        let navs: [(&str, f32, f32, f32); 10] = [("trig_entry", 140.17, -4.0, -22.16), ("t000", 152.71, -3.87, -5.29), ("t001", 141.32, -3.85, 2.06), ("t002", 162.23, -9.56, -10.86),
            ("trig_shanty", 192.85, -18.67, -34.39), ("samedi001", 179.69, -17.68, -86.25), ("samedi003", 166.89, -23.59, -88.58), ("samedi006", 181.88, -23.75, -65.24), ("bum003", 210.63, -23.43, -60.54), ("bum002", 230.05, -23.32, -96.12)];
        for st in &stems {
            let (Some(cpu), Some(gpu)) = (inst.read(&format!("{st}.chunk_pc")), inst.read(&format!("{st}.g_chunk_pc"))) else { println!("story71 {st}: missing cpu/gpu"); continue };
            let hb: Vec<f32> = (0..12).map(|i| f32::from_le_bytes(cpu[200 + i * 4..204 + i * 4].try_into().unwrap())).collect();
            let ch = match crate::sr2_chunk::decode(&cpu, &gpu, st) { Ok(c) => c, Err(e) => { println!("story71 {st}: decode error {e}"); continue } };
            let bb = |v: &[[f32; 3]]| v.iter().fold(([f32::MAX; 3], [f32::MIN; 3]), |(mut lo, mut hi), p| { for k in 0..3 { lo[k] = lo[k].min(p[k]); hi[k] = hi[k].max(p[k]); } (lo, hi) });
            let ip = crate::sr2_cutscene::chunk_instance_positions(&cpu);
            println!("story71 {st}: header@200 {hb:?} coll {:?} ({} tris) render {:?} ({} tris) instances {}", bb(&ch.collision_vertices), ch.collision_triangles.len(), bb(&ch.mesh.positions), ch.mesh.indices.len() / 3, ip.len());
            for (nm, x, y, z) in navs {
                let p = glam::Vec3::new(-x, y, z);
                let cen = |v: &[[f32; 3]], t: [u32; 3]| (glam::Vec3::from(v[t[0] as usize]) + glam::Vec3::from(v[t[1] as usize]) + glam::Vec3::from(v[t[2] as usize])) / 3.0;
                let near = |c: glam::Vec3| (glam::Vec2::new(c.x, c.z) - glam::Vec2::new(p.x, p.z)).length() < 6.0;
                let cy: Vec<f32> = ch.collision_triangles.iter().map(|t| cen(&ch.collision_vertices, *t)).filter(|c| near(*c)).map(|c| c.y).collect();
                let ry: Vec<f32> = ch.mesh.indices.chunks_exact(3).map(|t| cen(&ch.mesh.positions, [t[0], t[1], t[2]])).filter(|c| near(*c)).map(|c| c.y).collect();
                let mm = |v: &[f32]| v.iter().fold((f32::MAX, f32::MIN), |(a, b), y| (a.min(*y), b.max(*y)));
                let mirr = glam::Vec3::new(x, y, z);
                let cm = ch.collision_triangles.iter().map(|t| cen(&ch.collision_vertices, *t)).filter(|c| (glam::Vec2::new(c.x, c.z) - glam::Vec2::new(mirr.x, mirr.z)).length() < 6.0).count();
                let ipn = ip.iter().filter(|q| (glam::Vec2::new(q.x, q.z) - glam::Vec2::new(x, z)).length() < 15.0 || (glam::Vec2::new(q.x, q.z) - glam::Vec2::new(-x, z)).length() < 15.0).count();
                if !cy.is_empty() || !ry.is_empty() || cm > 0 || ipn > 0 {
                    println!("story71 {st} @{nm} (y {y}): coll {} y {:?} render {} y {:?} | unmirrored coll {cm} | inst<15m {ipn}", cy.len(), mm(&cy), ry.len(), mm(&ry));
                }
            }
            if st.contains("104") {
                // top view: max render y per 0.5 m cell (P6 PPM), red = navpoints, blue tint = collision present
                let (lo, hi) = bb(&ch.mesh.positions);
                let s = 2.0f32;
                let (w, h) = (((hi[0] - lo[0]) * s) as usize + 1, ((hi[2] - lo[2]) * s) as usize + 1);
                let mut top = vec![f32::MIN; w * h];
                let mut col = vec![false; w * h];
                let mut fill = |v: &[[f32; 3]], tris: &mut dyn Iterator<Item = [u32; 3]>, col_layer: bool, top: &mut Vec<f32>, col: &mut Vec<bool>| {
                    for t in tris {
                        let c = (glam::Vec3::from(v[t[0] as usize]) + glam::Vec3::from(v[t[1] as usize]) + glam::Vec3::from(v[t[2] as usize])) / 3.0;
                        for q in [c, v[t[0] as usize].into(), v[t[1] as usize].into(), v[t[2] as usize].into()] {
                            let (i, j) = (((q.x - lo[0]) * s) as isize, ((q.z - lo[2]) * s) as isize);
                            if i < 0 || j < 0 || i >= w as isize || j >= h as isize { continue; }
                            let k = j as usize * w + i as usize;
                            if col_layer { col[k] = true; } else if q.y < -12.0 { top[k] = top[k].max(q.y); }
                        }
                    }
                };
                fill(&ch.mesh.positions, &mut ch.mesh.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]), false, &mut top, &mut col);
                fill(&ch.collision_vertices, &mut ch.collision_triangles.iter().copied(), true, &mut top, &mut col);
                let mut img = format!("P6 {w} {h} 255\n").into_bytes();
                for k in 0..w * h {
                    let g = if top[k] == f32::MIN { 0u8 } else { (((top[k] + 32.0) / 22.0).clamp(0., 1.) * 200.0 + 55.0) as u8 };
                    img.extend_from_slice(&[g, g, if col[k] { 255 } else { g }]);
                }
                for (_, x, _, z) in navs {
                    for (px, colr) in [(-x, [255u8, 0, 0]), (x, [255, 255, 0])] {
                        let (i, j) = (((px - lo[0]) * s) as isize, ((z - lo[2]) * s) as isize);
                        for di in -3..=3 { for dj in -3..=3 {
                            let (a, b) = (i + di, j + dj);
                            if a < 0 || b < 0 || a >= w as isize || b >= h as isize { continue; }
                            let o = img.len() - w * h * 3 + (b as usize * w + a as usize) * 3;
                            img[o..o + 3].copy_from_slice(&colr);
                        } }
                    }
                }
                let f = out.join(format!("{st}_top.ppm"));
                println!("story71 wrote {} ({w}x{h}, lo {lo:?})", f.display());
                let _ = std::fs::write(f, img);
            }
        }
    }
}

#[cfg(test)]
mod story71_probe2 {
    /// story71: shanty mover objects per ug chunk + which retail text files name the hq chunk variants.
    #[test]
    #[ignore]
    fn story71_ug2() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("story71: no SR2 install"); return };
        let out = std::path::PathBuf::from(r"..\..\..\_engine_scratch\s71\story71");
        let names: Vec<String> = ["ShantyA08", "ShantyB07", "ShantyB05", "ShantyA07", "ShantyA09", "ShantyD05", "ShantyB06", "ShantyA080", "ShantyA01", "ShantyA02", "ShantyB01"].iter().map(|s| s.to_string()).collect();
        for st in ["sr2_ug_chunk093_st", "sr2_ug_chunk104_st", "sr2_ug_chunk104b_st", "sr2_ug_chunk104_st_hq", "sr2_ug_chunk104_st_hq2", "sr2_ug_chunk104_st_hq3"] {
            let Some(cpu) = inst.read(&format!("{st}.chunk_pc")) else { continue };
            let ip = crate::sr2_cutscene::chunk_instance_positions(&cpu);
            let hits = crate::sr2_cutscene::chunk_hide_instances(&cpu, &names);
            println!("story71b {st}: shanty objects {:?}", hits.iter().map(|(n, i)| (n.clone(), *i, ip.get(*i).copied())).collect::<Vec<_>>());
        }
        for v in &inst.vpps {
            let vn = v.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if vn.starts_with("chunks") || vn.starts_with("anims") || vn.starts_with("audio") || vn.starts_with("music") || vn.starts_with("cs_") || vn.starts_with("sounds") { continue; }
            for e in &v.entries {
                let n = e.name.to_ascii_lowercase();
                if !(n.ends_with(".xtbl") || n.ends_with(".lua") || n.ends_with(".cts") || n.ends_with(".txt")) || e.size > 4_000_000 { continue; }
                let Ok(d) = v.read(e) else { continue };
                let t = String::from_utf8_lossy(&d).to_ascii_lowercase();
                if n.starts_with("sr2_ug_chunk104") || n.starts_with("sr2_ug_chunk093") { let _ = std::fs::write(out.join(&n), &d); }
                for key in ["104_st_hq", "chunk104b", "ug_chunk093", "ug_chunk104_st"] {
                    if let Some(p) = t.find(key) {
                        let a = t[..p].rfind('\n').map_or(0, |x| x + 1).max(p.saturating_sub(200));
                        let b = (p + 160).min(t.len());
                        println!("story71b text {vn}/{} key {key}: {:?}", e.name, &t[a..b]);
                        break;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod story72_probe {
    /// story72: tss03 stairs from the abandoned mission (t001/t002) down to the shantytown - ASCII walkable-height map of the
    /// collision of every chunk with instances near t002 (cargo test -p stilwater story72_stairs -- --ignored --nocapture).
    #[test]
    #[ignore]
    fn story72_stairs() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("story72: no SR2 install"); return };
        let mut chs: Vec<String> = (0..400).map(|i| format!("sr2_chunk{i:03}")).collect();
        for x in ["sr2_ug_chunk093_st", "sr2_ug_chunk104_st", "sr2_ug_chunk104_st_hq", "sr2_ug_chunk104b_st"] { chs.push(x.to_string()); }
        let (gx0, gx1, gz0, gz1) = (128.0f32, 200.0f32, -44.0f32, 12.0f32); // game space (engine x = -game x)
        let (w, h) = ((gx1 - gx0) as usize, (gz1 - gz0) as usize);
        let mut lv: Vec<Vec<f32>> = vec![Vec::new(); w * h];
        let mut wall: Vec<bool> = vec![false; w * h];
        for ch in &chs {
            let Some(cpu) = inst.read(&format!("{ch}.chunk_pc")) else { continue };
            let ip = crate::sr2_cutscene::chunk_instance_positions(&cpu);
            let close = ip.iter().filter(|p| (glam::Vec2::new(p.x, p.z) - glam::Vec2::new(162.0, -11.0)).length() < 40.0).count();
            if close == 0 && !ch.contains("_ug_") { continue; }
            let Some(gpu) = inst.read(&format!("{ch}.g_chunk_pc")) else { continue };
            let Ok(c) = crate::sr2_chunk::decode(&cpu, &gpu, ch) else { continue };
            let mut n = 0;
            for t in &c.collision_triangles {
                let v: Vec<glam::Vec3> = t.iter().map(|&i| glam::Vec3::from(c.collision_vertices[i as usize])).collect();
                let nrm = (v[1] - v[0]).cross(v[2] - v[0]).normalize_or_zero();
                let steps = 12;
                for a in 0..=steps { for b in 0..=(steps - a) {
                    let (fa, fb) = (a as f32 / steps as f32, b as f32 / steps as f32);
                    let q = v[0] + (v[1] - v[0]) * fa + (v[2] - v[0]) * fb;
                    let (gx, gz) = (-q.x, q.z);
                    if gx < gx0 || gx >= gx1 || gz < gz0 || gz >= gz1 || q.y < -21.0 || q.y > 1.0 { continue; }
                    let k = (gz - gz0) as usize * w + (gx - gx0) as usize;
                    if nrm.y.abs() > 0.6 { let r = (q.y * 2.0).round() / 2.0; if !lv[k].contains(&r) { lv[k].push(r); } n += 1; }
                    else if nrm.y.abs() < 0.35 && q.y > -3.6 && q.y < -2.4 { wall[k] = true; }
                } }
            }
            println!("story72 {ch}: {close} instances near t002, {n} walkable samples in the box");
        }
        // map 1: highest walkable level below -3 (A = -3..-4.5 church floor; 0..9 = -4.5.. down by 1.5 m; '.' none). W = wall at church height
        let navs = [("e", 140.17, -22.16), ("c", 152.71, -5.29), ("a", 141.32, 2.06), ("b", 162.23, -10.86), ("s", 192.85, -34.39), ("X", 157.5, -8.1)];
        for (title, f) in [("highest walkable y in [-21,-3] (A >= -4.5, then 0.. per 1.5 m lower)", 0), ("LOWEST walkable y (same code)", 1)] {
            println!("story72 map {title}: rows z {gz1}..{gz0} (top = +z), cols game x {gx0}..{gx1}");
            for j in (0..h).rev() {
                let mut row = String::new();
                for i in 0..w {
                    let k = j * w + i;
                    let (gx, gz) = (gx0 + i as f32 + 0.5, gz0 + j as f32 + 0.5);
                    if let Some(nv) = navs.iter().find(|n| (n.1 - gx).abs() < 0.6 && (n.2 - gz).abs() < 0.6) { row.push_str(nv.0); continue; }
                    let ys: Vec<f32> = lv[k].iter().copied().filter(|y| *y < -3.0).collect();
                    let y = if f == 0 { ys.iter().copied().fold(f32::MIN, f32::max) } else { ys.iter().copied().fold(f32::MAX, f32::min) };
                    let ch = if ys.is_empty() { if wall[k] { 'W' } else { '.' } } else if y >= -4.5 { if wall[k] { 'W' } else { 'A' } } else { char::from_digit((((-4.5 - y) / 1.5) as u32).min(9), 10).unwrap() };
                    row.push(ch);
                }
                println!("story72 {:>4} {row}", gz0 + j as f32);
            }
        }
    }
}

/// state89: shanties destroyed in a mission (tss03) come back when the game is reloaded / a new game starts (the next mission
/// start did this already; a load into free roam kept them hidden). Retail: the world is rebuilt from the save (GUESSED).
pub(crate) fn reset89() {
    MOVERS.with(|m| m.borrow_mut().clear());
    HP72.with(|h| h.borrow_mut().clear());
    DOWN72.with(|d| d.borrow_mut().clear());
    let back: Vec<String> = HIDE72.with(|h| h.borrow_mut().drain().map(|(c, _)| c).collect());
    if !back.is_empty() { log::info!("state89: destroyed movers restored in {back:?}"); }
    DIRTY72.with(|d| d.borrow_mut().extend(back));
}
