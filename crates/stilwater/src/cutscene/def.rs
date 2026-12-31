// SPDX-License-Identifier: Apache-2.0
//! A cutscene's data: `<name>.cts` (actors, slate), `<name>.csc_xbox2`
//! (camera), `<name>.lua` (per-shot actor teleports + clips, fades, audio).

use super::{csc, lights, lua};
use glam::Vec3;
use sr_formats::vpp::PackSet;

pub const PLAYER: &str = "#PLAYER#";

// s11-walkers: scripted_eventN data is outside the per-shot Lua calls parsed
// by this crate, so retain the retail ambient motion as explicit metadata.
#[derive(Clone, Debug)]
pub struct AmbientDef {
    pub start_shot: usize,
    pub target: Vec3,
    /// scene14: move_to speed arg (ug_lib.lua: 1 = walk, 2 = run, 3 = sprint); None = stationary.
    pub speed: Option<f32>,
    pub start_yaw: f32,
    /// scene14: movers: [locomotion loop clip]; others: play_action_sequence clips, each played once in order.
    pub clips: Vec<String>,
    /// scene14: clip looped after the sequence / after arrival (the animation state the NPC is left in).
    pub idle: String,
}

#[derive(Clone, Debug)]
pub struct ActorDef {
    /// Script name (`CS_dex`, `#PLAYER#`).
    pub name: String,
    /// `Character::assemble` preset; "player" for the player.
    pub preset: String,
    /// Per shot (index into the camera shots): slate-local game position and clip.
    pub shots: Vec<(usize, Option<Vec3>, Option<String>)>,
    /// cutscene10: (shot, visible) from character_hide/character_show.
    pub visible: Vec<(usize, bool)>,
    /// scene12: (absolute time s, visible) for hide/show issued after a delay() in a shot thread.
    pub visible_late: Vec<(f32, bool)>,
    /// cutscene10: (shot, item) from inv_item_equip.
    pub items: Vec<(usize, String)>,
    /// front26: first shot where the actor's gun is out (Lua npc_unholster_best_weapon / inv_item_equip of a
    /// firearm, e.g. tss_intro shot 17 = the drive-by). Cutscene gunfire effects only from then on.
    pub armed: Option<usize>,
    // s11-walkers: event-driven ambient motion/pose.
    pub ambient: Option<AmbientDef>,
    // s13-cs_lc01: CTS calls these cmesh entries "Humans", but they are
    // rigid scene props and still use the same textured load_char path.
    pub rigid_prop: bool,
    /// Slate selected by the teleport call at each shot.
    pub slates: Vec<(usize, String)>,
    /// face107: CTS start navpoint $Orient (slate-local game radians), used to face actors that have no
    /// cutscene clip (tss01 CS_stander01-04 looping 'stand'); cutscene clips carry their own body turn.
    pub start_yaw: Option<f32>,
    /// actseq112: play_action_sequence calls from scripted_eventN threads: (absolute time s, entries; Err = delay).
    pub actseq: Vec<(f32, Vec<Result<String, f32>>)>,
}

impl ActorDef {
    pub fn is_player(&self) -> bool {
        self.name.eq_ignore_ascii_case(PLAYER)
    }
    /// State at `shot`: (position, clip, shot the clip started in).
    pub fn state(&self, shot: usize) -> (Option<Vec3>, Option<(&str, usize)>) {
        let mut pos = None;
        let mut clip = None;
        for (s, p, c) in self.shots.iter().filter(|(s, _, _)| *s <= shot) {
            if p.is_some() {
                pos = *p;
            }
            if let Some(c) = c {
                clip = Some((c.as_str(), *s));
            }
        }
        (pos, clip)
    }
    /// cutscene10: shown at `shot` (character_hide/show; default shown).
    pub fn visible_at(&self, shot: usize) -> bool {
        self.visible.iter().filter(|(s, _)| *s <= shot).last().is_none_or(|(_, v)| *v)
    }
    /// scene12: shown at time `t` in `shot`; delayed hide/show (visible_late) win when later than the shot entry.
    pub fn visible_at_t(&self, shot: usize, t: f32, shot_start: impl Fn(usize) -> f32) -> bool {
        let a = self.visible.iter().filter(|(s, _)| *s <= shot).last().map(|(s, v)| (shot_start(*s), *v));
        let b = self.visible_late.iter().filter(|(at, _)| *at <= t).last().copied();
        match (a, b) {
            (Some(a), Some(b)) => if b.0 >= a.0 { b.1 } else { a.1 },
            (Some(x), None) | (None, Some(x)) => x.1,
            (None, None) => true,
        }
    }
    pub fn clips(&self) -> impl Iterator<Item = &str> {
        self.shots.iter().filter_map(|(_, _, c)| c.as_deref()).chain(
            self.ambient.iter().flat_map(|a| a.clips.iter().map(String::as_str).chain(std::iter::once(a.idle.as_str()))),
        )
    }
    // s13-cs_lc01: last authored slate selection at a shot boundary.
    pub fn slate_at(&self, shot: usize) -> Option<&str> {
        self.slates.iter().filter(|(s, _)| *s <= shot).last().map(|(_, n)| n.as_str())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SlateDef {
    pub name: String,
    /// Game-space origin. None means the scene needs a level/mission CTS.
    pub origin: Option<Vec3>,
    pub yaw: f32,
}

#[derive(Clone, Debug)]
pub struct CutsceneDef {
    pub name: String,
    pub camera: csc::CameraTrack,
    pub actors: Vec<ActorDef>,
    /// Slate origin, game space (CS_$IngamePos; VERIFIED for lc01 by s9-csslate).
    pub slate_origin: Vec3,
    /// Slate yaw (game radians, `$Orient: [a]`; `[I]` = 0).
    pub slate_yaw: f32,
    // s13-cs_lc01: all authored slate records; the legacy fields remain for
    // callers that have not migrated to slate-aware transforms.
    pub slates: Vec<SlateDef>,
    /// Active slate selected by Lua for each camera shot.
    pub shot_slates: Vec<Option<String>>,
    pub audio: Option<String>,
    pub chunks: Vec<String>,
    pub fade_in: f32,
    pub fade_out: f32,
    /// scene12: Lua fade timeline (absolute start s, true = fade_out, duration s), with delay() offsets (tss_intro shot 46 mid-scene fade).
    pub fades: Vec<(f32, bool, f32)>,
    pub other_calls: Vec<String>,
    /// s13-cs_lc01: authored level-light pool state by shot. The renderer
    /// still decides how the world light pool is applied.
    pub level_lights: Vec<(usize, bool)>,
    /// scene15: ambient spawning from the scene Lua: (scene time s, peds on?, cars on?); None = unchanged.
    /// spawning_remove_all() = both off (tss_intro), spawning_peds/spawning_cars(bool) (tss01_scene01).
    pub spawning: Vec<(f32, Option<bool>, Option<bool>)>,
    /// cutscene9: subtitles (cutscene.xtbl + US_Strings.txt).
    pub subtitles: Vec<super::subs::Subtitle>,
    /// cutscene10: set_time_of_day (hours) from the Lua.
    pub time_of_day: Option<f32>,
    /// cutscene10: (shot, far clip metres) from set_far_clip.
    pub far_clip: Vec<(usize, f32)>,
    /// cutscene10: set_time_of_day in cutscene_end (tss_intro: 09:00).
    pub end_time_of_day: Option<f32>,
    /// s11-lights: parsed named records from `<stem>_lightsets.xtbl`.
    pub light_records: Vec<lights::LightRecord>,
    /// s11-lights: per-shot include/exclude operations from the Lua.
    pub light_sets: Vec<lights::ShotLightSet>,
    /// scene24: the light set's ambient grid (level, character), 0..1.
    pub light_ambient: Option<(Vec3, Vec3)>,
}

/// Game to engine space (mirror X, the sr-world rule).
pub fn engine(v: Vec3) -> Vec3 {
    Vec3::new(-v.x, v.y, v.z)
}

impl CutsceneDef {
    pub fn duration(&self) -> f32 {
        self.camera.duration
    }
    /// scene12: black alpha at `t` from the Lua fade timeline (None = no fades in the Lua).
    /// Before the first event the screen is clear, or black when the first event is a fade_in.
    pub fn fade_at(&self, t: f32) -> Option<f32> {
        let first = self.fades.first()?;
        let mut a = if first.1 { 0.0 } else { 1.0 };
        for &(start, out, dur) in &self.fades {
            if t < start { break; }
            let u = if dur > 1e-4 { ((t - start) / dur).clamp(0.0, 1.0) } else { 1.0 };
            let target = if out { 1.0 } else { 0.0 };
            a = a + (target - a) * u;
        }
        Some(a.clamp(0.0, 1.0))
    }
    /// cutscene10: far clip at `shot` (set_far_clip), None = engine default.
    pub fn far_clip_at(&self, shot: usize) -> Option<f32> {
        self.far_clip.iter().filter(|(s, _)| *s <= shot).last().map(|(_, f)| *f)
    }
    /// Slate-local game position to engine space.
    pub fn world(&self, local: Vec3) -> Vec3 {
        engine(self.slate_origin + glam::Quat::from_rotation_y(self.slate_yaw) * local)
    }
    /// Slate-local game direction to engine space.
    pub fn world_dir(&self, local: Vec3) -> Vec3 {
        engine(glam::Quat::from_rotation_y(self.slate_yaw) * local)
    }
    // s13-cs_lc01: named-slate variants. Unknown/unresolved names retain the
    // legacy transform rather than panicking or inventing a new origin.
    pub fn world_slate(&self, slate: &str, local: Vec3) -> Vec3 {
        let Some(s) = self.slates.iter().find(|s| s.name.eq_ignore_ascii_case(slate)) else { return self.world(local); };
        let Some(origin) = s.origin else { return self.world(local); };
        engine(origin + glam::Quat::from_rotation_y(s.yaw) * local)
    }
    pub fn world_dir_slate(&self, slate: &str, local: Vec3) -> Vec3 {
        let Some(s) = self.slates.iter().find(|s| s.name.eq_ignore_ascii_case(slate)) else { return self.world_dir(local); };
        engine(glam::Quat::from_rotation_y(s.yaw) * local)
    }
    pub fn slate_at_shot(&self, shot: usize) -> Option<&str> {
        // scene14: select_slate persists until the next select_slate (it is not per shot).
        self.shot_slates.iter().take(shot + 1).rev().find_map(|s| s.as_deref())
    }
}

/// cam118: `<Cameras><Camera><Filename>` of cutscene `stem` in cutscene.xtbl, lowercased, without extension (`.cscx`).
pub fn xtbl_cameras(xtbl: &str, stem: &str) -> Vec<String> {
    let lower = xtbl.to_ascii_lowercase();
    let Some(p) = lower.find(&format!("<name>{}</name>", stem.to_ascii_lowercase())) else { return Vec::new() };
    let body = &lower[p..];
    let body = &body[..body.find("</cutscene>").unwrap_or(body.len())];
    let Some(a) = body.find("<cameras>") else { return Vec::new() };
    let body = &body[a..a + body[a..].find("</cameras>").unwrap_or(body.len() - a)];
    body.split("<filename>").skip(1).filter_map(|x| {
        let f = x[..x.find("</filename>")?].trim();
        let f = f.rsplit_once('.').map_or(f, |(b, _)| b);
        (!f.is_empty()).then(|| f.to_owned())
    }).collect()
}

fn stem_of(name: &str) -> String {
    let n = name.trim().to_ascii_lowercase();
    let n = n.trim_end_matches(".cts").trim_end_matches(".csc_xbox2").trim_end_matches(".lua");
    n.strip_prefix("cs_").unwrap_or(n).to_owned()
}

/// world152 SLATE152 (#254), see load().
pub fn slate152_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SLATE152").as_deref() != Ok("0"))
}

/// Scene-space pose (position, yaw) of slate `name`: the navpoint that carries +Slate_Name.
fn sc_slate152(scene: Option<&sr_cutscene::Scene>, name: &str) -> Option<(Vec3, f32)> {
    let n = scene?.navpoints.iter().find(|n| n.slate_name.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(name)))?;
    Some((n.position?, n.orientation.as_ref().and_then(|o| o.angle).unwrap_or(0.0)))
}

pub fn load(packs: &PackSet, name: &str) -> Result<CutsceneDef, String> {
    let stem = stem_of(name);
    let read = |ext: &str| packs.read(&format!("{stem}.{ext}")).map_err(|e| format!("{stem}.{ext}: {e}"));
    // cam118: a scene with 2+ <Camera> files in cutscene.xtbl (only lc08_scene02) plays them one after another.
    let cams118 = if csc::cam118_on() { packs.read("cutscene.xtbl").map(|x| xtbl_cameras(&String::from_utf8_lossy(&x), &stem)).unwrap_or_default() } else { Vec::new() };
    let camera = if cams118.len() > 1 {
        let mut tracks = Vec::new();
        for c in &cams118 {
            let b = packs.read(&format!("{c}.csc_xbox2")).map_err(|e| format!("{c}.csc_xbox2: {e}"))?;
            tracks.push(csc::parse(&b).map_err(|e| format!("{c}.csc_xbox2: {e}"))?);
        }
        let lens: Vec<(usize, f32)> = tracks.iter().map(|t| (t.shots.len(), t.duration)).collect();
        let joined = csc::concat(tracks);
        log::info!("cam118: cutscene {stem}: camera files {cams118:?} (shots, s) {lens:?} -> {} shots, {:.3} s", joined.shots.len(), joined.duration);
        joined
    } else {
        csc::parse(&read("csc_xbox2")?).map_err(|e| format!("{stem}.csc_xbox2: {e}"))?
    };
    let cts = read("cts").ok().and_then(|b| sr_cutscene::parse(&b).map_err(|e| log::warn!("cutscene: {stem}.cts: {e}")).ok());
    let scene = cts.as_ref().map(|c| c.scene());
    let plan = read("lua").map(|b| lua::parse(&String::from_utf8_lossy(&b))).unwrap_or_default();
    { // scene14: list the scene's other Lua layers (_1_auto, _4_scripted, _5_fx, ...) - not parsed yet.
        let mut layers: Vec<String> = packs.by_extension("lua").map(|(_, e)| e.name.to_ascii_lowercase()).filter(|n| n.starts_with(&stem.to_ascii_lowercase())).collect();
        layers.sort();
        layers.dedup();
        log::info!("scene14: cutscene {stem}: lua files {layers:?}");
    }
    let mut slate_origin = Vec3::ZERO;
    let mut slate_yaw = 0.0;
    let mut slates: Vec<SlateDef> = Vec::new();
    let mut actors: Vec<ActorDef> = Vec::new();
    if let Some(sc) = &scene {
        if let Some(p) = sc.navpoints.iter().find(|n| n.name.eq_ignore_ascii_case("CS_$IngamePos")).and_then(|n| n.position) {
            slate_origin = p;
        } else {
            log::warn!("cutscene {stem}: no CS_$IngamePos, slate at the world origin (UNRESOLVED, see incoming/s9-csslate/slates.csv)");
        }
        // s13-cs_lc01: the zero-position navpoint names each slate. The
        // scene-wide CS_$IngamePos is the origin for every slate when present;
        // otherwise leave the slate unresolved until a level/mission CTS is
        // supplied by the caller.
        for n in &sc.navpoints {
            let Some(name) = n.slate_name.as_deref() else { continue; };
            if slates.iter().any(|s: &SlateDef| s.name.eq_ignore_ascii_case(name)) { continue; }
            let yaw = n.orientation.as_ref().and_then(|o| o.angle).unwrap_or(0.0);
            slates.push(SlateDef { name: name.to_owned(), origin: Some(slate_origin).filter(|_| sc.navpoints.iter().any(|x| x.name.eq_ignore_ascii_case("CS_$IngamePos"))), yaw });
        }
        if let Some(a) = sc.navpoints.iter().find(|n| n.slate_name.is_some()).and_then(|n| n.orientation.as_ref()).and_then(|o| o.angle) {
            slate_yaw = a;
        }
        for c in &sc.characters {
            let base = c.character_type.clone().unwrap_or_else(|| c.name.trim_start_matches("CS_").to_owned());
            let preset = match &c.variant {
                Some(v) if !v.is_empty() && !(csvar130_on() && v.eq_ignore_ascii_case("undefined")) => format!("{base}#{v}"),
                _ => csvar130_preset(&stem, &c.name, base),
            };
            let start = c
                .start_nav
                .as_deref()
                .and_then(|n| sc.navpoints.iter().find(|p| p.name.eq_ignore_ascii_case(n)))
                .and_then(|n| n.position);
            let start_yaw = c.start_nav.as_deref().and_then(|n| sc.navpoints.iter().find(|p| p.name.eq_ignore_ascii_case(n))).and_then(|n| n.orientation.as_ref()).and_then(|o| o.angle); // face107
            // s10-tss_props: CTS +Item attributes are the actor's initial
            // inventory; the Lua equip calls below only describe changes.
            let items = c
                .extra
                .attributes
                .iter()
                .filter(|a| a.key.eq_ignore_ascii_case("Item"))
                .filter_map(|a| a.value.as_text())
                .map(|item| (0, item.to_owned()))
                .collect();
            let slate = c.start_nav.as_deref().and_then(|n| sc.navpoints.iter().find(|p| p.name.eq_ignore_ascii_case(n))).and_then(|n| n.uses_slate.clone());
            actors.push(ActorDef { name: c.name.clone(), preset, shots: start.map(|p| vec![(0, Some(p), None)]).unwrap_or_default(), visible: Vec::new(), visible_late: Vec::new(), items, armed: None, ambient: None, rigid_prop: c.character_type.as_deref().is_some_and(|t| t.to_ascii_lowercase().starts_with("cs_")), slates: slate.map(|s| vec![(0, s)]).unwrap_or_default(), start_yaw, actseq: Vec::new() });
        }
    }
    // play150 SLATE150: the level's own slate transform (position AND yaw), before any of the older guesses below.
    if super::slate150::on() {
        let ingame = Some(slate_origin).filter(|p| *p != Vec3::ZERO);
        // slates the Lua selects / teleports to without a CTS navpoint of their own
        for c in plan.shots.iter().flat_map(|s| &s.calls) {
            let (lua::Call::Slate(n) | lua::Call::Teleport(_, _, n)) = c else { continue };
            if !n.is_empty() && !slates.iter().any(|s| s.name.eq_ignore_ascii_case(n)) && super::slate150::find(&stem, n, ingame).is_some() {
                slates.push(SlateDef { name: n.clone(), origin: None, yaw: 0.0 });
            }
        }
        for (i, s) in slates.iter_mut().enumerate() {
            let Some((o, y)) = super::slate150::find(&stem, &s.name, ingame) else { continue };
            log::info!("slate150: cutscene {stem}: slate {} {:?} yaw {:.1} -> {o:?} yaw {:.1} deg", s.name, s.origin, s.yaw.to_degrees(), y.to_degrees());
            // world152 SLATE152 (#254): actors, cameras and teleports are written in SCENE space, and the slate's own navpoint
            // ($Pos / $Orient beside +Slate_Name) says where the slate stands in that space. World = W(slate) * A(slate)^-1 * p.
            // VERIFIED retail data: vk09_scene04's two slates have the offset (-8.160, -130.323, 8.199) and orient 3.66519 in the
            // .cts; turned by -3.66519 that is the offset of the two level slates to 0.4 mm. Also wr08_scene02 / tss_final01 (their
            // navpoint = the world position, actors in world coordinates), lc07_scene02 (bedroom slate at x -55, actors at x -54).
            // STILWATER_SLATE152=0 = old (the slate taken as the origin of scene space).
            let (o, y) = match sc_slate152(scene.as_ref(), &s.name) {
                Some((ap, ay)) if slate152_on() => {
                    let yc = y - ay;
                    let oc = o - glam::Quat::from_rotation_y(yc) * ap;
                    if ap.length() > 0.02 || ay != 0.0 { log::info!("slate152: cutscene {stem}: slate {} stands at {ap:?} / {:.1} deg in the scene -> scene origin {oc:?} yaw {:.1} deg", s.name, ay.to_degrees(), yc.to_degrees()); }
                    (oc, yc)
                }
                _ => (o, y),
            };
            s.origin = Some(o);
            s.yaw = y;
            if i == 0 { slate_origin = o; slate_yaw = y; }
        }
    }
    // s13-cs_lc01: LC02 scene02 is exported without CS_$IngamePos, but its
    // authored slate is repeated in the paired level/mission CTS.
    if stem.eq_ignore_ascii_case("lc02_scene02") {
        if let Ok(bytes) = packs.read("lc04_scene02.cts")
            && let Ok(level) = sr_cutscene::parse(&bytes)
        {
            for n in level.scene().navpoints {
                let Some(name) = n.slate_name else { continue };
                let Some(origin) = level.scene().navpoints.iter().find(|x| x.name.eq_ignore_ascii_case("CS_$IngamePos")).and_then(|x| x.position) else { continue };
                if let Some(s) = slates.iter_mut().find(|s| s.name.eq_ignore_ascii_case(&name)) { s.origin = Some(origin); }
            }
        }
    }
    // scene14: a slate is a world anchor shared between scenes (lc03_scene01 reuses lc01's
    // slate_church_dexroom). Resolve the remaining slates from any other cutscene CTS that names the
    // same slate and has CS_$IngamePos (origin + that slate navpoint's yaw).
    if slates.iter().any(|s| s.origin.is_none()) {
        let mut names: Vec<String> = packs.by_extension("cts").map(|(_, e)| e.name.clone()).collect();
        names.sort();
        names.dedup();
        for file in names {
            if slates.iter().all(|s| s.origin.is_some()) { break; }
            if stem_of(&file).eq_ignore_ascii_case(&stem) { continue; }
            let Ok(bytes) = packs.read(&file) else { continue };
            let Ok(other) = sr_cutscene::parse(&bytes) else { continue };
            let sc = other.scene();
            let Some(origin) = sc.navpoints.iter().find(|x| x.name.eq_ignore_ascii_case("CS_$IngamePos")).and_then(|x| x.position) else { continue };
            for n in &sc.navpoints {
                let Some(name) = n.slate_name.as_deref() else { continue };
                if let Some(s) = slates.iter_mut().find(|s| s.origin.is_none() && s.name.eq_ignore_ascii_case(name)) {
                    s.origin = Some(origin);
                    s.yaw = n.orientation.as_ref().and_then(|o| o.angle).unwrap_or(s.yaw);
                    log::info!("scene14: cutscene {stem}: slate {name} anchored from {file} at {origin:?} yaw {:.3}", s.yaw);
                }
            }
        }
    }
    // act149 (#254): activity intro cutscenes without CS_$IngamePos (hitman_airport, insurance_barrio ...): anchor the
    // unresolved slate at the activity's start navpoint (GUESSED; where retail has the origin it lies 3-17 m from it).
    if slates.iter().any(|s| s.origin.is_none()) && let Some(o) = crate::activity145::cs_anchor149(&stem) {
        for s in slates.iter_mut().filter(|s| s.origin.is_none()) {
            s.origin = Some(o);
            log::info!("act149: cutscene {stem}: slate {} anchored at the activity start {o:?} (game)", s.name);
        }
    }
    for s in &slates {
        if s.origin.is_none() {
            log::warn!("cutscene {stem}: slate {} has no level/mission CTS origin; retaining legacy fallback", s.name);
        }
    }
    let mut audio = None;
    let mut fade_in = 0.0;
    let mut fade_out = 0.0;
    let mut fades: Vec<(f32, bool, f32)> = Vec::new(); // scene12
    let mut other = Vec::new();
    let mut level_lights = Vec::new();
    let mut spawning: Vec<(f32, Option<bool>, Option<bool>)> = Vec::new(); // scene15
    let mut shot_slates = vec![None; camera.shots.len()];
    let mut time_of_day = None; // cutscene10
    let mut far_clip = Vec::new(); // cutscene10
    // scene24 (s23-lc01_dark): several scenes ship `<stem>_lightsets.xtbl` without the `cutscene_` prefix
    // (lc01_scene01, lc03_scene01): the old single-name lookup gave them zero lights (lc01 near-black).
    let light_bytes = [format!("cutscene_{stem}_lightsets.xtbl"), format!("{stem}_lightsets.xtbl")].into_iter().find_map(|n| packs.read(&n).ok());
    let mut light_records = light_bytes.as_deref().and_then(|b| lights::parse_records(b).ok()).unwrap_or_default(); // s11-lights
    let mut light_ambient = light_bytes.as_deref().and_then(lights::parse_ambient); // scene24
    let mut light_sets = vec![lights::ShotLightSet::default(); camera.shots.len()]; // s11-lights
    let last = camera.shots.len().saturating_sub(1);
    for sp in &plan.shots {
        let shot = sp.index.min(last);
        let shot_t = camera.shots.get(shot).map_or(0.0, |s| s.start); // scene12
        let mut delay = 0.0f32; // scene12: delay() offset inside this shot thread
        for c in &sp.calls {
            let actor = |actors: &mut Vec<ActorDef>, a: &str| -> usize {
                if let Some(i) = actors.iter().position(|x| x.name.eq_ignore_ascii_case(a)) {
                    return i;
                }
                let preset = if a.eq_ignore_ascii_case(PLAYER) { "player".to_owned() } else { a.trim_start_matches("CS_").to_owned() };
                actors.push(ActorDef { name: a.to_owned(), preset, shots: Vec::new(), visible: Vec::new(), visible_late: Vec::new(), items: Vec::new(), armed: None, ambient: None, rigid_prop: false, slates: Vec::new(), start_yaw: None, actseq: Vec::new() });
                actors.len() - 1
            };
            match c {
                lua::Call::Teleport(a, p, _) => {
                    let i = actor(&mut actors, a);
                    actors[i].shots.push((shot, Some(*p), None));
                    if let lua::Call::Teleport(_, _, slate) = c { actors[i].slates.push((shot, slate.clone())); }
                }
                lua::Call::Action(a, clip) => {
                    let i = actor(&mut actors, a);
                    actors[i].shots.push((shot, None, Some(clip.clone())));
                }
                lua::Call::Slate(slate) => { if let Some(x) = shot_slates.get_mut(shot) { *x = Some(slate.clone()); } }
                lua::Call::Audio(cue, _) => audio = audio.clone().or(Some(cue.clone())),
                lua::Call::Delay(s) => delay += *s, // scene12
                lua::Call::FadeIn(s) => {
                    if shot == 0 && delay == 0.0 { fade_in = *s; }
                    fades.push((shot_t + delay, false, *s)); // scene12
                }
                lua::Call::FadeOut(s) => {
                    fade_out = *s;
                    fades.push((shot_t + delay, true, *s)); // scene12
                }
                lua::Call::Other(n, a) => {
                    // scene15: ambient spawning control (world peds/traffic hidden while the scene says so).
                    let on = !a.trim().eq_ignore_ascii_case("false");
                    // actseq112: thread_new("scripted_eventN", ..) starts a thread at this point of the shot; its
                    // play_action_sequence calls (after its own delay()s) drive clip-less extras.
                    if n == "thread_new" && super::actseq112::on() {
                        let f = a.split(',').next().unwrap_or("").trim().trim_matches('"');
                        if let Some((_, body)) = plan.funcs.iter().find(|(x, _)| x == f) {
                            let mut d = delay;
                            for bc in body {
                                match bc {
                                    lua::Call::Delay(s) => d += *s,
                                    lua::Call::Other(bn, raw) if bn == "play_action_sequence" => {
                                        if let Some((who, entries)) = super::actseq112::parse_args(raw)
                                            && let Some(i) = actors.iter().position(|x| x.name.eq_ignore_ascii_case(&who))
                                        {
                                            actors[i].actseq.push((shot_t + d, entries));
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                    if n == "npc_unholster_best_weapon" {
                        // front26: the gun comes out (retail tss_intro shot 17)
                        // csprop114: hitman_chinatown calls npc_unholster_best_weapon("magnuml", "CS_wong") - the actor is the
                        // LAST argument (old code made an actor named 'magnuml", "CS_wong' and Wong's magnum stayed holstered).
                        let who = if super::cine114::csprop_on() { super::cine114::unholster_actor(a) } else { a.trim().trim_matches('"').to_string() };
                        let i = actor(&mut actors, &who);
                        actors[i].armed = Some(actors[i].armed.map_or(shot, |s| s.min(shot)));
                    }
                    if n == "npc_holster" && super::cine114::csprop_on() {
                        // csprop114: the held item is put away (lc10_scene02 Angelo pockets his cellphone): empty hands from here.
                        // Only undoes an earlier npc_unholster_best_weapon: tss_intro npc_holster("CS_wra") at shot 10 comes
                        // before his unholster (shot 17) while his clips 11-15 swing the inv_item_equip bat (prop bone in the
                        // hand, out/s113/intro113/dump113.txt) -> the bat stays.
                        let i = actor(&mut actors, a.split(',').next().unwrap_or("").trim().trim_matches('"'));
                        if actors[i].armed.is_some_and(|s| s <= shot) { actors[i].items.push((shot, String::new())); }
                    }
                    match n.as_str() {
                        "spawning_remove_all" => spawning.push((shot_t + delay, Some(false), Some(false))),
                        "spawning_peds" => spawning.push((shot_t + delay, Some(on), None)),
                        "spawning_cars" | "spawning_vehicles" => spawning.push((shot_t + delay, None, Some(on))),
                        _ => {}
                    }
                    other.push(format!("{n}({a})"))
                }
                // cutscene10: per-shot visibility, items, time of day, far clip.
                lua::Call::Hide(a) | lua::Call::Show(a) => {
                    let i = actor(&mut actors, a);
                    if delay > 0.0 { actors[i].visible_late.push((shot_t + delay, matches!(c, lua::Call::Show(_)))); } else { actors[i].visible.push((shot, matches!(c, lua::Call::Show(_)))); } // scene12
                }
                lua::Call::Equip(item, a) => {
                    if a.trim().is_empty() { continue; } // csp112: set_human_cutscene_weapon without an actor (tss_final01 player)
                    let i = actor(&mut actors, a);
                    if super::runtime::is_firearm(item) { actors[i].armed = Some(actors[i].armed.map_or(shot, |s| s.min(shot))); } // front26
                    actors[i].items.push((shot, item.clone()));
                }
                lua::Call::TimeOfDay(h) => time_of_day = time_of_day.or(Some(*h)),
                lua::Call::LevelLights(enabled) => level_lights.push((shot, *enabled)),
                lua::Call::FarClip(f) => far_clip.push((shot, *f)),
                lua::Call::LightSet(names, enabled) => { // s11-lights
                    if let Some(set) = light_sets.get_mut(shot) {
                        if *enabled { set.enabled.extend(names.iter().cloned()); } else { set.disabled.extend(names.iter().cloned()); }
                    }
                }
                _ => {}
            }
        }
    }
    // tod105: only the <LightSet> for the clock (the scene's set_time_of_day, else the game clock), not all of them.
    if lights::tod105_on() && let Some(bytes) = light_bytes.as_deref() {
        let hour = time_of_day.unwrap_or_else(lights::cs_hour105);
        if let Some((set, recs, amb)) = lights::pick_set105(bytes, hour) {
            log::info!("tod105: cutscene {stem} hour {hour:.2}: light set {set:?} {} of {} lights", recs.len(), light_records.len());
            light_records = recs;
            if amb.is_some() { light_ambient = amb; }
        }
    }
    // scene24 (s23-lc01_dark): a scene whose Lua never calls light_set_lights (lc01_scene01: only
    // set_level_lights(false)) uses its whole authored pool: every record on the shot's slate (GUESSED rule).
    if !light_records.is_empty() && light_sets.iter().all(|s| s.enabled.is_empty() && s.disabled.is_empty()) {
        let mut slate: Option<String> = None; // select_slate persists (slate_at_shot)
        for (i, set) in light_sets.iter_mut().enumerate() {
            if let Some(Some(x)) = shot_slates.get(i) { slate = Some(x.clone()); }
            set.enabled = light_records.iter().filter(|r| r.slate.is_empty() || slate.as_deref().map_or(true, |s: &str| s.eq_ignore_ascii_case(&r.slate))).map(|r| r.name.clone()).collect();
        }
    }
    let subtitles = load_subs(packs, &stem);
    // cutscene10: the scene soundtrack from cutscene.xtbl when the Lua has no audio_play (tss_intro).
    if audio.is_none() {
        audio = packs.read("cutscene.xtbl").ok().and_then(|x| super::subs::soundtracks(&String::from_utf8_lossy(&x), &stem).into_iter().next());
    }
    let end_time_of_day = plan.end_calls.iter().find_map(|c| if let lua::Call::TimeOfDay(h) = c { Some(*h) } else { None }); // cutscene10
    // s11-walkers: tss_intro starts these from scripted_event1..9. The Lua
    // parser records ordinary calls but does not execute its threads.
    if stem.eq_ignore_ascii_case("tss_intro") {
        install_tss_intro_ambient(&mut actors);
    }
    fades.sort_by(|a, b| a.0.total_cmp(&b.0)); // scene12
    for a in &mut actors { a.visible_late.sort_by(|x, y| x.0.total_cmp(&y.0)); }
    for a in &mut actors { a.actseq.sort_by(|x, y| x.0.total_cmp(&y.0)); } // actseq112
    if actors.iter().any(|a| !a.actseq.is_empty()) { log::info!("actseq112: {stem}: {:?}", actors.iter().filter(|a| !a.actseq.is_empty()).map(|a| (&a.name, &a.actseq)).collect::<Vec<_>>()); }
    Ok(CutsceneDef { name: stem, camera, actors, slate_origin, slate_yaw, slates, shot_slates, audio, chunks: plan.chunks, fade_in, fade_out, fades, other_calls: other, level_lights, spawning, subtitles, time_of_day, far_clip, end_time_of_day, light_records, light_sets, light_ambient })
}

// s11-walkers: positions are slate-local CTS navpoints; shot indices are
// zero-based (thread_new(..., 1) starts in shot 1).
// scene14: clips VERIFIED from the retail skeleton-set tables (research/interiors/xtbl):
// character.xtbl Anim_Set pd_x_f_poor-01 = PFL1, pd_w_f_ho-02 = PFL1_High_Heels (parent PFL1),
// pd_x_m_hustler-01 = PML1. PFL1 Default group: walk pfl1_bs_walk, run pfl1_bs_run, stand pfl1_bs_sd,
// drunk stand pml1_dk_sd, idle flirt pfl1_bs_sd_idle_flr, idle Fix Hair pfl1_bs_sd_idle_hair.
// PML1: drunk stand pml1_dk_sd, talk yell pml1_bs_sd_talk_yel, angry stand pml1_bs_sd_reac_srp.
// move_to(name, path, 3) = sprint (ug_lib.lua); PFL1 -> PML1 -> CML1_Vehicles -> GML1_Vehicles has no
// sprint state, so run is used (GUESSED fallback). play_action_sequence (ug_lib.lua) plays each entry once
// (state: one cycle, action: once) and leaves the NPC in its last animation state (= idle here).
fn install_tss_intro_ambient(actors: &mut [ActorDef]) {
    #[allow(clippy::too_many_arguments)]
    let set = |actors: &mut [ActorDef], name: &str, start_shot: usize, target: Vec3, speed: Option<f32>, start_yaw: f32, clips: &[&str], idle: &str| {
        if let Some(a) = actors.iter_mut().find(|a| a.name.eq_ignore_ascii_case(name)) {
            a.ambient = Some(AmbientDef { start_shot, target, speed, start_yaw, clips: clips.iter().map(|s| (*s).to_owned()).collect(), idle: idle.to_owned() });
        }
    };
    set(actors, "CS_walker01", 0, Vec3::new(16.382, 0.0, 0.884), Some(1.0), 1.58368, &["pfl1_bs_walk"], "pfl1_bs_sd");
    set(actors, "CS_walker02", 0, Vec3::new(10.969, -0.001, -0.750), Some(1.0), 5.14248, &["pfl1_bs_walk"], "pfl1_bs_sd");
    set(actors, "CS_ho02", 0, Vec3::new(6.131, 0.0, -1.293), None, 5.34738, &[], "pfl1_bs_sd");
    set(actors, "CS_stander01", 0, Vec3::new(5.136, 0.0, -0.875), None, 2.09115, &["pml1_dk_sd", "pml1_bs_sd_talk_yel"], "pml1_dk_sd");
    set(actors, "CS_walker03", 2, Vec3::new(-22.124, -0.001, -0.491), Some(3.0), 0.0682402, &["pfl1_bs_run"], "pfl1_bs_sd");
    set(actors, "CS_ho03", 3, Vec3::new(-27.908, 0.0, 17.157), None, 2.87194, &["pfl1_bs_sd", "pfl1_bs_sd_idle_flr"], "pfl1_bs_sd");
    set(actors, "CS_ho04", 3, Vec3::new(-31.030, 0.0, 15.941), None, 2.87194, &["pfl1_bs_sd", "pfl1_bs_sd_idle_hair"], "pfl1_bs_sd");
    set(actors, "CS_stander02", 4, Vec3::new(-4.522, 0.0, -28.940), None, 4.56865, &[], "pml1_bs_sd_reac_srp");
    set(actors, "CS_stander03", 4, Vec3::new(-5.023, 0.0, -29.072), None, 1.47209, &[], "pml1_dk_sd");
}

/// Every cutscene in the packfiles (names of `*.csc_xbox2`, sorted).
pub fn all_names(packs: &PackSet) -> Vec<String> {
    let mut v: Vec<String> = packs.by_extension("csc_xbox2").map(|(_, e)| stem_of(&e.name)).collect();
    if super::csc::cam118_on() { // cam118: lc08_scene02_cam01/_cam02 -> lc08_scene02 (when <stem>.cts exists)
        for n in v.iter_mut() {
            if let Some((base, num)) = n.rsplit_once("_cam") {
                if !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit()) && packs.read(&format!("{base}.cts")).is_ok() { *n = base.to_owned(); }
            }
        }
    }
    v.sort();
    v.dedup();
    v
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    #[test]
    fn cam118_xtbl_cameras_and_concat() {
        let x = "<Cutscene><Name>a_scene</Name><Cameras><Camera><Filename>A_scene.CSCX</Filename></Camera></Cameras></Cutscene>\
                 <Cutscene><Name>lc08_scene02</Name><Cameras><Camera><Filename>lc08_scene02_cam01.cscx</Filename><Preload>True</Preload></Camera>\
                 <Camera><Filename>lc08_scene02_cam02.cscx</Filename></Camera></Cameras><Animations><Filename>x.animx</Filename></Animations></Cutscene>";
        assert_eq!(super::xtbl_cameras(x, "a_scene"), vec!["a_scene".to_owned()]);
        assert_eq!(super::xtbl_cameras(x, "lc08_scene02"), vec!["lc08_scene02_cam01".to_owned(), "lc08_scene02_cam02".to_owned()]);
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
        let packs = sr_formats::vpp::PackSet::open_dir(dir).unwrap();
        let d = super::load(&packs, "lc08_scene02").unwrap();
        assert_eq!(d.camera.shots.len(), 18);
        assert!((d.camera.duration - 45.0).abs() < 0.01, "{}", d.camera.duration);
        assert!((d.camera.shots[10].start - 18.633).abs() < 0.01);
    }

    #[test]
    fn named_slate_transform_preserves_lc01_and_tss_origins() {
        let d = super::CutsceneDef {
            name: "test".into(), camera: super::csc::CameraTrack { shots: Vec::new(), duration: 0.0 }, actors: Vec::new(),
            slate_origin: Vec3::new(-761.6723, -2.0685, 75.2462), slate_yaw: 0.0,
            slates: vec![super::SlateDef { name: "slate_church_dexroom".into(), origin: Some(Vec3::new(-761.6723, -2.0685, 75.2462)), yaw: 0.0 }], shot_slates: Vec::new(),
            audio: None, chunks: Vec::new(), fade_in: 0.0, fade_out: 0.0, fades: Vec::new(), other_calls: Vec::new(), level_lights: Vec::new(), spawning: Vec::new(), subtitles: Vec::new(), time_of_day: None, far_clip: Vec::new(), end_time_of_day: None, light_records: Vec::new(), light_sets: Vec::new(), light_ambient: None,
        };
        let p = d.world_slate("slate_church_dexroom", Vec3::new(-1.333, 0.0, -1.89));
        assert!((p - Vec3::new(763.0053, -2.0685, 73.3562)).length() < 1.0e-3);
    }

    #[test]
    fn cts_item_attributes_are_represented() {
        let cts = sr_cutscene::parse(
            b"#Humans\r\n$Human: \"CS_hustler\"\r\n$Char type: \"PD_X_M_Hustler-01\"\r\n+Item: \"watchcase\"\r\n+Item: \"magnuml\"\r\n",
        )
        .expect("synthetic CTS");
        let c = &cts.scene().characters[0];
        let items: Vec<_> = c
            .extra
            .attributes
            .iter()
            .filter(|a| a.key.eq_ignore_ascii_case("Item"))
            .filter_map(|a| a.value.as_text())
            .collect();
        assert_eq!(items, ["watchcase", "magnuml"]);
    }
}

/// cutscene9: subtitles for `stem` (empty when the tables are missing).
fn load_subs(packs: &PackSet, stem: &str) -> Vec<super::subs::Subtitle> {
    let Ok(x) = packs.read("cutscene.xtbl") else {
        log::warn!("cutscene {stem}: cutscene.xtbl not in the packfiles, no subtitles");
        return Vec::new();
    };
    let strings = packs.read("US_Strings.txt").map(|b| crate::mission::defs::Strings::parse(&b)).unwrap_or_default();
    let subs = super::subs::build(&String::from_utf8_lossy(&x), &strings, stem);
    log::info!("cutscene {stem}: {} subtitles ({} strings)", subs.len(), strings.len());
    if std::env::var_os("STILWATER_FACE_DEBUG").is_some() {
        for x in &subs { log::info!("avs18 sub: {stem} {:.2}-{:.2} {}", x.start, x.end, x.text.chars().take(60).collect::<String>()); } // avs18
    }
    subs
}

#[cfg(test)]
mod ambient_tests {
    use super::*;

    #[test]
    fn tss_intro_table_covers_all_ambient_actors() {
        let names = [
            "CS_walker01", "CS_walker02", "CS_ho02", "CS_stander01",
            "CS_walker03", "CS_ho03", "CS_ho04", "CS_stander02", "CS_stander03",
        ];
        let mut actors = names.iter().map(|name| ActorDef {
            name: (*name).to_owned(), preset: String::new(),
            shots: vec![(0, Some(Vec3::ZERO), None)], visible: Vec::new(), visible_late: Vec::new(),
            items: Vec::new(), armed: None, ambient: None, rigid_prop: false, slates: Vec::new(), start_yaw: None, actseq: Vec::new(),
        }).collect::<Vec<_>>();
        install_tss_intro_ambient(&mut actors);
        assert!(actors.iter().all(|a| a.ambient.is_some()));
        assert_eq!(actors[0].ambient.as_ref().unwrap().speed, Some(1.0));
        assert_eq!(actors[4].ambient.as_ref().unwrap().start_shot, 2);
    }
}

/// play130 #152 CSVAR130: a cutscene extra of a GENERIC character type (`<gang>_X_<sex>_...`, e.g. TS_X_M_Thug2-01) without a
/// `+Variant` (or "undefined", tss01_scene01) got the model's first variant, first VID choices and no tints -> the same Saint
/// 3-4x in one shot (tss01_scene03 uses TS_X_M_Thug2-01 for stander02, stander03 and saintsa; tss_main_story_intro for
/// CS_fatthug101 + CS_thug201). Such actors now get a per-actor seeded look (`@seed`, the people12 random ped look: variant,
/// VID groups, tints). Retail picks a random look for unspecified variants: GUESSED (the export writes "undefined").
/// Named story characters (`_A_` / `_B_` / `_W_` ...) keep their fixed look. STILWATER_CSVAR130=0 = old.
pub fn csvar130_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CSVAR130").map_or(true, |v| v.trim() != "0"))
}

fn csvar130_preset(stem: &str, actor: &str, base: String) -> String {
    let generic = base.split('_').nth(1).is_some_and(|t| t.eq_ignore_ascii_case("x"));
    if !csvar130_on() || !generic || base.contains('@') { return base; }
    let seed = sr_hash::volition_crc(format!("{}/{}", stem.to_ascii_lowercase(), actor.to_ascii_lowercase()).as_bytes()) | 1;
    format!("{base}@{seed}")
}

/// bugs143 CAST143 (#220 USER s141 'the big black Saint is still duplicated'): VIDNONE142 gave the extras retail chances, but two
/// extras of the same model could still roll the same face + cap + chain next to each other. Within one cutscene each further seeded
/// extra of a model now takes, out of 32 seeds, the first look that differs most from the looks already cast (model variant = face
/// counts 4, every other group 1). GUESSED (retail rolls at random; no seed is stored). STILWATER_CAST143=0 = old.
pub(super) fn cast143(assets: &sr_character::Assets, d: &mut CutsceneDef) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("STILWATER_CAST143").map_or(true, |v| v.trim() != "0")) || !csvar130_on() { return; }
    let scene220 = d.name.eq_ignore_ascii_case("tss01_scene03") && std::env::var("STILWATER_SCENE220").map_or(true, |v| v.trim() != "0"); // fix176
    let mut cast: Vec<(String, Vec<u32>)> = Vec::new();
    for a in &mut d.actors {
        let Some((base, seed)) = a.preset.rsplit_once('@').and_then(|(b, s)| Some((b.to_owned(), s.parse::<u32>().ok()?))) else { continue };
        if base.contains('#') { continue; } // the scene names the variant
        let key = base.to_ascii_lowercase();
        let taken: Vec<Vec<u32>> = cast.iter().filter(|c| c.0 == key).map(|c| c.1.clone()).collect();
        let dist = |l: &[u32]| taken.iter().map(|t| l.iter().zip(t).enumerate().map(|(i, (x, y))| if x != y { if i == 0 { 4 } else { 1 } } else { 0 }).sum::<u32>()).min().unwrap_or(u32::MAX);
        // fix176 SCENE220 (#220, USER s141 + s144: the black Saint with black cap + gold chain behind the player is wrong). VERIFIED (exe
        // sub_8222ED00 / F7F8, right after the Variants parser): retail rolls the variant + its VID groups from the global random table for
        // every spawn, no look is stored for these extras. So any roll is retail; the one the USER never saw (variant Black with
        // necklace or hat) is not used in this scene. Look = [variant, shirts, pants, bling, hat, face], 99 = none. =0 old.
        let ban = |l: &[u32]| scene220 && key == "ts_x_m_thug2-01" && l.first() == Some(&0) && (l.get(3) != Some(&99) || l.get(4) != Some(&99));
        let mut best: Option<(u32, u32, Vec<u32>)> = None;
        for k in 0..if taken.is_empty() && !scene220 { 1 } else { 32u32 } {
            let s = seed.wrapping_add(k.wrapping_mul(0x9E37_79B8)) | 1;
            let Some(l) = sr_character::assemble::look143(assets, &format!("{base}@{s}")) else { break };
            if ban(&l) { continue; } // fix176
            let v = dist(&l);
            if best.as_ref().is_none_or(|b| v > b.0) { best = Some((v, s, l)); }
        }
        let Some((v, s, l)) = best else { continue };
        log::info!("cast143: {} {base} seed {seed} -> {s}, look {l:?} (differs from the others by {})", a.name, if v == u32::MAX { "-".into() } else { v.to_string() });
        a.preset = format!("{base}@{s}");
        cast.push((key, l));
    }
}
