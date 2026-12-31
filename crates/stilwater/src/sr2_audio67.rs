//! audio67: SR2 audio fidelity pass on the tss01 user path (STILWATER_AUDIO67=1 on; default OFF = sound61/62 behaviour only, until verified).
//! Sits on top of sr2_sfx61 (the retail bank player). This module holds the policy:
//! - persona per character (prison guards `tss01_$cyNN` / `$spot` / `$guard` are COPS: retail tss01.lua
//!   overrides COP_PERSONAS; before audio67 they fell to WMPRI, which has no THR_ALERT lines -> silent),
//! - bark throttle (user run c66_1: ~70 THR_ALERT_GROUP lines in one minute = spam),
//! - retail tss01 cop attack override line `<P>COP_TSSP1_ATTACK_01..03` (tss01.lua 493 persona_override_group_start
//!   (COP_PERSONAS, POT_ATTACK, "TSSP1_ATTACK"), names VERIFIED in SR2_VOC_WM/BM/HM/WF/BF/HF/AF),
//! - grab / throw / body-fall impacts (retail Other InMemory IMP_BODY_* / Movement GRAB_CO),
//! - UI events for ui67 (retail SYS_COMPLETION_* / SYS_OBJECTIVE_COMPLETE / SYS_HUD_HELPTEXT).
//! Retail tss01.lua has NO music natives (only radio_post_event JANE_NEWS_TSSP01 at the end = car radio news),
//! so there is no scripted mission music to add (VERIFIED by grep of the retail script).
use glam::Vec3;
use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::time::Instant;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    crate::sr2_sfx61::on62() && *ON.get_or_init(|| std::env::var("STILWATER_AUDIO67").is_ok_and(|v| v.trim() == "1")) // audio67: default OFF until verified in a game run
}

struct St {
    t0: Instant,
    by_who: HashMap<String, f64>,
    alert_any: f64,
    attack_any: f64,
    pending: Vec<(f64, String, Vec3)>,
    counts: BTreeMap<String, u32>,
    dropped: u32,
    log_t: f64,
}

static ST: Mutex<Option<St>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut St) -> R) -> R {
    let mut g = ST.lock().unwrap_or_else(|e| e.into_inner());
    let s = g.get_or_insert_with(|| St { t0: Instant::now(), by_who: HashMap::new(), alert_any: -99., attack_any: -99., pending: Vec::new(), counts: BTreeMap::new(), dropped: 0, log_t: 0. });
    f(s)
}

fn now(s: &St) -> f64 { s.t0.elapsed().as_secs_f64() }

fn count(s: &mut St, what: &str) { *s.counts.entry(what.to_string()).or_insert(0) += 1; }

/// Persona of a mission character (None = keep sound61's guess). Cops: race from a name hash (GUESSED: the
/// retail persona comes from the character's model; tss01 guards are male, so WM/BM/HM).
pub(crate) fn persona67(who: &str) -> Option<String> {
    if !on() { return None; }
    let l = who.to_ascii_lowercase();
    let cop = ["$cy", "$spot", "guard", "cop", "$sec", "swat", "$gt", "police", "$dg", "$wg", "$pilot"].iter().any(|k| l.contains(k))
        || l.find("$c").is_some_and(|i| l[i + 2..].starts_with(|c: char| c.is_ascii_digit())); // audio69: tss01_$cNNN = every guard group of tss01.lua (search/road/run_gun/random/roadblock/boat/heli tables; job 8181 'no WMPRI_TSSP1_ATTACK' x8)
    if !cop || l.contains("carlos") || l.contains("doc") { return None; }
    let h = l.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    Some(format!("{}COP", ["WM", "BM", "HM"][(h % 3) as usize]))
}

/// Bark throttle (GUESSED windows; retail persona situation timers not decoded):
/// same speaker 6 s (pain 0.7 s, death never blocked), any THR_ALERT 2.5 s, any TSSP1_ATTACK 3.5 s.
pub(crate) fn allow_bark67(who: &str, line: &str) -> bool {
    if !on() { return true; }
    with(|s| {
        let t = now(s);
        let key = who.to_ascii_lowercase();
        let ok = if line.starts_with("VOC_DEATH") { true } else {
            let gap = if line.starts_with("VOC_PAIN") { 0.7 } else { 6.0 };
            let me = s.by_who.get(&key).is_none_or(|&l| t - l >= gap);
            let alert = !line.starts_with("THR_ALERT") || t - s.alert_any >= 2.5;
            let attack = !line.contains("TSSP1_ATTACK") || t - s.attack_any >= 3.5;
            me && alert && attack
        };
        if ok {
            s.by_who.insert(key, t);
            if line.starts_with("THR_ALERT") { s.alert_any = t; }
            if line.contains("TSSP1_ATTACK") { s.attack_any = t; }
            count(s, &format!("bark {line}"));
        } else { s.dropped += 1; count(s, "bark throttled"); }
        ok
    })
}

/// npc67 hook (cop fires / attacks): retail tss01 POT_ATTACK override line `<P>COP_TSSP1_ATTACK_0n`.
pub(crate) fn attack67(who: &str, pos_game: Option<Vec3>) {
    if !on() { return; }
    crate::sr2_sfx61::bark67(who, "TSSP1_ATTACK", pos_game);
}

/// npc67 hook: one NPC gunshot (`cue` = weapon fire cue, e.g. GLOCK_FIRE_NPC) + the attack line.
pub(crate) fn gun67(who: &str, cue: &str, pos_game: Vec3) {
    crate::sr2_sfx61::cue61(cue, Some(pos_game));
    if on() { with(|s| count(s, "gun")); attack67(who, Some(pos_game)); }
}

fn e2g(p: Vec3) -> Vec3 { Vec3::new(-p.x, p.y, p.z) }

fn later(delay: f64, cue: &str, pos_engine: Vec3) { with(|s| { let t = now(s) + delay; s.pending.push((t, cue.to_string(), e2g(pos_engine))); }); }

fn play(cue: &str, pos_engine: Vec3) {
    with(|s| count(s, cue));
    crate::sr2_sfx61::cue61(cue, Some(e2g(pos_engine) + Vec3::Y));
}

/// sr2_combat (fight67): the player grabs `victim` at engine pos -> cloth/body grab (Movement GRAB_CO, concrete GUESSED).
pub(crate) fn grab67(pos_engine: Vec3) { if on() { let g = match body_code69(pos_engine) { "ME" => "GRAB_ME", "WO" => "GRAB_WO", _ => "GRAB_CO" }; play(g, pos_engine); play("IMP_BODY_SM", pos_engine); } } // audio69: surface

/// sr2_combat: a throw starts -> whoosh now, body hits the floor ~0.55 s later (GUESSED contact time).
pub(crate) fn throw67(pos_engine: Vec3) {
    if !on() { return; }
    play("ANI_WHOOSH_85", pos_engine);
    later(0.55, &format!("IMP_BODY_HIT_{}", body_code69(pos_engine)), pos_engine); // audio69: surface
    later(0.60, "IMP_BODY_LG", pos_engine);
}

/// sr2_combat: knocked down / killed -> body fall on concrete (retail IMP_BODY_HIT_<surface>; contact ~0.5 s GUESSED).
pub(crate) fn fall67(pos_engine: Vec3, dead: bool) {
    if !on() { return; }
    later(0.45, &format!("IMP_BODY_HIT_{}", body_code69(pos_engine)), pos_engine); // audio69: surface
    later(0.50, if dead { "IMP_BODY_LG" } else { "IMP_BODY_MED" }, pos_engine);
}

/// ui67 hook: retail UI sounds by event (Other InMemory names VERIFIED in the idx map):
/// "mission_complete" SYS_COMPLETION_START, "mission_failed" SYS_COMPLETION_FAIL, "objective" SYS_OBJECTIVE_COMPLETE,
/// "help" SYS_HUD_HELPTEXT, "menu_open"/"menu_close"/"select"/"back" SYS_MENU_*, anything else = the cue name itself.
pub(crate) fn ui_event67(ev: &str) {
    if !on() { return; }
    let cue = match ev.to_ascii_lowercase().as_str() {
        "mission_complete" | "complete" => "SYS_COMPLETION_START",
        "mission_failed" | "failed" | "fail" => "SYS_COMPLETION_FAIL",
        "objective" => "SYS_OBJECTIVE_COMPLETE",
        "help" | "helptext" | "popup" => "SYS_HUD_HELPTEXT",
        "menu_open" => "SYS_MENU_OPEN",
        "menu_close" => "SYS_MENU_CLOSE",
        "select" => "SYS_MENU_SELECT",
        "back" => "SYS_MENU_BACK",
        _ => ev,
    };
    with(|s| count(s, cue));
    crate::sr2_sfx61::ui61(cue);
}

/// Every frame (sr2_sfx61::app61, outside its lock): delayed impacts + a 15 s evidence line.
pub(crate) fn tick67() {
    if !on() { return; }
    if on69() { npc_steps69(); } // audio69
    let (due, line) = with(|s| {
        let t = now(s);
        let mut due = Vec::new();
        s.pending.retain(|(at, c, p)| if *at <= t { due.push((c.clone(), *p)); false } else { true });
        for (c, _) in &due { count(s, c); }
        let line = (t - s.log_t > 15.0 && !s.counts.is_empty()).then(|| {
            s.log_t = t;
            format!("audio67: events {}", s.counts.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(", "))
        });
        (due, line)
    });
    for (c, p) in due { crate::sr2_sfx61::cue61(&c, Some(p + Vec3::Y * 0.2)); }
    if let Some(l) = line { log::info!("{l}"); }
}

// =====================================================================================================================
// audio69: footstep / impact SURFACES, bullet impacts + shell casings, NPC footsteps, retail foley levels
// (STILWATER_AUDIO69, needs AUDIO67).
// RETAIL DATA (VERIFIED, dumps in _engine_scratch/s69/audio69/xtbl, probe job creator6_8180):
// - bitmap_materials.xtbl: a world texture's material = its name SUFFIX (<MaterialProperties><Suffix>):
//   cb Cardboard, ca Carpet, co Concrete, fm Metal-Fence, me Metal-Solid, tm Metal-Thin, pl Plastic, sa Sand, wa Water,
//   wo Wood, dw Drywall, fl Flesh, lv Foliage, gh/gm/gl Glass heavy/medium/light, gs Grass, gv Gravel, ma Marble,
//   ce Ceramic, rb Rubber, dt Dirt  (e.g. ter_gravelrd2_gv, weed01_lv, guardraila01_tm, e05_merustbri_me in sr2_chunk140).
// - Movement bank PC_{WALK,RUN}_{LEFT,RIGHT}_<S>, PC_JUMP_<S>, PC_LAND_<S> for S = CA CO DT FM GS GV MA ME SA TM WA WO GL.
//   Other InMemory IMP_BODY_HIT_{CO,ME,PL,TM,WO}, IMP_BULLET_PLAYER; Other Streaming IMP_HG_HIT_<CA CO FL FM GH GL GM LV MA
//   ME PL TM WO>, {HANDGUN,SHOTGUN}_SHELLS_<CO DT GV MA ME TM WA WO>; GRAB_{CO,FM,ME,WO}.
// - audio_constants.xtbl OnFootSettings: FootstepRange 6.0, Footsteps/Jump/Land volume 0.40; PlayTimers BrassCollision
//   167 ms, BulletImpactHuman 333 ms, BulletImpactWall 67 ms.
// - foley.xtbl (1609 cues): per cue Vol / MinDist / MaxDist (e.g. GLOCK_FIRE_NPC 0.75 0.5..60 m, IMP_BULLET_PLAYER 0.65
//   3..30, SFX_DOOR_OPEN 0.75 1..20, ANI_PUNCH_01 0.75 1..40).
// GUESSED: the surface under a point = texture of the render floor triangle nearest the feet (retail = havok material of
// the collision face: sr2_chunk140 face bits 16..29 -> 12-byte row, field 2 in 0..21 ~ materials.xtbl index, not used yet);
// missing footstep sets (cb pl dw fl rb -> CO, lv -> GS, ce -> MA, gh gm -> GL); volume normalisation retail/0.75.
// =====================================================================================================================

pub(crate) fn on69() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    on() && *ON.get_or_init(|| std::env::var("STILWATER_AUDIO69").is_ok_and(|v| v.trim() == "1")) // audio69: default OFF until verified
}

/// Retail bitmap_materials.xtbl suffixes (index = our material id).
pub(crate) const MAT_SUFFIX: [&str; 22] = ["co", "cb", "ca", "fm", "me", "tm", "pl", "sa", "wa", "wo", "dw", "fl", "lv", "gh", "gs", "gv", "ma", "ce", "gm", "gl", "rb", "dt"];
const M_CO: u8 = 0;
const M_WA: u8 = 8;

/// Material id (index into MAT_SUFFIX) of a world texture name: retail suffix rule; keywords only when the texture
/// has no suffix (GUESSED), default concrete.
pub(crate) fn surf_of_tex(tex: &str) -> u8 {
    let n = tex.to_ascii_lowercase();
    let stem = n.rsplit(['/', '\\', ':']).next().unwrap_or(&n);
    let stem = stem.split(['.', '@']).next().unwrap_or(stem);
    let idx = |c: &str| MAT_SUFFIX.iter().position(|k| *k == c).map(|i| i as u8);
    if let Some(suf) = stem.rsplit('_').next() && suf.len() == 2 && let Some(i) = idx(suf) { return i; }
    const KW: [(&str, &str); 16] = [("water", "wa"), ("grass", "gs"), ("lawn", "gs"), ("gravel", "gv"), ("sand", "sa"), ("dirt", "dt"), ("mud", "dt"),
        ("carpet", "ca"), ("rug", "ca"), ("wood", "wo"), ("plank", "wo"), ("grate", "me"), ("metal", "me"), ("steel", "me"), ("marble", "ma"), ("glass", "gl")];
    for (k, c) in KW { if stem.contains(k) { return idx(c).unwrap_or(M_CO); } }
    M_CO
}

/// Footstep / jump / land suffix (the 13 Movement sets) for a material.
fn foot_code(m: u8) -> &'static str {
    match MAT_SUFFIX[m as usize] { "ca" => "CA", "dt" => "DT", "fm" => "FM", "gs" | "lv" => "GS", "gv" => "GV", "ma" | "ce" => "MA", "me" => "ME", "sa" => "SA", "tm" => "TM", "wa" => "WA", "wo" => "WO", "gl" | "gm" | "gh" => "GL", _ => "CO" }
}

struct STri { p: [Vec3; 3], s: u8 }
struct ChunkSurf { name: String, lo: Vec3, hi: Vec3, tris: Vec<STri>, grid: HashMap<(i32, i32), Vec<u32>> }
const SCELL: f32 = 2.0;
static SURF: Mutex<Vec<ChunkSurf>> = Mutex::new(Vec::new());

/// sr2_map install(): remember the floor triangles + materials of a chunk's render mesh (engine space).
pub(crate) fn surf_chunk69(name: &str, mesh: &sr_render::MeshData) {
    if !on69() { return; }
    let t0 = Instant::now();
    let mut tris = Vec::new();
    let mut counts = [0u32; 22];
    for d in &mesh.draws {
        use sr_render::DrawKind as K;
        let s = match d.kind { K::Opaque | K::Cutout => d.texture.as_deref().map_or(M_CO, surf_of_tex), K::Water => M_WA, _ => continue };
        let (a, b) = (d.first_index as usize, (d.first_index + d.index_count) as usize);
        let Some(ix) = mesh.indices.get(a..b.min(mesh.indices.len())) else { continue };
        for t in ix.chunks_exact(3) {
            let Some(p) = (|| Some([Vec3::from(*mesh.positions.get(t[0] as usize)?), Vec3::from(*mesh.positions.get(t[1] as usize)?), Vec3::from(*mesh.positions.get(t[2] as usize)?)]))() else { continue };
            let n = (p[1] - p[0]).cross(p[2] - p[0]);
            let l = n.length();
            if l < 1e-6 || (n.y / l).abs() < 0.55 { continue; } // floors / slopes only (either winding)
            counts[s as usize] += 1;
            tris.push(STri { p, s });
        }
    }
    let mut lo = Vec3::splat(f32::MAX);
    let mut hi = Vec3::splat(f32::MIN);
    let mut grid: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
    for (i, t) in tris.iter().enumerate() {
        let tl = t.p[0].min(t.p[1]).min(t.p[2]);
        let th = t.p[0].max(t.p[1]).max(t.p[2]);
        lo = lo.min(tl); hi = hi.max(th);
        let (x0, x1, z0, z1) = ((tl.x / SCELL).floor() as i32, (th.x / SCELL).floor() as i32, (tl.z / SCELL).floor() as i32, (th.z / SCELL).floor() as i32);
        if (x1 - x0 + 1) * (z1 - z0 + 1) > 2500 { continue; } // huge tri (> 100 m): skip
        for x in x0..=x1 { for z in z0..=z1 { grid.entry((x, z)).or_default().push(i as u32); } }
    }
    let summary: Vec<String> = counts.iter().enumerate().filter(|(_, c)| **c > 0).map(|(i, c)| format!("{}={c}", MAT_SUFFIX[i])).collect();
    log::info!("audio69: surfaces {name}: {} floor tris [{}] in {:.1} ms", tris.len(), summary.join(" "), t0.elapsed().as_secs_f32() * 1000.);
    let mut g = SURF.lock().unwrap_or_else(|e| e.into_inner());
    g.retain(|c| c.name != name);
    if g.len() >= 24 { g.remove(0); }
    g.push(ChunkSurf { name: name.to_string(), lo, hi, tris, grid });
}

/// Material id of the floor at engine point `p`: the floor triangle nearest in height within [p.y-1.4, p.y+0.3]
/// (ties -> the higher one).
pub(crate) fn surface_at69(p: Vec3) -> Option<u8> {
    let g = SURF.lock().unwrap_or_else(|e| e.into_inner());
    let key = ((p.x / SCELL).floor() as i32, (p.z / SCELL).floor() as i32);
    let mut best: Option<(f32, u8)> = None;
    for c in g.iter() {
        if p.x < c.lo.x - 0.1 || p.x > c.hi.x + 0.1 || p.z < c.lo.z - 0.1 || p.z > c.hi.z + 0.1 { continue; }
        let Some(list) = c.grid.get(&key) else { continue };
        for &i in list {
            let t = &c.tris[i as usize];
            let (a, b, cc) = (t.p[0], t.p[1], t.p[2]);
            let d = (b.z - cc.z) * (a.x - cc.x) + (cc.x - b.x) * (a.z - cc.z);
            if d.abs() < 1e-9 { continue; }
            let w0 = ((b.z - cc.z) * (p.x - cc.x) + (cc.x - b.x) * (p.z - cc.z)) / d;
            let w1 = ((cc.z - a.z) * (p.x - cc.x) + (a.x - cc.x) * (p.z - cc.z)) / d;
            let w2 = 1.0 - w0 - w1;
            if w0 < -1e-4 || w1 < -1e-4 || w2 < -1e-4 { continue; }
            let y = w0 * a.y + w1 * b.y + w2 * cc.y;
            if y < p.y - 1.4 || y > p.y + 0.3 { continue; }
            let dy = (y - p.y).abs() - if y > p.y - 0.05 { 0.02 } else { 0.0 };
            if best.is_none_or(|(bd, _)| dy < bd) { best = Some((dy, t.s)); }
        }
    }
    best.map(|(_, s)| s)
}

fn mat_at(p_engine: Vec3) -> u8 { surface_at69(p_engine).unwrap_or(M_CO) }

/// sr2_sfx61 frame61: Movement cue for the player's feet: `base` = "PC_WALK_LEFT" / "PC_RUN_RIGHT" / "PC_JUMP" / "PC_LAND".
/// Off -> `<base>_CO` (old behaviour). Logs each material change (evidence).
pub(crate) fn foot_cue69(base: &str, feet_engine: Vec3) -> String {
    if !on69() { return format!("{base}_CO"); }
    let m = mat_at(feet_engine);
    static LAST: Mutex<u8> = Mutex::new(255);
    { let mut l = LAST.lock().unwrap_or_else(|e| e.into_inner()); if *l != m { log::info!("audio69: footsteps material -> {} ({}) at {:.1?}", MAT_SUFFIX[m as usize], foot_code(m), feet_engine); *l = m; } }
    let c = foot_code(m);
    with(|s| count(s, &format!("step_{c}")));
    format!("{base}_{c}")
}

/// IMP_HG_HIT_* sets: CA CO FL FM GH GL GM LV MA ME PL TM WO (dirt/grass/gravel/sand/water -> LV/CO GUESSED).
fn imp_code(m: u8) -> &'static str {
    match MAT_SUFFIX[m as usize] { "ca" => "CA", "fl" => "FL", "fm" => "FM", "gh" => "GH", "gl" => "GL", "gm" => "GM", "lv" | "gs" => "LV", "ma" | "ce" => "MA", "me" => "ME", "pl" | "rb" | "cb" => "PL", "tm" => "TM", "wo" | "dw" => "WO", _ => "CO" }
}
/// Shell casings: CO DT GV MA ME TM WA WO (gs/sa/lv -> DT, ce -> MA, fm -> ME GUESSED).
fn shell_code(m: u8) -> &'static str {
    match MAT_SUFFIX[m as usize] { "dt" | "gs" | "sa" | "lv" => "DT", "gv" => "GV", "ma" | "ce" => "MA", "me" | "fm" => "ME", "tm" => "TM", "wa" => "WA", "wo" => "WO", _ => "CO" }
}
/// IMP_BODY_HIT_* sets: CO ME PL TM WO.
pub(crate) fn body_code69(p_engine: Vec3) -> &'static str {
    if !on69() { return "CO"; }
    match MAT_SUFFIX[mat_at(p_engine) as usize] { "me" | "fm" => "ME", "tm" => "TM", "wo" => "WO", "pl" | "rb" => "PL", _ => "CO" }
}

/// Throttle by key (retail PlayTimers): true = may play now.
fn timer_ok(key: &str, gap: f64) -> bool {
    with(|s| { let t = now(s); let ok = s.by_who.get(key).is_none_or(|&l| t - l >= gap); if ok { s.by_who.insert(key.to_string(), t); } ok })
}

/// sr2_police66 (npc fire site): sound side of one NPC shot (engine space): the bullet hits the player
/// (IMP_BULLET_PLAYER at the chest, PlayTimers BulletImpactHuman 333 ms) or flies past and hits the world ~3 m behind
/// (IMP_HG_HIT_<material>, BulletImpactWall 67 ms; distance GUESSED, retail = the real ray hit), then a shell casing drops
/// at the shooter's feet (BrassCollision 167 ms; delay 0.45 s / shotgun pump 0.7 s GUESSED).
pub(crate) fn shot69(shotgun: bool, muzzle: Vec3, chest: Vec3, end: Vec3, hit: bool) {
    if !on69() { return; }
    if hit {
        if timer_ok("#bullet_human", 0.333) { later(0.02, "IMP_BULLET_PLAYER", chest); }
    } else if timer_ok("#bullet_wall", 0.067) {
        let dir = (end - chest).normalize_or_zero();
        let at = chest + dir * 3.0;
        later(0.04, &format!("IMP_HG_HIT_{}", imp_code(mat_at(Vec3::new(at.x, chest.y - 0.9, at.z)))), at);
    }
    let feet = Vec3::new(muzzle.x, muzzle.y - 1.35, muzzle.z);
    if timer_ok("#brass", 0.167) {
        let shells = format!("{}_SHELLS_{}", if shotgun { "SHOTGUN" } else { "HANDGUN" }, shell_code(mat_at(feet + Vec3::Y * 0.2)));
        later(if shotgun { 0.7 } else { 0.45 }, &shells, feet + Vec3::Y * 0.1);
    }
}

// ---- retail foley.xtbl levels (loaded once in the background) ----
static FOLEY: Mutex<Option<HashMap<String, (f32, f32, f32)>>> = Mutex::new(None);
static FOLEY_ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn foley_load() {
    if FOLEY_ASKED.swap(true, std::sync::atomic::Ordering::Relaxed) { return; }
    std::thread::spawn(|| {
        let t0 = Instant::now();
        let mut map = HashMap::new();
        match sr_formats::sr2_tables::Sr2Install::find_default().map(|i| i.xtbl("foley")) {
            Some(Ok(x)) => for r in x.records() {
                let Some(n) = r.str("Name") else { continue };
                let v = r.f32("Vol").unwrap_or(0.75);
                let (a, b) = (r.f32("MinDist").unwrap_or(1.0), r.f32("MaxDist").unwrap_or(30.0));
                map.insert(n.trim().to_ascii_uppercase(), (v, a.max(0.1), b.max(a + 0.5)));
            },
            Some(Err(e)) => log::warn!("audio69: foley.xtbl: {e}"),
            None => log::warn!("audio69: foley.xtbl: no SR2 install"),
        }
        log::info!("audio69: retail foley.xtbl {} cues in {:.0} ms", map.len(), t0.elapsed().as_secs_f32() * 1000.);
        *FOLEY.lock().unwrap_or_else(|e| e.into_inner()) = Some(map);
    });
}

/// sr2_sfx61 start(): retail (Vol, MinDist, MaxDist) of a cue (None = not in foley.xtbl / off / not loaded yet).
pub(crate) fn foley69(name: &str) -> Option<(f32, f32, f32)> {
    if !on69() { return None; }
    foley_load();
    FOLEY.lock().ok()?.as_ref()?.get(name).copied()
}

/// sr2_sfx61 cue(): volume factor = retail Vol / 0.75 (0.75 = the common retail level our 1.0 was tuned on, GUESSED);
/// footsteps (Kind::Foot, not in foley.xtbl) = OnFootSettings 0.40 / 0.75 / the old 0.9 step level.
pub(crate) fn foley_gain69(name: &str, foot: bool) -> f32 {
    if !on69() { return 1.0; }
    if foot && name.starts_with("PC_") { return 0.40 / 0.75 / 0.9; }
    foley69(name).map_or(1.0, |(v, _, _)| (v / 0.75).clamp(0.25, 1.35))
}

// ---- NPC footsteps (retail FootstepRange 6 m) ----
struct NpcStep { last: Vec3, acc: f32, left: bool }
static STEPS: Mutex<Option<(HashMap<String, NpcStep>, Instant)>> = Mutex::new(None);

/// Per frame (tick67): footsteps of mission NPCs within 6 m of the player (same Movement sets as the player,
/// retail FootstepRange 6.0; stride walk 0.8 / run 1.3 m GUESSED; NPCs use the PC_ sets GUESSED - no NPC set in the banks).
fn npc_steps69() {
    let list = crate::sr2_combat::walkers69();
    let Some(me) = list.iter().find(|w| w.0 == crate::sr2_combat::PLAYER).map(|w| w.1) else { return };
    let mut plays: Vec<(String, Vec3)> = Vec::new();
    {
        let mut g = STEPS.lock().unwrap_or_else(|e| e.into_inner());
        let (map, t) = g.get_or_insert_with(|| (HashMap::new(), Instant::now()));
        let dt = t.elapsed().as_secs_f32().clamp(1e-3, 0.25);
        *t = Instant::now();
        map.retain(|k, _| list.iter().any(|w| &w.0 == k));
        for (name, pos, _speed, skip) in &list {
            if *skip || name == crate::sr2_combat::PLAYER { continue; }
            let st = map.entry(name.clone()).or_insert(NpcStep { last: *pos, acc: 0.0, left: false });
            let moved = Vec3::new(pos.x - st.last.x, 0.0, pos.z - st.last.z).length();
            st.last = *pos;
            if moved > 2.0 || (*pos - me).length() > 6.0 { st.acc = 0.0; continue; }
            let v = moved / dt;
            if v < 0.4 { st.acc = 0.0; continue; }
            st.acc += moved;
            let run = v > 2.6;
            let stride = if run { 1.3 } else { 0.8 };
            if st.acc >= stride {
                st.acc -= stride;
                st.left = !st.left;
                let c = foot_code(mat_at(*pos));
                plays.push((format!("PC_{}_{}_{c}", if run { "RUN" } else { "WALK" }, if st.left { "LEFT" } else { "RIGHT" }), *pos));
            }
        }
    }
    for (cue, p) in plays {
        with(|s| count(s, "npc_step"));
        crate::sr2_sfx61::cue69(&cue, e2g(p), true, 0.8);
    }
}

// ---- audio69 MIX69 (user c69_2: "NPC and sirens just stack on top of each other making the game insanely loud",
// "sound doesn't reset when I die and restart"). STILWATER_MIX69=0 = old. Independent of AUDIO67.
pub(crate) fn mix69_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MIX69").map_or(true, |v| v.trim() != "0"))
}

static LIMITED: Mutex<Option<(BTreeMap<String, u32>, Option<Instant>)>> = Mutex::new(None);

/// sr2_sfx61: a play was refused / replaced by the instance limit (evidence: one summary line per 10 s).
pub(crate) fn limited69(name: &str, live: usize, limit: usize, retail: u8) {
    let mut g = LIMITED.lock().unwrap_or_else(|e| e.into_inner());
    let (m, t) = g.get_or_insert_with(|| (BTreeMap::new(), None));
    *m.entry(format!("{name}(live {live} max {limit}{})", if retail > 0 && retail < 255 { " retail" } else { "" })).or_insert(0) += 1;
    if t.is_none_or(|t| t.elapsed().as_secs_f32() > 10.0) {
        *t = Some(Instant::now());
        log::info!("mix69: instance limit hits {}", m.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(", "));
    }
}

/// sr2_mission start_at (mission start / retry after death): stop every SR2 sound + emitter, forget barks/impacts.
pub(crate) fn reset69(why: &str) {
    if !mix69_on() { return; }
    crate::sr2_sfx61::stop_all61(why);
    let mut g = ST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(s) = g.as_mut() { s.pending.clear(); s.by_who.clear(); s.alert_any = -99.; s.attack_any = -99.; }
    drop(g);
    *STEPS.lock().unwrap_or_else(|e| e.into_inner()) = None;
    log::info!("mix69: audio reset ({why})");
}

/// sr2_map update (every frame): the mission's ended flag; on None -> Some (success / failure) stop the script's
/// looping sounds (alarms SFX_ALARM_3/5, prisoner riot, speakers): retail tss01_cleanup does audio_stop_emitting_id /
/// audio_stop on them, our runtime never calls <mission>_cleanup (VERIFIED: no 'cleanup' call in sr2_mission.rs).
pub(crate) fn mission69(ended: Option<bool>) {
    if !mix69_on() { return; }
    static LAST: Mutex<Option<bool>> = Mutex::new(None);
    let mut l = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if ended.is_some() && l.is_none() { crate::sr2_sfx61::stop_loops69(if ended == Some(true) { "mission complete" } else { "mission failed" }); }
    *l = ended;
}

// ---- audio70 MIX70 (user s69: "NPC and sirens just stack on top of each other making the game insanely loud").
// STILWATER_MIX70=0 = old. Mixer side of the audio tweak rows (tweak70 registry; env STILWATER_AUDIO70_<KEY> until it is ready).
pub(crate) fn mix70_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MIX70").map_or(true, |v| v.trim() != "0"))
}

/// audio70: the user's audio settings (retail has Master-less SFX / Music / Voice sliders; the rest are engine options).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Mix70 { pub master: f32, pub vehicle: f32, pub max_voices: usize, pub max_barks: usize, pub mute_unfocused: bool }
impl Default for Mix70 { fn default() -> Self { Self { master: 1.0, vehicle: 1.0, max_voices: 48, max_barks: 2, mute_unfocused: true } } }

fn env70(k: &str) -> Option<f32> { std::env::var(format!("STILWATER_AUDIO70_{k}")).ok().and_then(|v| v.trim().parse().ok()) }
/// audio71: env STILWATER_AUDIO70_<KEY> (QA override) else the tweak70 AUDIO row (Advanced > AUDIO).
fn knob71(env: &str, row: &str) -> Option<f32> { env70(env).or_else(|| audio71_on().then(|| crate::tweak70::f(row))) }

/// audio70: current settings (cheap; read every frame).
pub(crate) fn cfg70() -> Mix70 {
    let d = Mix70::default();
    Mix70 {
        master: knob71("MASTER", "au_master").unwrap_or(d.master).clamp(0.0, 1.0), // audio71: + tweak70 rows
        vehicle: knob71("VEHICLE", "au_vehicle").unwrap_or(d.vehicle).clamp(0.0, 1.0),
        max_voices: knob71("VOICES", "au_voices").map_or(d.max_voices, |v| v.round() as usize).clamp(8, 120),
        max_barks: knob71("BARKS", "au_barks").map_or(d.max_barks, |v| v.round() as usize).clamp(1, 8),
        mute_unfocused: knob71("UNFOCUSED_MUTE", "au_mute_unfocused").map_or(d.mute_unfocused, |v| v >= 0.5),
    }
}

// ---- audio71: retail SR2 interface sounds (vint audio natives), fail screen audio, audio tweak rows.
// STILWATER_AUDIO71 default ON (audio72: VERIFIED jobs 8800-8802: creator / pause clicks, fail screen silence + stinger, master row), =0 old.
pub(crate) fn audio71_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_AUDIO71").map_or(true, |v| v.trim() != "0")) // audio72: default ON
}

/// audio71 (sr2_sfx61::app61, every SR2 frame): true while the retail completion screen is up (mission failed / passed):
/// the sfx / ambience / voice buses go to 0 and, on the frame it opens, every live world play is stopped (loops, emitters,
/// sirens, barks) - retail freezes the game behind it and only the completion.lua sounds play (SYS_COMPLETION_FAIL stinger
/// via the top_1_pos tween start_event, VERIFIED completion.lua 2288-2290). Stopping vs fading = GUESSED.
/// Also the pause menu open / close clicks: retail menu_base.lua 1425 / 1482 audio_play(Menu_sound_open / _close).
pub(crate) fn duck71(paused: bool) -> bool {
    if !audio71_on() { return false; }
    let comp = crate::sr2_hud59::ui62_open() & 2 != 0;
    static LAST: Mutex<(bool, bool)> = Mutex::new((false, false));
    let mut l = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if comp && !l.0 { let n = crate::sr2_sfx61::stop_world71(); log::info!("audio71: completion screen up -> world audio silent (sfx/amb/voice buses 0), stopped {n} plays"); }
    if !comp && l.0 { crate::sr2_audio::voice_bus_dirty71(); log::info!("audio71: completion screen closed -> world audio back"); }
    if paused != l.1 { let c = if paused { "SYS_MENU_OPEN" } else { "SYS_MENU_CLOSE" }; let h = crate::sr2_sfx61::ui71(c); log::info!("audio71: pause menu {} -> {c} #{h}", if paused { "open" } else { "closed" }); }
    *l = (comp, paused);
    comp
}

static FOCUS70: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// app.rs WindowEvent::Focused (1 line // audio70).
pub(crate) fn focus70(f: bool) { FOCUS70.store(f, std::sync::atomic::Ordering::Relaxed); }
/// phys142 BGFPS142: is the game window focused (last WindowEvent::Focused).
pub(crate) fn focused142() -> bool { FOCUS70.load(std::sync::atomic::Ordering::Relaxed) }

/// audio70: vehicle cue (vehicle volume row): retail foley categories 'Vehicles:*' = sirens / engines / horns (by name, GUESSED list).
pub(crate) fn is_vehicle70(cue: &str) -> bool {
    cue.starts_with("POLICE_SIREN") || cue.starts_with("VEH_") || cue.starts_with("ENG_") || cue.contains("_HORN") || cue.starts_with("TIRE_") || cue.starts_with("SKID")
        || crate::sr2_carfx73::is_veh_cue73(cue) // carfx73: engine layers / start / off, IMP_CAR_*, siren variants
}
/// audio70: extra per-cue gain on top of the bus (vehicles row).
pub(crate) fn cat_gain70(cue: &str) -> f32 { if mix70_on() && is_vehicle70(cue) { cfg70().vehicle } else { 1.0 } }

struct Frame70 { master: f32, curve: u8, log_t: Option<Instant>, peak: f32, lim: f32, voices: u64 }
static F70: Mutex<Option<Frame70>> = Mutex::new(None);

/// sr2_sfx61::app61 (every frame, SR1 and SR2): master volume (x focus mute), the SR2 distance curve, a 10 s mix log line.
pub(crate) fn frame70(sr2: bool) {
    if !mix70_on() { return; }
    static OUT: Mutex<Option<stilwater_audio::AudioOutput>> = Mutex::new(None); // a handle onto the shared mixer (plays nothing)
    let mut og = OUT.lock().unwrap_or_else(|e| e.into_inner());
    let out = og.get_or_insert_with(|| stilwater_audio::AudioOutput::start(stilwater_audio::AudioOutputConfig::default()));
    let c = cfg70();
    let focused = FOCUS70.load(std::sync::atomic::Ordering::Relaxed) || !c.mute_unfocused;
    let master = if focused { c.master } else { 0.0 };
    let curve = if sr2 { 1 } else { 0 }; // SR1 keeps the audio14 linear curve (its mix was tuned on it)
    let mut g = F70.lock().unwrap_or_else(|e| e.into_inner());
    let f = g.get_or_insert_with(|| Frame70 { master: -1.0, curve: 255, log_t: None, peak: 0.0, lim: 1.0, voices: 0 });
    if (f.master - master).abs() > 1e-4 { out.set_master_volume(master); log::info!("mix70: master {master:.2} (setting {:.2}, focused {focused})", c.master); f.master = master; }
    if f.curve != curve { stilwater_audio::set_distance_curve(curve); log::info!("mix70: distance curve {} ({})", if curve == 1 { "inverse 1/d + taper (X3DAudio default law)" } else { "linear (audio14)" }, if sr2 { "SR2" } else { "SR1" }); f.curve = curve; }
    if !sr2 { return; }
    // evidence: loudest pre-limiter peak / lowest limiter gain / most voices per 10 s (peaks are read-and-reset shared with
    // sfx.rs audio12 stats, which does not run in SR2 mode)
    f.peak = f.peak.max(stilwater_audio::take_peak());
    f.lim = f.lim.min(stilwater_audio::take_limiter_min());
    f.voices = f.voices.max(stilwater_audio::ACTIVE_VOICES.load(std::sync::atomic::Ordering::Relaxed));
    if f.log_t.is_none_or(|t| t.elapsed().as_secs_f32() >= 10.0) {
        let bp = stilwater_audio::take_bus_peaks();
        log::info!("mix70: 10s peak {:.2} limiter min {:.2} voices max {} | bus peak sfx {:.2} amb {:.2} voice {:.2} ui {:.2} | {:?}", f.peak, f.lim, f.voices, bp[0], bp[3], bp[5], bp[4], c);
        f.log_t = Some(Instant::now()); f.peak = 0.0; f.lim = 1.0; f.voices = 0;
    }
}

#[cfg(test)]
mod tests69 {
    use super::*;
    /// audio69 probe: (1) SR2 tables about materials/footsteps/effects, (2) static-collision face material field vs render
    /// textures in the tss01 chunks, (3) texture suffix codes of floor triangles, (4) Ambients xWMA failures: try every
    /// block align / avg bytes. Output: ../../_engine_scratch/s69/audio69/probe.txt
    #[test]
    fn audio69_probe() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("audio69: no SR2 install"); return };
        let out = std::path::Path::new("../../_engine_scratch/s69/audio69");
        let _ = std::fs::create_dir_all(out.join("xtbl"));
        let mut log = String::new();
        let (ix, _) = sr_formats::sr2_tables::Sr2AssetIndex::build(&inst, false);
        for a in &ix.assets {
            let l = a.name.to_ascii_lowercase();
            if ["mat", "foot", "surf", "effect", "impact", "foley", "audio", "sound", "physic"].iter().any(|k| l.contains(k)) && (l.ends_with(".xtbl") || l.ends_with(".xml") || l.ends_with(".txt") || l.ends_with(".tbl")) {
                log += &format!("member {}\t{}\t{}\n", a.name, a.container, a.size);
                if let Some(d) = inst.read(&a.name) { let _ = std::fs::write(out.join("xtbl").join(&a.name), &d); }
            }
        }
        for ch in ["sr2_chunk140", "sr2_intsrmisprison", "sr2_intsrmisprison02"] {
            let (Some(cpu), Some(gpu)) = (inst.read(&format!("{ch}.chunk_pc")), inst.read(&format!("{ch}.g_chunk_pc"))) else { log += &format!("{ch}: missing\n"); continue };
            let chunk = crate::sr2_chunk::decode(&cpu, &gpu, ch).unwrap();
            // render floor tris by texture
            let mut by_tex: BTreeMap<String, u32> = BTreeMap::new();
            for d in &chunk.mesh.draws {
                if !matches!(d.kind, sr_render::DrawKind::Opaque | sr_render::DrawKind::Cutout | sr_render::DrawKind::Water) { continue; }
                let n = (d.index_count / 3) as u32;
                *by_tex.entry(format!("{:?} {} -> {}", d.kind, d.texture.clone().unwrap_or_default(), MAT_SUFFIX[d.texture.as_deref().map_or(0, surf_of_tex) as usize])).or_default() += n;
            }
            log += &format!("== {ch}: {} draws, {} tris\n", chunk.mesh.draws.len(), chunk.mesh.indices.len() / 3);
            let mut v: Vec<_> = by_tex.into_iter().collect(); v.sort_by(|a, b| b.1.cmp(&a.1));
            for (k, n) in v.iter().take(80) { log += &format!("  tex {n:6} {k}\n"); }
            // surface lookup over the render mesh, as the game does
            let save = std::env::var("STILWATER_AUDIO69").ok();
            let _ = save;
            log += &format!("  static collision tris {}\n", chunk.collision_triangles.len());
        }
        // Ambients xWMA probe
        if let Ok(mut v) = crate::sr2_audio::Sr2Voice::open() {
            for wi in [439usize, 440, 808, 810, 813] {
                let Some((file, at, w)) = v.wave_src("Ambients", wi) else { continue };
                let mut f = std::fs::File::open(&file).unwrap();
                let mut data = vec![0u8; w.play_length as usize];
                use std::io::{Read, Seek, SeekFrom};
                f.seek(SeekFrom::Start(at)).unwrap(); f.read_exact(&mut data).unwrap();
                log += &format!("xwma Ambients/{wi}: {w:?} len {}\n", data.len());
                let mut hits = Vec::new();
                for &ba in sr_xact::sr2pc::WMA_BLOCK_ALIGN.iter().chain([2048u32, 1024, 512, 743, 1115, 1486, 2972].iter()) {
                    if data.len() % ba as usize != 0 { continue; }
                    for rate in [w.sample_rate, 22050, 44100, 16000] {
                        for br in [12000u32, 16000, 20000, 32000, 48000, 64000, 96000, 128000, 160000, 192000] {
                            if let Ok(p) = stilwater_audio::xwma_ff::decode_xwma_flags(&data, w.channels.max(1), rate, ba, 0, None, 31, Some(br)) {
                                if p.len() * 2 > w.duration_samples as usize { hits.push((ba, rate, br, p.len())); }
                            }
                        }
                    }
                }
                let divs: Vec<u32> = sr_xact::sr2pc::WMA_BLOCK_ALIGN.iter().copied().filter(|&b| data.len() % b as usize == 0).collect();
                log += &format!("  aligns dividing len {divs:?}; hits (ba, rate, br, samples) {:?}\n", &hits[..hits.len().min(12)]);
            }
        }
        let _ = std::fs::write(out.join("probe.txt"), &log);
        println!("{log}");
    }

    /// audio69: retail XACT instance limits of the cues we play (complex cue table @9 / @14).
    #[test]
    fn audio69_limits() {
        let Ok(mut v) = crate::sr2_audio::Sr2Voice::open() else { println!("audio69: no SR2"); return };
        let mut log = String::new();
        for (b, n) in [("Other Streaming", "SFX_ALARM_3"), ("Other Streaming", "SFX_ALARM_5"), ("Other InMemory", "SFX_ALARM_3"), ("Other InMemory", "SFX_ALARM_5"), ("Vehicle Sfx Streaming", "POLICE_SIREN_LOOP"), ("Weapons", "GLOCK_FIRE_NPC"),
            ("Weapons", "PUMPGUN_FIRE_NPC"), ("Animation", "ANI_PUNCH_01"), ("Movement", "PC_RUN_LEFT_CO"), ("Other InMemory", "IMP_FLESH_HIT_FLESH"), ("Ambients", "AMB_TSS01_CHAINRATTLE_1"),
            ("Other Streaming", "SFX_TSS01_PRISONERS_INDOOR"), ("Other Streaming", "IMP_HG_HIT_CO"), ("Other InMemory", "IMP_BULLET_PLAYER"), ("Other Streaming", "HANDGUN_SHELLS_CO"), ("SR2_VOC_WM", "WMCOP_THR_ALERT_GROUP_01")] {
            match v.cue(b, n) { Some(c) => log += &format!("limit {b}/{n}: waves {} looped {} cat {} vol {:#x} instance_limit {} flags {:#x}\n", c.waves.len(), c.looped, c.category, c.volume, c.instance_limit, c.instance_flags), None => log += &format!("limit {b}/{n}: -\n") }
        }
        let _ = std::fs::write("../../_engine_scratch/s69/audio69/limits.txt", &log);
        println!("{log}");
    }

    #[test]
    fn audio69_tex_codes() {
        let m = |t: &str| MAT_SUFFIX[surf_of_tex(t) as usize];
        assert_eq!(m("sr2:ter_gravelrd2_gv.tga@[3f28a8b1]"), "gv");
        assert_eq!(m("gb_brn_me.tga"), "me");
        assert_eq!(m("weed01_lv.tga"), "lv");
        assert_eq!(foot_code(surf_of_tex("weed01_lv.tga")), "GS");
        assert_eq!(m("some_grass01.tga"), "gs");
        assert_eq!(m("barbwire_curled.tga"), "co");
    }
}
