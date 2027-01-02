// SPDX-License-Identifier: Apache-2.0
//! Window, input and the main loop.
//!
//! Controls: WASD move, Space/E up, Ctrl/Q down, Shift x5 speed, Alt x0.2,
//! mouse look while the right button is held, Tab (or left click) captures the
//! cursor for permanent mouse look, Esc releases it (Esc again quits),
//! scroll wheel changes base speed, P logs the camera position,
//! R reloads every chunk near the camera, F toggles fog, T / Shift+T step
//! the time of day by +1 / -1 hour.

use crate::assets::Assets;
use crate::world::World;
use crate::{Args, FAR, NEAR, apply_fog, default_camera, make_world};
use anyhow::{Result, anyhow};
use glam::Vec3;
use sr_render::{FlyCamera, Options, Renderer};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
/// perf23: live-harness PNG saves still running (main waits for them before exit).
pub static PNG_PENDING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowId};

const MOUSE_DEG_PER_PIXEL: f32 = 0.12;

#[path = "app_pad.rs"]
mod app_pad; // pad27: game pad -> menus / creator / in-game
#[path = "sr2_pad187.rs"]
pub(crate) mod sr2_pad187; // pad187: game pad in SR2 play
#[path = "trainer184.rs"]
pub(crate) mod trainer184; // trainer184: F10 trainer (cheat menu) for SR1 and SR2, everything off at start
#[path = "mission_bot33.rs"]
mod mission_bot33; // mission33: STILWATER_MISSION_BOT live story-mission driver
#[path = "gamesel56.rs"]
mod gamesel56; // gamesel56: NEW GAME SR1 / SR2 choice, SR2 pause + saves
#[path = "sr1_newgame105.rs"]
mod sr1_newgame105; // newgame105: NEW GAME / LOAD GAME drop the running mission + fresh state
#[path = "sr1_end112.rs"]
mod sr1_end112; // fin112: tss_final01 + credits before tss03
#[path = "sr1_cine115.rs"]
mod sr1_cine115; // cine115: #13 quit from a cutscene -> drop it (creator body + camera roll)
#[path = "act145_app.rs"]
mod act145_app; // act145 (#254): activities (Hitman, Chop Shop, Insurance Fraud)
#[path = "mods176_info.rs"]
mod mods176_info; // mods176: P key + want.txt for modders (only with a modinfo/ folder)
#[path = "mods175_app.rs"]
mod mods175_app; // mods175 (USER s175): mods/ folder: apply the chosen mods at a game start + QA
#[path = "bowl161_app.rs"]
mod bowl161_app; // bowl161 (USER s161): ten-pin bowling at Gutter Ball Lanes
#[path = "bugrep176_app.rs"]
mod bugrep176_app; // fix176 #149: F11 bug report text
#[path = "train176_app.rs"]
mod train176_app; // fix176 #252: ride the train at the El stations
#[path = "hoop171.rs"]
mod hoop171; // hoop171 (USER s171 #310): streetball shootaround on the Projects court
/// hoop172 (USER s172 #310): a basketball game runs -> hud.rs hides radar / health / weapon / crosshair (scorebug only).
pub(crate) fn hoop172_bare() -> bool { hoop171::bare172() } // hoop172
#[allow(unused_imports)]
pub(crate) use hoop171::hoop174_view; // team174: read-only basketball view (3v3 / 1v1 / mode menu) for look174
#[path = "dir144.rs"]
mod dir144; // dev144 (#70 #147 #150): director actions + custom mission (OFF unless F10 / STILWATER_DIR144_QA)
#[path = "sr1_phone114.rs"]
pub(crate) mod sr1_phone114; // phone114 / fix117 PHONE117: retail incoming story phone calls in free roam

#[derive(Default)]
struct DevConsole {
    open: bool,
    input: String,
    message: String,
    restore_capture: bool,
    modifiers: winit::keyboard::ModifiersState,
}

struct Running {
    console: DevConsole,
    sr2: Option<crate::sr2_map::WalkMap>,
    sr1_capture: bool,
    sr2qa55: crate::sr2_qa55::Qa, // sr2play55: STILWATER_SR2_MAP=1 auto start + SR2-mode QA screenshots
    window: Arc<Window>,
    renderer: Renderer,
    world: World,
    camera: FlyCamera,
    placed: bool,
    keys: HashSet<KeyCode>,
    rmb: bool,
    captured: bool,
    /// ui178: mouse capture before a store list opened.
    store_cap178: Option<bool>,
    fog_on: bool,
    last_frame: Instant,
    pace: crate::frame_pace::Pacer, // motion12: 60 FPS pacing + retail dt clamp
    title_timer: Instant,
    frames: u32,
    fps: f32,
    last_stats: sr_render::FrameStats,
    look: Look,
    player: crate::player::Player, // phys: walk mode (V / F1)
    entities: crate::entities::Entities,
    drive: crate::drive::Drive, // drive: enter/drive cars (F in walk mode)
    bikes: crate::bike::Bikes, // bike42: SR2 motorcycles (STILWATER_BIKE42=1)
    helis: crate::heli::Helis, // heli47: flyable SR2 heli (STILWATER_HELI47=1)
    peds: crate::peds::Peds, // peds: ambient pedestrians
    death33: crate::death33::Death33, // death33: player death flow
    ragdolls: crate::ragdoll::Ragdolls, // rag23: physics ragdolls (knockdown / car hit / death)
    menu_life: crate::menu_life::MenuLife, // s10-merge_menu: menu ambient state
    menu_movie: crate::menu_movie::Backdrop, // menu11: retail backdrop movie
    hud: crate::hud::HudLayer, // hud: in-game HUD (H)
    gps: crate::mission::gps::Gps,
    combat: crate::combat::Combat, // combat: weapons, health, cash, notoriety
    combat_in: crate::combat::InputState, // combat
    shops: crate::shops::Shops, // play2: stores + cribs
    radar_pois: crate::radar_pois::RadarPois, // hud18: radar icons (async)
    map30_all: Option<crate::radar_pois::Pois>, // map30: every icon + its retail unlock gate
    saves: crate::saves::Saves, // play2: F5 / F8, crib saves
    lmb: bool, // combat: fire button held
    mission: crate::mission::Mission, // lc01: story mission (marker, script, NPCs)
    store_rs143: (f32, f32), // cam143: pad right stick over an open store
    packs_dir143: Option<std::path::PathBuf>, // cam143
    frontend: crate::frontend::Frontend, // adopt1: title / main menu / creator / pause
    // s10-merge_menu: live resolution selection state.
    applied_resolution: u8,
    startup_size: (u32, u32),
    gfx53_applied: crate::options::GfxSettings, // gfx53: last graphics settings pushed to the engine
    traffic: crate::traffic::TrafficRuntime, // adopt7: ambient road traffic (--traffic)
    parked: crate::parked::ParkedCars, // crowd22: parked cars at the curbs
    doors: crate::doors::WorldDoors, // doors25: openable world doors
    door_prompt115: Option<String>, // door115: 'Press E to open the door.' while facing a closed door
    props27: crate::props_dyn::DynProps, // world27: knockable street props
    bld160: crate::bldmod::Blds, // bldmod (USER s160): custom buildings
    alley163: bowl161_app::alley163::Alley163, // alley163 (USER s163): people in the bowling alley
    hoop172: hoop171::Gfx172, // hoop172 (USER s172 #310): the 1v1 CPU basketball player's body
    hoop174: hoop171::Gfx174, // team174 (USER s174 #310): the 5 AI bodies of a 3v3 (2 Saints + 3 rivals)
    police: crate::police::Police, // adopt7: police response to notoriety
    interiors: crate::interiors::InteriorStreamer, // interior9: free-roam interior variants
    cutscene: Option<crate::cutscene::Cutscene>, // cutscene9: real in-engine cutscene playing
    cs_started: Option<String>, // cutscene9: mission cutscene already started (name)
    cs_prefetch: Option<crate::cutscene::Cutscene>, // load30: mission's first cutscene preloading while the player walks to the marker
    cs_skip_down: bool, // cutscene9: skip key latch
    cs_packs: Option<std::path::PathBuf>, // cutscene9: packfiles folder for the cutscene loader
    cs_return_camera: Option<(Vec3, f32, f32, f32)>, // cutscene10 (s10-tss_livepath): camera to restore after a live cutscene
    // s13-prologue: saintsrow_main state after tss_intro; the actual tss01
    // mission remains a separate adoption item.
    intro_handoff: bool,
    intro_post_fade_delay: Option<f32>,
    lw147: Option<f32>, // perf147 LODWAIT147: black hold alpha
    movie148: bool, // coord148 PRELOAD148: the fullscreen menu movie drew last frame (3D world hidden)
    /// hud33: retail saintsrow.lua church help timeline (seconds since the help was given,
    /// nag counter, next nag time, current help (string tag, seconds left)).
    hud33_intro: (f32, u32, f32, Option<(&'static str, f32)>),
    flow: Option<crate::flow_test::FlowTest>, // s10-newgame_e2e
    flow_failed: Option<String>, // s10-newgame_e2e
    flow_done: bool, // s10-newgame_e2e
    perf15: crate::perf15::Hitch, // perf15: HITCH logger
    perf15_live: crate::perf15::Live, // perf15: STILWATER_PERF_LIVE scripted run
    melee_live: crate::melee_live::Live, // melee16: STILWATER_MELEE_LIVE
    melee_cap: Option<String>, // melee16: live screenshot label this frame
    grab36: crate::grab36::Grab36, // sr2grab36: SR2 grab / human shield
    traffic_live: crate::traffic_live::Live, // traffic18: STILWATER_TRAFFIC_LIVE
    qa_live: crate::qa_live::Live, // qa19: STILWATER_QA_LIVE
    veh21_live: crate::veh21_live::Live, // veh21
    cs_live: crate::cs_live::CsLive, // scene21: STILWATER_CS_LIVE live cutscene check
    flow_skip: bool, // flow11: --flow-test requests the intro skip through the real key path
    vram_t: f32, // flow11: seconds since the last VRAM log (--flow-test or STILWATER_VRAM_LOG=1)
    vram_stage: &'static str, // flow11: stage of the last VRAM breakdown
    pad: app_pad::PadGlue, // pad27: XInput pad
}

/// Time of day state (rendering).
struct Look {
    tod: sr_render::TimeOfDay,
    hour: f32,
}

struct App {
    args: Args,
    assets: Arc<Assets>,
    state: Option<Running>,
    error: Option<anyhow::Error>,
}

pub fn run(args: Args, assets: Arc<Assets>) -> Result<()> {
    let event_loop = EventLoop::new().map_err(|e| anyhow!("event loop: {e}"))?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = App { args, assets, state: None, error: None };
    event_loop.run_app(&mut app).map_err(|e| anyhow!("event loop: {e}"))?;
    match app.error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

impl App {
    fn start(&mut self, el: &ActiveEventLoop) -> Result<()> {
        // s10-merge_menu: load persisted options before choosing the window size.
        let start = if self.args.flow_test {
            crate::frontend::Screen::Legal
        } else if self.args.no_menu || self.args.mission.is_some() {
            crate::frontend::Screen::InGame
        } else {
            crate::frontend::Screen::Legal // menu6: legal screen -> title -> main
        };
        let mut frontend = crate::frontend::Frontend::new(start);
        let requested = crate::frontend::resolution_size(frontend.options.resolution, (self.args.width, self.args.height));
        let attrs = Window::default_attributes()
            .with_title("Stilwater")
            .with_inner_size(PhysicalSize::new(requested.0, requested.1)); // s10-merge_menu: persisted startup resolution.
        if self.args.flow_test {
            // flow11: hard wall-clock watchdog so a hung flow test can never block the shared runner.
            let secs: u64 = std::env::var("STILWATER_FLOW_TIMEOUT").ok().and_then(|v| v.parse().ok()).unwrap_or(150);
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(secs));
                log::error!("flow-test FAILED: watchdog {secs}s wall clock exceeded, last stage {} - exiting", crate::flow_test::last_stage());
                crate::exit147(3);
            });
        }
        let window = Arc::new(el.create_window(attrs.with_visible(!self.args.flow_test).with_active(!qa_nofocus145())).map_err(|e| anyhow!("create window: {e}"))?);
        let size = window.inner_size();
        let gfx53 = frontend.options.gfx; // gfx53: graphics menu startup values (vsync / MSAA / shadow map size)
        let mut opts: Options = crate::look::options(&self.args, !self.args.no_vsync || (crate::options::gfx53_on() && gfx53.vsync));
        if crate::options::gfx53_on() {
            if gfx53.msaa_samples() == 1 { opts.msaa = 1; }
            opts.shadow_map_size = gfx53.shadow_map_size();
            sr_render::post53::set_menu_hdr(gfx53.hdr || crate::options::gfxmenu64_on()); // c54: menu HDR Lighting applies at startup // gfxmenu64: post chain always built -> every look row is live (hdr off = old look)
            log::info!("gfx53 startup: vsync {} msaa {} shadow map {} ({:?})", opts.vsync, opts.msaa, opts.shadow_map_size, gfx53);
        }
        crate::options::note_startup(gfx53);
        crate::gfx70::push(); // perfgpu70: anisotropy / texture detail are read when the renderer starts
        let melee_live = crate::interiors::tour154_on() /* int154 QA */ || sr1_cine115::qa_on() /* cine115 QA */ || act145_app::qa_on() /* act145 QA */ || bowl161_app::qa_on() /* bowl161 QA */ || mods175_app::qa_on() /* mods175 QA: offscreen renderer = its shots work */ || std::env::var("STILWATER_MELEE_LIVE").is_ok() || std::env::var("STILWATER_TRAFFIC_LIVE").is_ok() || std::env::var("STILWATER_QA_LIVE").is_ok() || std::env::var("STILWATER_VEH21_LIVE").is_ok_and(|v| !v.trim().is_empty()) || crate::cs_live::running() || crate::veh27_live::running() || crate::door32_live::running() || crate::vdmg33_live::running() || crate::police35_live::running() || crate::col33_live::running() || mission_bot33::on(); // drive40: + col33 offscreen // police35 // car33 // door32 // car32: + veh27 live // npc22: + veh21 live // scene21 // qa19 // traffic18: + traffic live // melee16: offscreen so the live harness can capture
        let boot62 = Instant::now(); // coord62b BOOT62: startup timing
        let mut renderer = if self.args.flow_test || (melee_live && !sr_render::qa_win95()) { // flicker95: QA_WIN95 = QA run in a real window
            Renderer::new_offscreen(self.args.width, self.args.height, &opts)?
        } else {
            Renderer::new_windowed(window.clone(), size.width, size.height, &opts)?
        };
        let t_r62 = boot62.elapsed().as_secs_f32();
        let mut hud = crate::hud::HudLayer::new(&self.assets, &mut renderer); // hud
        crate::mission::comp110::set_assets(self.assets.clone()); // comp110: lazy unlock pictures
        let t_h62 = boot62.elapsed().as_secs_f32();
        frontend.load_textures(&self.assets, &mut renderer);
        log::info!("boot62: renderer {t_r62:.2}s, hud {:.2}s, frontend textures {:.2}s (since renderer start)", t_h62 - t_r62, boot62.elapsed().as_secs_f32() - t_h62);
        frontend.start_boot_logos(); // front14: retail THQ + Volition logo movies first
        crate::sfx::init(self.assets.packs_dir.clone()); // audio12: game audio (menu, foley, vehicles, ambience)
        // s7-options: apply persisted display and minimap values before frame 1.
        crate::options::apply(&mut renderer, &mut hud.hud, &frontend.options);
        apply_fog(&mut renderer, &self.args);
        let look = Look { tod: crate::look::load_tod(&self.assets), hour: self.args.time };
        crate::look::set_time(&mut renderer, &look.tod, look.hour);
        mods175_app::set_assets(self.assets.clone()); // mods175
        mods176_info::start(&self.assets); // mods176
        let mut world = make_world(&self.args, &self.assets);
        if self.args.radius == crate::DEFAULT_RADIUS && std::env::var_os("STILWATER_FULL_RADIUS").is_none() {
            // flow11: user GPU OOM 18:07Z. 1500 m streams ~the whole city (flow11_7 VRAM log: 4.8 GB allocated /
            // 8.8 GB reserved by the creator, > an 8 GB RTX 4060). 700 m = the value lc01 mission shots already use;
            // the _al far LOD covers the distance. STILWATER_FULL_RADIUS=1 restores 1500 m.
            world.radius = 700.0;
        }
        world.max_full = crate::world::full_chunks_default(); // perf21: retail-like few detailed chunks, rest = _al layer
        let camera = default_camera(&self.args, world.combined_bounds(), world.start_hint());
        let placed = self.args.pos.is_some();
        let applied_resolution = frontend.options.resolution;
        let startup_size = (size.width, size.height);
        let pace = crate::frame_pace::Pacer::new(gfx53_cap(&self.args, &frontend.options.gfx), opts.vsync, window.current_monitor().and_then(|m| m.refresh_rate_millihertz()).map(|mhz| mhz as f32 / 1000.0)); // motion12 // gfx53: menu limiter (default off) + menu vsync
        self.state = Some(Running {
            console: Default::default(), sr2: None, sr1_capture: false, sr2qa55: Default::default(),
            window,
            renderer,
            world,
            camera,
            placed,
            keys: HashSet::new(),
            rmb: false,
            captured: false,
            store_cap178: None, // ui178
            fog_on: true,
            last_frame: Instant::now(),
            pace, // motion12
            gfx53_applied: { let mut a = crate::options::GfxSettings::default(); if crate::options::gfxmenu64_on() { a.hdr = !frontend.options.gfx.hdr; } a }, // gfx53: non-default saved values apply on frame 1 // gfxmenu64: + always push the post settings on frame 1
            title_timer: Instant::now(),
            frames: 0,
            fps: 0.0,
            last_stats: Default::default(),
            look,
            player: crate::player::Player::new(self.assets.clone()), // phys
            // spawn20 (coord20/qa20): the 3 parked demo cars popped in ~20 s after start in the sea at the
            // beach / across junction mouths and road lanes; retail has no cars parked in front of you
            // and F with no car near already spawns one (drive.rs). Normal game: off
            // (STILWATER_DEMO_CARS=1 restores); the headless --screenshot demos (main.rs) keep them.
            entities: crate::entities::Entities::new(self.assets.packs_dir.clone(), !self.args.no_demo_entities && demo_cars()), // spawn20
            drive: crate::drive::Drive::new(self.assets.packs_dir.clone(), !self.args.no_demo_entities && demo_cars()), // drive // spawn20
            peds: crate::peds::Peds::new(self.assets.packs_dir.clone(), self.args.time), // peds
            bikes: crate::bike::Bikes::new(), // bike42
            helis: crate::heli::Helis::new(), // heli47
            death33: Default::default(), // death33
            ragdolls: Default::default(), // rag23
            menu_life: crate::menu_life::MenuLife::new(), // s10-merge_menu: initialize once per window
            menu_movie: crate::menu_movie::Backdrop::default(), // menu11
            hud, // hud
            combat: { let mut c = crate::combat::Combat::new(self.assets.packs_dir.clone()); c.give = self.args.give.clone(); c }, // combat, play2: --give
            combat_in: Default::default(), // combat
            shops: crate::shops::Shops::new(self.assets.packs_dir.clone()), // play2
            radar_pois: crate::radar_pois::RadarPois::new(self.assets.packs_dir.clone()), // hud18
            map30_all: None, // map30
            saves: crate::saves::Saves::for_mission(self.args.mission.as_deref()), // play2
            lmb: false, // combat
            mission: crate::mission::Mission::new(
                self.assets.packs_dir.clone(),
                self.args.mission.as_deref().unwrap_or("lc01"),
                self.args.mission.is_some() && std::env::var("STILWATER_MISSION_ARM").as_deref() != Ok("1"), // map30 QA: ARM=1 = armed at its marker, not started
            ), // lc01
            frontend, // adopt1
            applied_resolution,
            startup_size,
            traffic: crate::traffic::TrafficRuntime::new(self.assets.packs_dir.clone(), self.args.traffic), // adopt7
            gps: Default::default(),
            parked: crate::parked::ParkedCars::new(self.assets.packs_dir.clone(), self.args.traffic), // crowd22
            doors: crate::doors::WorldDoors::new(), // doors25
            door_prompt115: None, // door115
            props27: crate::props_dyn::DynProps::new(), // world27
            bld160: Default::default(), // bldmod
            alley163: Default::default(), // alley163
            hoop172: Default::default(), // hoop172
            hoop174: Default::default(), // team174
            police: crate::police::Police::new(self.assets.packs_dir.clone()), // adopt7
            interiors: crate::interiors::InteriorStreamer::new(), // interior9
            cutscene: self.args.cutscene.as_deref().map(|n| crate::cutscene::Cutscene::new(self.assets.packs_dir.clone(), n)), // cutscene9: --cutscene <name>
            cs_started: None,
            cs_prefetch: None, // load30
            cs_skip_down: false,
            cs_packs: self.assets.packs_dir.clone(),
            cs_return_camera: None, // cutscene10
            intro_handoff: false, // s13-prologue
            intro_post_fade_delay: None, // s13-prologue
            lw147: None, // perf147
            movie148: false, // coord148 PRELOAD148
            hud33_intro: (0.0, 1, 120.0, None), // hud33
            flow: self.args.flow_test.then(crate::flow_test::FlowTest::new),
            flow_failed: None,
            flow_done: false,
            perf15: Default::default(), // perf15
            perf15_live: Default::default(), // perf15
            melee_live: Default::default(), // melee16
            melee_cap: None, // melee16
            grab36: Default::default(), // sr2grab36
            traffic_live: Default::default(), // traffic18
            qa_live: Default::default(), // qa19
            veh21_live: Default::default(), // veh21
            cs_live: Default::default(), // scene21
            flow_skip: false, // flow11
            vram_t: 0.0, // flow11
            vram_stage: "", // flow11
            pad: Default::default(), // pad27
            store_rs143: (0.0, 0.0), // cam143
            packs_dir143: self.assets.packs_dir.clone(), // cam143
        });
        if self.args.creator && !self.args.flow_test {
            // adopt1: --creator
            if let Some(st) = self.state.as_mut() {
                st.menu_action(crate::frontend::Action::OpenCreator, self.assets.packs_dir.as_deref());
            }
        }
        log::info!("{}", CONTROLS);
        Ok(())
    }
}

const CONTROLS: &str = "controls: Ctrl+Shift+C developer console (map sr2 / map sr1) | WASD move | Space/E up, Ctrl/Q down | Shift fast, Alt slow | hold right mouse (or Tab/left click to capture) to look | Esc release/quit | wheel speed | P log position | R reload | F fog | T/Shift+T time of day | H HUD | walk mode: 1/2/0 or wheel weapon, hold RMB aim, LMB fire, R reload";

impl Running {
    /// adopt1: act on a frontend result.
    fn menu_action(&mut self, a: crate::frontend::Action, packs_dir: Option<&std::path::Path>) -> bool {
        use crate::frontend::Action;
        self.mods175_action(&a); // mods175: new game / load game = the chosen mods become active
        if matches!(a, Action::StartGame(_) | Action::StartSr2 | Action::ToMainMenu) { self.trainer184_reset("new game / main menu"); } // trainer184
        if let Some(q) = self.gamesel56_action(&a) { return q; } // gamesel56
        match a {
            Action::StartSr2 | Action::LoadSr2(_) | Action::SaveSr2(_) => {} // gamesel56 (handled above)
            Action::OpenCreator => {
                self.cine115_drop_cutscene("creator opens"); // cine115 #13
                self.newgame105_qa(); // newgame105 QA repro (env STILWATER_NEWGAME105_QA only; also with =0 for the A/B)
                if self.frontend.open_creator(packs_dir) {
                    // creator7: the creator always opens at the retail creation spot
                    // (saintsrow_$player_start), not in front of the main-menu backdrop camera
                    let (mut feet, facing) = crate::creator::creation_spot();
                    feet.y = self.player.ground_at(feet).unwrap_or(feet.y);
                    self.look.hour = crate::creator::creator_hour(); // interior10: the retail creator is at night; cine115 #16: daytime (CREATOR115)
                    crate::look::set_time(&mut self.renderer, &self.look.tod, self.look.hour);
                    crate::creator::scene_enter(&mut self.renderer); // creator11: retail black creator backdrop
                    self.entities.set_showcase(Some((feet, facing)));
                    if let Some(c) = self.frontend.creator.as_mut() {
                        c.anchor = Some((feet, facing)); // creator6: per-page camera follows in frame()
                    }
                    let (pos, yaw, pitch) = crate::frontend::creator_camera(feet, facing);
                    self.camera.pos = pos;
                    self.camera.yaw_deg = yaw;
                    self.camera.pitch_deg = pitch;
                }
            }
            Action::StartGame(look) => {
                self.frontend.user_waypoint = None;
                // flow11: a new-game handoff must not inherit a prior cutscene's request/skip latch (s11-flow_glue).
                self.cs_started = None;
                self.cs_skip_down = false;
                self.intro_handoff = true; // s13-prologue
                self.intro_post_fade_delay = None; // s13-prologue
                // front15 (s15-prologue_flow): a new game's first story mission is tss01 (retail
                // saintsrow.lua registers it after tss_intro; marker mission_start_tss01, sr_chunk02),
                // not the idle lc01 dev default (an autostarted --mission stays).
                if sr1_newgame105::on() { self.newgame105_new_game(); } // newgame105 (USER #4): drop the old mission/follower + fresh state
                if !self.mission.active() && self.mission.name() == "lc01" {
                    self.mission = crate::mission::Mission::new(packs_dir.map(|p| p.to_path_buf()), "tss01", false);
                    log::info!("front15: new game -> mission tss01 armed (walk into mission_start_tss01)");
                }
                self.keys.clear(); // flow11 (s11-rev_flow P1): fresh input boundary at a screen transition
                self.lmb = false;
                self.rmb = false;
                self.combat_in = Default::default();
                self.set_capture(false);
                crate::creator::scene_leave(&mut self.renderer); // creator11
                self.entities.set_showcase(None);
                self.camera.fov_y_deg = FlyCamera::default().fov_y_deg; // creator6: creator used its own FOV
                if let Some(l) = look {
                    self.entities.set_player_look(&l);
                    self.saves.player_look = l.to_text(); // menu6: saved with the game
                }
                // creator7 (was coord7 church start): saintsrow.lua teleports the new player to
                // saintsrow_prologue_start after the creator (tss_intro cutscene first), objective: go to the church
                let (pos, yaw, pitch) = crate::creator::prologue_camera();
                self.camera.pos = pos;
                self.camera.yaw_deg = yaw;
                self.camera.pitch_deg = pitch;
                if !self.player.active {
                    self.player.toggle(&self.camera);
                }
                // cutscene9: a new game opens with the tss_intro cutscene (Space/Enter skips;
                // STILWATER_NO_INTRO=1 turns it off), then gameplay at saintsrow_prologue_start
                if std::env::var_os("STILWATER_NO_INTRO").is_none() {
                    self.cs_return_camera = Some((self.camera.pos, self.camera.yaw_deg, self.camera.pitch_deg, self.camera.fov_y_deg)); // cutscene10
                    self.cutscene = Some(crate::cutscene::Cutscene::new(self.cs_packs.clone(), "tss_intro"));
                } else {
                    // flow11 (s11-rev_flow P1): no intro -> nothing restores the clock from the creator's night;
                    // use the tss_intro end time (09:00, saintsrow_main) so gameplay matches the intro path.
                    self.look.hour = 9.0;
                    crate::look::set_time(&mut self.renderer, &self.look.tod, self.look.hour);
                    // s13-prologue: skip_intro_cutscene_do still executes the
                    // saintsrow_main teleport/control handoff.
                    let (eye, yaw, _) = crate::creator::prologue_camera();
                    self.player.place(eye - Vec3::Y * 1.8, yaw.to_radians());
                    self.intro_post_fade_delay = Some(9.0); self.hud33_intro = (0.0, 1, 120.0, None); // hud33
                    crate::load147::arm("new game"); // perf147 LODWAIT147 (#255)
                }
            }
            // menu6: load / save / quit to the main menu
            Action::OpenSaves => { let l = self.frontend.saves_for_menu(&self.saves); self.frontend.set_saves(l) } // gamesel56: per game
            Action::LoadGame(r) => { self.cine115_drop_cutscene("load game"); self.menu6_load(r) } // cine115 #13
            Action::SaveGame(slot) => self.menu6_save(slot),
            Action::ToMainMenu => {
                if self.drive.driving() {
                    self.drive.exit(&mut self.player); // coord7: leave the car first
                }
                if self.player.active {
                    self.player.toggle(&self.camera);
                }
                self.entities.set_showcase(None);
                self.cine115_drop_cutscene("quit to main menu"); // cine115 #13
                if crate::menu_movie::menu88_on() { self.menu_movie.reset("quit to main menu"); } // menu88: menu video restarts like the first boot
            }
            Action::Resume | Action::None => {}
            Action::Quit => return true,
        }
        false
    }

    /// ui178: the mouse belongs to an open store list.
    fn store_mouse178(&self) -> bool {
        crate::store_mouse178::on() && self.shops.menu_open() && !crate::shops::surgeon143::editing() && !self.frontend.open() && !self.console.open && self.sr2.is_none()
    }

    fn set_capture(&mut self, on: bool) {
        if qa_nofocus145() { self.captured = on; return; } // coord145: never lock the USER's mouse from a QA run
        if on {
            let ok = self
                .window
                .set_cursor_grab(CursorGrabMode::Locked)
                .or_else(|_| self.window.set_cursor_grab(CursorGrabMode::Confined))
                .is_ok();
            self.window.set_cursor_visible(!ok);
            self.captured = ok;
        } else {
            let _ = self.window.set_cursor_grab(CursorGrabMode::None);
            self.window.set_cursor_visible(true);
            self.captured = false;
        }
    }

    /// flow11: GPU memory (wgpu allocator report) once per second + a per-label breakdown at each flow stage
    /// change. On for --flow-test, or STILWATER_VRAM_LOG=1 in a live run (user OOM 18:07Z).
    fn vram_log(&mut self, dt: f32) {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let on = *ON.get_or_init(|| std::env::var_os("STILWATER_VRAM_LOG").is_some());
        if !on && self.flow.is_none() { return; }
        self.vram_t += dt;
        let stage = crate::flow_test::last_stage();
        let stage_changed = stage != self.vram_stage;
        if self.vram_t < 1.0 && !stage_changed { return; }
        self.vram_t = 0.0;
        let Some(r) = self.renderer.device.generate_allocator_report() else {
            if stage_changed { log::info!("flow11 vram: no allocator report on this backend"); self.vram_stage = stage; }
            return;
        };
        let cs = self.cutscene.as_ref().map(|c| if c.loading() { "loading" } else if c.finished() { "finished" } else { "playing" }).unwrap_or("none");
        log::info!("flow11 vram: stage {stage} screen {:?} cutscene {cs}: allocated {:.1} MB reserved {:.1} MB, {} allocations, {} blocks",
            self.frontend.screen, r.total_allocated_bytes as f64 / 1048576.0, r.total_reserved_bytes as f64 / 1048576.0, r.allocations.len(), r.blocks.len());
        if stage_changed {
            self.vram_stage = stage;
            let mut by: std::collections::HashMap<&str, (u64, u32)> = std::collections::HashMap::new();
            for a in &r.allocations {
                let e = by.entry(a.name.as_str()).or_insert((0, 0));
                e.0 += a.size;
                e.1 += 1;
            }
            let mut v: Vec<_> = by.into_iter().collect();
            v.sort_by(|a, b| b.1.0.cmp(&a.1.0));
            let top: Vec<String> = v.iter().take(12).map(|(n, (b, c))| format!("{n}={:.1}MBx{c}", *b as f64 / 1048576.0)).collect();
            log::info!("flow11 vram top labels at {stage}: {}", top.join(" | "));
        }
    }

    fn flow_input(&mut self, dt: f32) {
        let Some(flow) = self.flow.as_mut() else { return };
        let screen = self.frontend.screen;
        let intro = self.cutscene.as_ref();
        flow.booting = self.frontend.booting(); // front14
        let mut command = flow.tick(dt, screen, intro);
        if command.is_none() {
            // play16: the tss01 stage
            let view = self.mission.script().map(|s| s.view());
            let outcome = self.mission.outcome();
            let probe = crate::flow_test::MissionProbe {
                name: self.mission.name().to_owned(),
                active: self.mission.active(),
                cutscene: view.as_ref().and_then(|v| v.cutscene.as_ref().map(|c| c.name.clone())),
                markers: view.as_ref().map_or(0, |v| v.npc_markers.len()),
                objective: view
                    .as_ref()
                    .and_then(|v| v.help.as_ref().or(v.objective.as_ref()))
                    .and_then(|(k, _)| self.mission.string(k))
                    .unwrap_or_default(),
                success: outcome == Some(crate::mission::script::Outcome::Success),
                failure: match outcome {
                    Some(crate::mission::script::Outcome::Failure(f)) => Some(f),
                    _ => None,
                },
                completed: self.mission.completed(),
                health: self.combat.ctl.health.health.fraction(),
            };
            command = flow.tick_mission(dt, &probe);
        }
        if let Some(e) = flow.failed() {
            self.flow_failed = Some(e.to_owned());
        }
        let Some(command) = command else { return };
        match command {
            crate::flow_test::Command::Menu(k) => {
                let action = self.frontend.key(k);
                let packs = self.cs_packs.clone(); // cutscene10: borrow fix
                self.menu_action(action, packs.as_deref());
            }
            crate::flow_test::Command::TweakCreatorLook { hair, slider, value } => { // flow11
                if let Some(c) = self.frontend.creator.as_mut() {
                    let mut look = c.look().clone();
                    log::info!("flow-test creator look before tweak: preset={} hair={}", look.preset, look.hair);
                    look.hair = hair.into();
                    look.set(slider, value);
                    c.set_look(look);
                }
            }
            crate::flow_test::Command::CreatorStart => {
                let exit = if let Some(c) = self.frontend.creator.as_mut() {
                    let _ = c.act(crate::creator::CreatorAction::StartGame);
                    c.act(crate::creator::CreatorAction::StartGame)
                } else { crate::creator::CreatorExit::None };
                let packs = self.cs_packs.clone(); // cutscene10: borrow fix
                self.creator7_exit(exit, packs.as_deref());
            }
            crate::flow_test::Command::SeekIntro(t) => { // flow11
                if let Some(c) = self.cutscene.as_mut() { c.seek(t); }
            }
            crate::flow_test::Command::WarpToMission => { // play16
                if let Some((p, y)) = self.mission.marker() {
                    crate::mission::Mission::teleport(&mut self.player, &mut self.camera, p, y);
                    log::info!("flow-test tss01: warped to {p:?}");
                }
            }
            crate::flow_test::Command::MissionKill => { // play16
                let ppos = self.player.position();
                let target = self.mission.script().and_then(|s| {
                    s.view().npc_markers.into_iter().min_by(|a, b| (a.1 - ppos).length().total_cmp(&(b.1 - ppos).length()))
                });
                if let Some((name, pos)) = target
                    && let Some(a) = self.mission.actors.list.iter().find(|a| a.alive && a.name.eq_ignore_ascii_case(&name))
                {
                    log::info!("flow-test tss01: kill {name} at {pos:?} (id {})", a.id);
                    self.combat.extra_hits.push((a.id, true));
                }
            }
            crate::flow_test::Command::Fight { press, engage } => { // play17: human-input fight
                self.keys.remove(&KeyCode::KeyW);
                let me = self.player.position();
                let marked: Vec<String> = self.mission.script().map(|s| s.view().npc_markers.into_iter().map(|m| m.0).collect()).unwrap_or_default();
                let target = self
                    .mission
                    .actors
                    .list
                    .iter()
                    .filter(|a| a.alive && marked.iter().any(|n| n.eq_ignore_ascii_case(&a.name)))
                    .map(|a| (Vec3::new(a.pos.x - me.x, 0.0, a.pos.z - me.z), a))
                    .min_by(|a, b| a.0.length().total_cmp(&b.0.length()));
                if engage
                    && self.player.active
                    && let Some((d, a)) = target
                {
                    let yaw = (-d.x).atan2(-d.z).to_degrees();
                    self.camera.yaw_deg = yaw.rem_euclid(360.0);
                    self.player.set_facing(yaw.to_radians());
                    if d.length() > 1.1 {
                        self.keys.insert(KeyCode::KeyW);
                    } else if press {
                        self.combat.live_press();
                        log::info!("flow-test tss01 human: LMB on {} at {:.2} m hp {:.0} (swings {} landed {})", a.name, d.length(), self.combat.target_hp(a.id), self.combat.melee.swings, self.combat.melee.landed);
                    }
                }
            }
            crate::flow_test::Command::Load147 => { // perf147 #255 QA: the menu quickload path
                let packs = self.cs_packs.clone();
                self.menu_action(crate::frontend::Action::LoadGame(crate::frontend::SaveRef::Quick), packs.as_deref());
            }
            crate::flow_test::Command::SkipIntro => {
                // flow11: go through the real Space/Enter skip path so the end handling (time 09:00, camera, roll, mission) runs.
                self.flow_skip = true;
            }
        }
    }

    /// scene12 (s11-vram_oom): after a GPU device loss (e.g. out of VRAM) every buffer write/map
    /// panics or spins validation errors; leave cleanly with a message instead of a hard crash.
    fn gpu_lost_guard(&self) {
        if !self.renderer.device_lost() {
            return;
        }
        log::error!("GPU device lost (out of video memory?) - exiting cleanly");
        #[cfg(windows)]
        if self.flow.is_none() {
            #[link(name = "user32")]
            unsafe extern "system" {
                fn MessageBoxW(hwnd: *mut core::ffi::c_void, text: *const u16, caption: *const u16, kind: u32) -> i32;
            }
            let w = |t: &str| t.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
            let text = w("The graphics card ran out of memory or was reset (GPU device lost).\nStilwater has to close. Close other games/apps using the GPU and start again.\nDetails are in the log.");
            let cap = w("Stilwater");
            // SAFETY: valid NUL-terminated UTF-16 buffers that outlive the call; null owner window.
            unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), cap.as_ptr(), 0x10) };
        }
        crate::exit147(1);
    }

    fn toggle_console(&mut self) {
        self.keys.clear();
        self.lmb = false;
        self.rmb = false;
        self.combat_in = Default::default();
        self.console.open = !self.console.open;
        if self.console.open {
            self.console.restore_capture = self.captured;
            self.set_capture(false);
        } else {
            self.renderer.clear_overlay();
            self.set_capture(self.console.restore_capture);
        }
    }

    /// sr2play55: STILWATER_SR2_MAP=1 opens the SR2 map at start (as console 'map sr2').
    fn sr2_auto55(&mut self) {
        match crate::sr2_map::WalkMap::load(&mut self.renderer) {
            Ok(map) => {
                self.sr1_capture = self.captured;
                self.sr2 = Some(map);
                self.window.set_title("Stilwater | Saints Row 2");
                log::info!("sr2play55: SR2 map opened at start (STILWATER_SR2_MAP=1)");
            }
            Err(e) => log::error!("sr2play55: SR2 load failed: {e:#}"),
        }
    }

    /// wheel84: SR2 mouse motion (raw DeviceEvent::MouseMotion while captured, and QA 'mouse=' moves): the open weapon radial
    /// takes it (x Options sensitivity, wheel83), else the follow camera turns.
    fn sr2_button84(&mut self, button: MouseButton, pressed: bool) {
        if button == MouseButton::Left && pressed { self.capture84("LMB"); }
        crate::sr2_combat::mouse57(button, pressed); // sr2combat57
    }

    /// wheel84: grab the mouse for SR2 play. Under QA (STILWATER_QA_KEYS61 set) only the flag is set: same game logic as a real
    /// grab, but an agent job never locks the user's desktop cursor.
    fn capture84(&mut self, why: &str) {
        if self.captured { return; }
        if crate::sr2_wheel82::on84() && std::env::var("STILWATER_QA_KEYS61").is_ok() { self.captured = true; log::info!("wheel84: mouse captured (QA flag only) by {why}"); }
        else { self.set_capture(true); log::info!("wheel84: mouse capture by {why} -> {}", self.captured); }
    }

    fn sr2_mouse84(&mut self, dx: f64, dy: f64) {
        let Some(map) = self.sr2.as_mut() else { return };
        if { let s83 = if crate::sr2_wheel82::on83() { self.frontend.options.sensitivity.clamp(0.2, 5.0) } else { 1.0 }; crate::sr2_wheel82::mouse82(dx as f32 * s83, dy as f32 * s83) } { return; } // wheel83: x Options sensitivity // wheel82: mouse picks the radial slot, camera holds still
        let k = map.mouse_k(MOUSE_DEG_PER_PIXEL) * self.frontend.options.sensitivity; // sr2play55: follow-camera rate in walk mode
        map.camera.rotate(-dx as f32*k, -dy as f32*k * if self.frontend.options.invert_look { -1.0 } else { 1.0 }); // world70: Options Invert Look now works in SR2 too
    }

    /// sr2play55: SR2-mode key press (fly toggle, first person, creator). True = used.
    fn sr2_key55(&mut self, code: KeyCode) -> bool {
        self.sr2.as_mut().is_some_and(|m| m.key(code))
    }

    fn command(&mut self) {
        let line = std::mem::take(&mut self.console.input);
        match line.trim().to_ascii_lowercase().as_str() {
            "map sr2" if self.sr2.is_none() => {
                self.console.message = "Loading Saints Row 2...".into();
                self.dev_frame(0.);
                match crate::sr2_map::WalkMap::load(&mut self.renderer) {
                Ok(map) => {
                    self.sr1_capture = self.console.restore_capture;
                    self.sr2 = Some(map);
                    self.window.set_title("Stilwater | Saints Row 2");
                    self.console.restore_capture = true;
                    self.console.message.clear();
                    self.toggle_console();
                }
                Err(e) => self.console.message = format!("SR2 load failed: {e:#}"),
                }
            },
            "map sr1" if self.sr2.is_some() => {
                if let Some(map) = self.sr2.take() { self.renderer.lighting = map.previous_lighting; }
                self.window.set_title("Stilwater");
                self.console.restore_capture = self.sr1_capture;
                self.console.message.clear();
                self.toggle_console();
            }
            l if l.starts_with("mission ") && self.sr2.is_some() => { // sr2story55: SR2 mission script (e.g. mission tss01)
                if let Some(m) = self.sr2.as_mut() { m.start_mission55(l["mission ".len()..].trim()); }
                self.console.message.clear();
                self.toggle_console();
            }
            l if l.starts_with("cutscene ") && self.sr2.is_some() => { // sr2story55: SR2 cutscene by name (e.g. cutscene tssp01-01)
                if let Some(m) = self.sr2.as_mut() { m.play_cutscene(l["cutscene ".len()..].trim()); }
                self.console.message.clear();
                self.toggle_console();
            }
            l if (l == "cs" || l.starts_with("cs ")) && self.sr2.is_none() => { // coord129 devcs129 (#172 prep): play any cutscene
                match crate::devcs129::command(&l[2..], self.cs_packs.as_deref()) {
                    crate::devcs129::Action::Play(name, msg) => {
                        if self.cutscene.as_ref().is_none_or(|c| c.finished()) { self.cs_return_camera = Some((self.camera.pos, self.camera.yaw_deg, self.camera.pitch_deg, self.camera.fov_y_deg)); }
                        self.cutscene = Some(crate::cutscene::Cutscene::new(self.cs_packs.clone(), &name));
                        self.console.message = msg;
                        self.toggle_console();
                    }
                    crate::devcs129::Action::Stop => {
                        if let Some(c) = self.cutscene.as_mut().filter(|c| !c.finished()) { c.skip(); }
                        self.console.message = "Cutscene skipped".into();
                    }
                    crate::devcs129::Action::Msg(m) => self.console.message = m,
                }
            }
            "map sr2" | "map sr1" => self.console.message = "Map already active".into(),
            "help" | "" => self.console.message = "map sr2   |   map sr1   |   cs (cutscenes: cs list, cs 12, cs next)".into(), /* coord129 devcs129 */
            _ => self.console.message = format!("Unknown command: {line}"),
        }
    }

    fn dev_frame(&mut self, dt: f32) {
        let _p70 = crate::prof70::scope("ui.overlay"); // perfcpu70
        let mut quads = Vec::new();
        if self.console.open {
            let (width, _) = self.renderer.size();
            quads.push(sr_ui::UiQuad::solid(0., 0., width as f32, 104., [0.025, 0.02, 0.04, 0.96]));
            if let Some(font) = self.hud.hud.font_debug.as_ref().or(self.hud.hud.font_big.as_ref()) {
                for (y, line) in [(8., "Developer console    map sr2  |  map sr1  |  cs list / cs <n> / cs next".into()),
                                  (38., self.console.message.clone()), (68., format!("> {}_", self.console.input))] {
                    sr_ui::text(&mut quads, font, &line, 14., y, 20., [1.;4], sr_ui::Align::Left);
                }
            } else {
                self.window.set_title(&format!("Stilwater console | map sr2 / map sr1 | {} > {}", self.console.message,self.console.input));
            }
        }
        let hide71 = self.gamesel56_paused() && !self.frontend.hud_preview71() && std::env::var("STILWATER_PAUSEHUD71").map_or(true, |v| v.trim() != "0"); // settings71: no HUD / mission text over the pause menu (=0 old)
        if !self.console.open && let Some(map) = &self.sr2 && (!hide71 || map.creator.is_some()) && let Some(font) = self.hud.hud.font_debug.as_ref().or(self.hud.hud.font_big.as_ref()) { // sr2play55: SR2 creator panel
            let (w, h) = self.renderer.size();
            map.draw_ui(&mut quads, font, w as f32, h as f32);
        }
        if !self.console.open { self.gamesel56_ui(&mut quads, dt); } // gamesel56: SR2 pause menu, creator after the intro
        if let Some(font) = self.hud.hud.font_debug.as_ref().or(self.hud.hud.font_big.as_ref()) { let (w, h) = self.renderer.size(); crate::fps70::draw(&mut quads, font, w as f32, h as f32, self.frontend.options.gfx.fps_counter); } // settings70: F1 FPS overlay (SR2 mode)
        if !self.console.open { let (w, h) = self.renderer.size(); trainer184::quads(&self.hud.hud, w as f32, h as f32, &mut quads); } // trainer184
        let t70 = Instant::now(); // settings70
        let mut t70u = 0.0f32; // settings70: update ms
        self.renderer.set_overlay(&quads);
        drop(_p70); // perfcpu70
        let map_paused56 = self.gamesel56_paused(); // gamesel56
        let result = if let Some(map) = &mut self.sr2 {
            let _p70 = crate::prof70::scope("sr2.update"); // perfcpu70
            if !self.console.open && !(map_paused56) { map.update(&mut self.renderer, &self.keys, dt); crate::tweak70::sr2_tod70(map, &mut self.renderer, dt); } // gamesel56: pause freezes SR2 // settings70: + time of day rows
            t70u = t70.elapsed().as_secs_f32() * 1000.0; // settings70
            drop(_p70); let _p70 = crate::prof70::scope("look64"); // perfcpu70
            crate::sr2_grade90::note90(map, dt); // grade90: indoor state for the SR2 grade (creator / ward / interiors)
            crate::sr2look64::frame(&self.renderer); // sr2look64: retail SR2 tone mapping + HDR bloom per time of day
            // sr2play55: + the SR2 player body; offscreen (QA harness) frames + screenshots
            drop(_p70); let _p70 = crate::prof70::scope("render.instances"); // perfcpu70
            let inst = map.instances();
            drop(_p70); let _p70 = crate::prof70::scope("render.submit"); // perfcpu70
            if self.sr2qa55.offscreen() {
                let label = self.sr2qa55.capture_label();
                match label {
                    Some(l) => match self.renderer.render_to_image_with(&sr2_view64(map), map.meshes(), &inst) {
                        Ok((w, h, rgba, _)) => { crate::sr2_qa55::save(&l, w, h, rgba); Ok(None) }
                        Err(e) => Err(e),
                    },
                    None if crate::fps70::take_shot() => match self.renderer.render_to_image_with(&sr2_view64(map), map.meshes(), &inst) { // settings71: F12 also in QA (offscreen) runs
                        Ok((w, h, rgba, _)) => { crate::fps70::save_shot(w, h, rgba); Ok(None) }
                        Err(e) => Err(e),
                    },
                    None => self.renderer.render_offscreen_with(&sr2_view64(map), map.meshes(), &inst).map(|_| None),
                }
            } else if sr_render::qa_win95() && let Some(l) = self.sr2qa55.capture_label() { // flicker95: QA shot from the real swapchain
                match self.renderer.render_with_readback95(&sr2_view64(map), map.meshes(), &inst) {
                    Ok(Some((w, h, rgba, _))) => { crate::sr2_qa55::save(&l, w, h, rgba); Ok(None) }
                    Ok(None) => { log::warn!("flicker95: no swapchain frame for shot {l}"); Ok(None) }
                    Err(e) => Err(e),
                }
            } else if crate::fps70::take_shot() { // settings70: F12 screenshot (this frame is read back instead of presented) // fix177: render_export170, render_to_image works only in QA (offscreen) runs
                match self.renderer.render_export170(&sr2_view64(map), map.meshes(), &inst) {
                    Ok((w, h, rgba)) => { crate::fps70::save_shot(w, h, rgba); Ok(None) }
                    Err(e) => Err(e),
                }
            } else {
                self.renderer.render_with(&sr2_view64(map), map.meshes(), &inst)
            }
        } else {
            self.renderer.render(&self.camera.view(NEAR, FAR), self.world.meshes())
        };
        crate::fps70::note(t70u, t70.elapsed().as_secs_f32() * 1000.0 - t70u); // settings70
        if let Err(e) = result { log::error!("Developer view: {e}"); }
    }

    fn frame(&mut self, args: &Args) {
        crate::prof70::frame(); // perfcpu70: frame boundary (STILWATER_PROF70 summary)
        if !self.frontend.booting() && self.frontend.screen != crate::frontend::Screen::Legal { crate::keypost177::frame(&self.window); } // fix177 QA only (STILWATER_KEYPOST177_QA)
        self.fps70_frame(); // settings70: F1 FPS overlay cycle + frame timing
        self.mods175_frame(args); // mods175: swap a changed mod set in
        self.gpu_lost_guard(); // scene12 (s11-vram_oom)
        crate::gfx70::push(); // perfgpu70: tweak70 graphics rows -> renderer knobs
        crate::cutscene::lights::set_cs_hour105(self.look.hour); // tod105: cutscene light set follows the clock
        let now = Instant::now();
        // motion12: real frame time clamped to retail's [0, 1/15 s] (SixtyFPS semantics), paced to 60 FPS.
        let dt = crate::director::scale_dt(self.pace.begin()) * hoop171::look174_timescale(); // director70: slow-mo (1.0 when OFF) // look174: dunk / final basket slow-mo
        self.last_frame = now;
        if crate::director::on() { // director70
            crate::director::frame(self.pace.raw_dt);
            self.lmb = false; self.rmb = false;
            if let Some(h) = crate::director::take_hour_delta() { self.step_time(h); }
            if let Some(t) = crate::director::take_title() { self.window.set_title(&t); }
            if crate::director::take_repro() { let p = self.player.active.then(|| self.player.position()); crate::director::write_repro(p, self.look.hour, self.mission.name(), self.mission.active()); }
        }
        if self.sr2.is_none() && crate::replay170::enabled() { // dir170 (#309): replay recorder / editor (nothing runs until F9 / F7)
            if let Some(h) = crate::replay170::frame(self.pace.raw_dt, &self.camera, self.look.hour, &mut self.renderer) { self.look.hour = h; }
            if let Some(t) = crate::replay170::take_title() { self.window.set_title(&t); }
            if crate::replay170::editing() { self.lmb = false; self.rmb = false; }
        }
        if self.sr2.is_none() { self.dir144_frame(self.pace.raw_dt); } // dev144: director actions / weather / custom mission (returns at once when unused)
        self.trainer184_frame(self.pace.raw_dt); // trainer184 (returns at once when closed and all off)
        if self.sr2.is_none() { self.loadcard64_tick(); } // fix64: LOADCARD64 deferred SR2 start
        if self.sr2.is_none() && !self.console.open && self.sr2qa55.want_auto_start() { // sr2play55: STILWATER_SR2_MAP=1
            self.sr2_auto55();
        }
        if let Some(c) = crate::sr2fix57::qa_cmd57(dt) { if !self.console.open { self.toggle_console(); } self.console.input = c; self.command(); } // sr2fix57: QA console commands
        let _p70 = crate::prof70::scope("app.qa"); // perfcpu70
        if self.sr2.is_some() && let Some(map) = self.sr2.as_mut() && self.sr2qa55.frame(map, &mut self.keys, dt) { self.flow_done = true; } // sr2play55 QA route
        if self.sr2.is_some() && crate::sr2_wheel82::on84() {
            for (b, p) in crate::sr2_wheel82::take_qa_button84() { if !self.console.open && !self.gamesel56_paused() { self.sr2_button84(b, p); } } // wheel84: QA click = real click path
            if crate::sr2_wheel82::open82() && !self.captured && !self.console.open { self.capture84("weapon radial open"); } // wheel84: Q radial needs the mouse even if the player never clicked
        }
        for (dx, dy) in crate::sr2_wheel82::take_qa_mouse84() { if self.captured { self.sr2_mouse84(dx as f64, dy as f64); } else { log::info!("wheel84 qa: mouse {dx};{dy} dropped - window not captured (a real mouse would not reach the game either)"); } } // wheel84: QA mouse = real path

        drop(_p70); let _p70 = crate::prof70::scope("app.options"); // perfcpu70
        { let o = &self.frontend.options; crate::sr2_sfx61::app61(self.sr2.is_some(), o.sfx, o.ambience, o.voice, self.sr2.is_some() && self.gamesel56_paused()); crate::sr2_radio181::frame181(self.sr2.is_some(), self.gamesel56_paused(), o.music, o.radio_on_entry); /* radio181 */ } // sound61
        if self.sr2.is_some() && (crate::options::gfxmenu64_on() || crate::sr2_grade86::sr2_menu_live()) { self.apply_menu_options(); self.apply_gfx53(args); } // grade86: Graphics menu rows live in SR2 by default (=0 old: only with GFXMENU64) // gfxmenu64: Graphics menu live in SR2 mode too
        if self.console.open || self.sr2.is_some() {
            if self.sr2.is_some() && !self.console.open { self.sr2_pad180(dt); } // play180: pad in the SR2 pause menu
            if self.sr2.is_some() { crate::sfx::fe_music_off58("SR2 frame"); crate::sfx::sr2_mute69("SR2 frame"); } // audio69: + SR1 traffic/ambience muted in SR2 mode // sr2audio58: SR2 mode never runs sfx::frame -> fade the menu music
            drop(_p70); // perfcpu70
            self.dev_frame(dt);
            let _p70 = crate::prof70::scope("app.pace"); // perfcpu70
            self.pace.end();
            return;
        }
        self.perf15.begin(); // perf15
        if self.pad_frame(dt) { self.flow_done = true; } // pad27: pad input (menu Quit -> exit)

        // Place the camera once the scene bounds are known (fallback scene).
        if !self.placed && self.world.unprobed_count() == 0 && self.world.combined_bounds().is_some() {
            self.camera = FlyCamera { speed: self.camera.speed, ..default_camera(args, self.world.combined_bounds(), self.world.start_hint()) };
            self.placed = true;
            log::info!("camera placed at {:?}", self.camera.pos);
            crate::look::set_ground(&mut self.renderer, crate::look::hint_ground(self.world.start_hint()));
        }

        let k = |c: KeyCode| self.keys.contains(&c);
        let mut mv = Vec3::ZERO;
        if k(KeyCode::KeyW) || k(KeyCode::ArrowUp) {
            mv.z += 1.0;
        }
        if k(KeyCode::KeyS) || k(KeyCode::ArrowDown) {
            mv.z -= 1.0;
        }
        if k(KeyCode::KeyD) || k(KeyCode::ArrowRight) {
            mv.x += 1.0;
        }
        if k(KeyCode::KeyA) || k(KeyCode::ArrowLeft) {
            mv.x -= 1.0;
        }
        if k(KeyCode::Space) || k(KeyCode::KeyE) {
            mv.y += 1.0;
        }
        if k(KeyCode::ControlLeft) || k(KeyCode::ControlRight) || (k(KeyCode::KeyQ) && !self.player.active) { // wheel20: Q = weapon radial on foot, fly-down only in the free camera
            mv.y -= 1.0;
        }
        let mut speed = self.camera.speed;
        if k(KeyCode::ShiftLeft) || k(KeyCode::ShiftRight) {
            speed *= 5.0;
        }
        if k(KeyCode::AltLeft) || k(KeyCode::AltRight) {
            speed *= 0.2;
        }
        // hud107: scripted QA menu keys before 'menu' is read, like real key events (window_event runs before the frame)
        for k53 in crate::options::gfx53_qa_due(self.pace.raw_dt) { // gfx53 QA: scripted menu keys (STILWATER_GFX53_QA)
            use crate::frontend::MenuKey as M;
            let key = match k53.as_str() { "up" => Some(M::Up), "down" => Some(M::Down), "left" => Some(M::Left), "right" => Some(M::Right), "pl" => Some(M::PageLeft), "pr" => Some(M::PageRight), "ok" => Some(M::Accept), "back" => Some(M::Back), _ => None };
            if k53 == "esc" { self.frontend.pause(); }
            else if let Some(k) = key { let a = self.frontend.key(k); let packs = self.cs_packs.clone(); self.menu_action(a, packs.as_deref()); }
            log::info!("gfx53 QA key {k53}: screen {:?} gfx {:?}", self.frontend.screen, self.frontend.options.gfx);
        }
        // adopt1: menus open = the city keeps living but nothing is controlled
        let menu = self.frontend.open();
        self.qa_wall114(menu); // stab114: QA wall-clock limit + stalled cutscene clock (STILWATER_QAWALL114)
        if crate::saves::gamesel_on() { self.gamesel56_qa(self.pace.raw_dt); } // gamesel56 QA (STILWATER_GAMESEL56_QA)
        self.apply_gfx53(args); // gfx53: live Graphics-menu values (before any instance borrows)
        // pause28 (user s28 B): retail pause freezes the world (traffic, peds, physics, timers, anims, fx). sdt = simulation dt.
        // cine115 (#15): the retail mission complete / failed / UNLOCKED splash freezes the world and the player's controls
        // (the mission keeps ticking only to run the splash). STILWATER_COMPFREEZE115=0 = old (world runs behind it).
        let freeze115 = !menu && crate::mission::comp110::freeze115_on() && self.mission.end_screen_active();
        { static F: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false); if F.swap(freeze115, std::sync::atomic::Ordering::Relaxed) != freeze115 { log::info!("comp115: end splash freeze {} (player {:?}, traffic cars {})", if freeze115 { "ON" } else { "OFF" }, self.player.position(), self.traffic.director.cars.len()); } } // cine115
        let paused = (menu && self.frontend.in_game && self.frontend.screen != crate::frontend::Screen::Creator && pause28_on()) || freeze115 || crate::director::freeze() || crate::replay170::freeze(); // cine115 // director70: P pause / N step // dir170: replay editor
        WORLD_PAUSED.store(paused, std::sync::atomic::Ordering::Relaxed);
        let frozen171 = paused && !menu && crate::police::copfreeze171_on(); // main171 COPFREEZE171: world frozen by director P / replay editor (/ end splash) -> police frozen too
        let sdt = if paused { 0.0 } else { dt }; // pause28
        self.frontend.tick(dt);
        // s13-prologue: retail fade_in(1) + save tutorial(3 s) + delay(5).
        if let Some(t) = &mut self.intro_post_fade_delay {
            *t = (*t - sdt.max(0.0)).max(0.0); // pause28: sdt
        }
        // hud33 (user s33 item 8): retail saintsrow.lua after the intro: mission_help_table("tss01_go_church")
        // once (7 s), then thread saintsrow_church_reminder: delay(120), mission_help_table_nag
        // ("tss01_repeat_church") while tss01 is not done and no mission is active, next nag after
        // 120 + counter*60 s, at most 9 nags (counter > 9 returns).
        // play151 GPSTSS151 (#271): retail saintsrow.lua adds the church GPS (saintsrow_church_gps) + nags only until tss01; tss01_start
        // removes it and free roam has no story waypoint after (VERIFIED lua). The prologue state never ended here: church route forever.
        if self.intro_handoff && crate::gps64::flag("STILWATER_GPSTSS151") && self.saves.missions_done.iter().any(|d| d.eq_ignore_ascii_case("tss01")) {
            self.intro_handoff = false;
            log::info!("gpstss151: tss01 done -> prologue church waypoint / nags off");
        }
        if self.intro_handoff && self.intro_post_fade_delay.is_some_and(|t| t <= 0.0) {
            let dt33 = sdt.max(0.0);
            let st = &mut self.hud33_intro;
            if st.0 == 0.0 && st.3.is_none() {
                st.3 = Some(("tss01_go_church", crate::mission::hud::HELP_SECONDS33));
            }
            st.0 += dt33;
            if let Some(h) = &mut st.3 {
                h.1 -= dt33;
                if h.1 <= 0.0 { st.3 = None; }
            }
            if st.1 <= 9 && st.0 >= st.2 && !self.mission.active() {
                st.3 = Some(("tss01_repeat_church", crate::mission::hud::HELP_SECONDS33));
                st.1 += 1;
                st.2 = st.0 + 120.0 + st.1 as f32 * 60.0;
            }
        }
        self.apply_menu_options(); // s10-merge_menu: apply live display/minimap options.
        self.flow_input(dt); // s10-newgame_e2e
        self.vram_log(dt); // flow11
        self.menu6_backdrop(); // menu6: church camera at dusk behind the menus
        if menu && self.captured {
            self.set_capture(false); // menu6: the mouse drives the menus
        }
        { // ui178 STOREMOUSE178: free cursor while a store list is open, as before afterwards
            let open = self.store_mouse178();
            if open && self.store_cap178.is_none() {
                self.store_cap178 = Some(self.captured);
                if self.captured { self.set_capture(false); }
                (self.lmb, self.rmb) = (false, false);
            } else if !open && !self.shops.menu_open() && let Some(was) = self.store_cap178.take() {
                (self.lmb, self.rmb) = (false, false);
                if was && !menu { self.set_capture(true); }
            }
            let (w, h) = self.renderer.size();
            crate::shops::QA_WIN178.with(|c| c.set((w as f32, h as f32)));
        }
        let cinematic = self.cutscene9_active() || self.end112_busy() || freeze115; // cine115 #15: no control under the end splash; cutscene9: no player control during a cutscene; fin112: or the credits
        if self.perf15_live.frame(dt, menu || cinematic, &mut self.keys, &mut self.player, &mut self.camera) { self.flow_done = true; } // perf15
        let (melee_done, cap) = self.melee_live.frame(dt, menu || cinematic, &mut self.keys, &mut self.player, &mut self.camera, &mut self.combat, &self.peds); // melee16
        if melee_done { self.flow_done = true; }
        self.melee_cap = cap; // melee16
        let (traffic_done, tcap) = self.traffic_live.frame(dt, menu || cinematic, &mut self.keys, &mut self.player, &mut self.camera, &self.traffic); // traffic18
        if traffic_done { self.flow_done = true; }
        if tcap.is_some() { self.melee_cap = tcap; }
        if crate::qa_live::punch136() { crate::qa_live::fill136(&self.mission.actors.list, self.player.position(), self.combat.ctl.health.health.fraction(), dt); } // world136 #123 QA (ROUTE=punch136)
        let (qa_done, qcap) = self.qa_live.frame(dt, menu || cinematic, &mut self.keys, &mut self.player, &mut self.camera, &self.traffic, &self.peds); // qa19
        self.qa165(); // pers165 QA (env only)
        self.qa168(); // wheel168 QA (env only)
        if crate::qa_live::QA_ENTER138.swap(false, std::sync::atomic::Ordering::Relaxed) && self.player.active { crate::veh_enter::toggle_nearest53(&mut self.drive, &mut self.bikes, &mut self.helis, &self.player); } // mission126 #138 QA: F
        if crate::qa_live::QA_SPAWN62.swap(false, std::sync::atomic::Ordering::Relaxed) && self.player.active { let ok = self.drive.qa_spawn62(&mut self.player); log::info!("follow128 qa62: car spawned beside the player: {ok}"); } // follow128 #62 QA
        if let Some((spot, yaw)) = crate::qa_live::QA_CAR145.lock().ok().and_then(|mut q| q.take()) && self.player.active { self.drive.qa_spawn_enter145(&mut self.player, spot, yaw); } // aim126 #145 QA
        if let Some((at, yaw, kind)) = crate::qa_live::QA_OBJ132.lock().ok().and_then(|mut q| q.take()) { // crash132 QA (#174 ROUTE=crash132): the obstacle
            let g = self.player.physics().raycast_static(at + glam::Vec3::Y * 3.0, glam::Vec3::NEG_Y, 8.0).map_or(at, |h| h.point);
            if kind == 1 { let n = std::env::var("STILWATER_CRASH132_BIKE").unwrap_or_else(|_| "bike_standard01".into()); let i = self.bikes.spawn(n.trim(), g, yaw); log::info!("crash132 qa: parked bike {n} #{i} at {g:.1?} yaw {yaw:.2}"); }
            else { let ok = self.drive.qa_spawn_parked132(self.player.physics_mut(), g, yaw); log::info!("crash132 qa: parked car at {g:.1?} yaw {yaw:.2} ok {ok}"); }
        }
        if qa_done { self.flow_done = true; }
        if qcap.is_some() { self.melee_cap = qcap; }
        if let Some(l) = crate::tss139::frame139(dt, self.mission.active() && !(menu || cinematic), &self.mission.actors.list, &self.mission.actors.invuln125, |p| self.player.physics().raycast_static(p + glam::Vec3::Y * 0.8, glam::Vec3::NEG_Y, 3.0).map(|h| h.point.y)) { self.melee_cap = Some(l); } // tss139 QA (STILWATER_CAM139 only)
        if let Some(l) = self.qa_live.pause_frame(dt, &mut self.frontend, &self.traffic, &self.peds) { self.melee_cap = Some(l); } // pause29: STILWATER_QA_PAUSE
        if let Some(l) = gamesel56::loadcard64_cap() { self.melee_cap = Some(l); } // fix64: LOADCARD64 QA shot
        let (veh_done, vcap) = self.veh21_live.frame(dt, menu || cinematic, &mut self.keys, &mut self.player, &mut self.camera, &mut self.drive, &self.traffic); // veh21
        if veh_done { self.flow_done = true; }
        if vcap.is_some() { self.melee_cap = vcap; }
        let (cs_done, ccap, cskip) = self.cs_live.frame(dt, self.cutscene.as_mut()); // scene21: STILWATER_CS_LIVE
        if let Some(c) = self.cutscene.as_ref() { crate::cutscene::cine119::feet_log(c, |p| self.player.ground_at(p)); } // cine119 #50: STILWATER_CINE119_FEETLOG only
        if cs_done { self.flow_done = true; }
        if ccap.is_some() { self.melee_cap = ccap; }
        if cskip { self.flow_skip = true; }
        if crate::tss139::skip139(dt, self.cutscene9_active() && self.mission.active()) { self.flow_skip = true; self.mission.skip_cutscene(); } // tss139 QA (STILWATER_CAM139_SKIP only)
        self.cine115_qa(self.pace.raw_dt); // cine115 #13 QA repro (STILWATER_CSQUIT115_QA only; after melee_cap is reset)
        self.perf15.lap("pre"); // perf15
        if crate::sfx_live::frame(dt, menu || cinematic, &mut self.keys, &mut self.drive, &mut self.player, &self.camera) { self.flow_done = true; } // audio14: --audio-live
        crate::cam37_live::frame(dt, menu || cinematic, &mut self.drive, &mut self.player, &mut self.camera); // qa37
        let (v27_done, v27_cap) = crate::veh27_live::frame(dt, menu || cinematic, &mut self.keys, &mut self.drive, &mut self.player, &mut self.camera); // veh27
        if v27_done { self.flow_done = true; }
        if v27_cap.is_some() { self.melee_cap = v27_cap; }
        crate::gps64::qa_frame(dt, menu || cinematic, &mut self.frontend.user_waypoint, &mut self.keys, &mut self.drive, &mut self.player, &mut self.camera); // gps64: STILWATER_GPS64_QA autopilot
        let (d32_done, d32_cap) = crate::door32_live::frame(dt, menu || cinematic, &mut self.keys, &self.doors, &mut self.player, &mut self.camera); // door32
        if d32_done { self.flow_done = true; }
        if d32_cap.is_some() { self.melee_cap = d32_cap; }
        if crate::interiors::tour154_on() { let (d, c) = crate::interiors::tour154(dt, menu || cinematic, &mut self.keys, &mut self.player, &mut self.camera, &self.interiors.active, &self.world); if d { self.flow_done = true; } if c.is_some() { self.melee_cap = c; } } // int154 QA (STILWATER_INT154_TOUR only)
        let (v33_done, v33_cap) = crate::vdmg33_live::frame(dt, menu || cinematic, &mut self.keys, &mut self.drive, &mut self.player, &mut self.camera); // car33
        if v33_done { self.flow_done = true; }
        if v33_cap.is_some() { self.melee_cap = v33_cap; }
        let (p35_done, p35_cap) = crate::police35_live::frame(dt, menu || cinematic, &mut self.keys, &mut self.drive, &mut self.player, &mut self.camera, &self.traffic); // police35
        if p35_done { self.flow_done = true; }
        if p35_cap.is_some() { self.melee_cap = p35_cap; }
        let (c33_done, c33_cap) = crate::col33_live::frame(dt, menu || cinematic, &mut self.keys, &mut self.drive, &mut self.player, &mut self.camera, &self.traffic); // col33
        if c33_done { self.flow_done = true; }
        if c33_cap.is_some() { self.melee_cap = c33_cap; }
        crate::grab36::actors113(&[&self.mission.actors, &self.police.actors]); // grab113: mission / police actors are grabbable
        { let blocked = menu || cinematic || self.shops.menu_open() || self.death33.busy(); let g36 = self.grab36.frame(dt, blocked, &mut self.keys, self.rmb, &mut self.player, &mut self.peds, &mut self.combat); if g36.is_some() { self.melee_cap = g36; } if let Some(y) = crate::grab36::take_cam37() { self.camera.yaw_deg = y; self.camera.pitch_deg = -6.0; } } // sr2grab36: Left Ctrl grab / human shield; sr2grab37: harness camera
        if mv != Vec3::ZERO && !self.player.active && !menu && !cinematic { // cutscene10: no fly camera in a cutscene
            self.camera.translate_local(mv.normalize() * speed * dt);
        }
        if cinematic && self.captured {
            self.set_capture(false); // cutscene10 (s10-tss_livepath): the cutscene owns the screen
        }
        self.perf15.lap("input"); // perf15
        let keys178 = crate::mission::nat178::locked().then(|| std::mem::take(&mut self.keys)); // mis178 NAT178: the script holds the player (modal_begin)
        if !menu {
            if !cinematic { // play2: stand still in a store menu (s31: still step the player with no keys so the walk anim settles to idle)
                let no_keys = HashSet::new();
                let hoop_keys171 = hoop171::filter_keys(&self.keys); // hoop171: no jump / crouch in a game, no movement mid shot
                let keys = if self.shops.menu_open() || self.death33.busy() || bowl161_app::busy() || train176_app::busy() { &no_keys } else if let Some(k) = hoop_keys171.as_ref() { k } else { &self.keys }; // hoop171 // death33: no input while smoked; bowl161: standing at the lane
                let solid = self.solid_humans35(true); self.player.set_solid35(solid); // peds35: every human is solid
                self.shops.camera_begin143(&mut self.camera); // cam143: the follow camera keeps its own state under the store view
                if let Some(yaw) = self.shops.walk143(&self.player) {
                    // cam143: the player walks onto the store's navpoint (retail 0x82441868)
                    let mut c = self.camera;
                    c.yaw_deg = yaw;
                    let go: HashSet<KeyCode> = [KeyCode::KeyW, KeyCode::AltLeft].into_iter().collect();
                    self.player.frame(&go, dt, &mut c, &self.world, &mut self.renderer);
                } else {
                self.player.frame(keys, dt, &mut self.camera, &self.world, &mut self.renderer); // phys: walk mode
                }
            }
            if !cinematic { // cutscene10: no driving input during a cutscene
                crate::sr2_cars::hijack_frame44(dt, &mut self.traffic, &mut self.drive, &mut self.player, &mut self.camera); // sr2cars44: F next to a moving traffic car
                self.drive.frame(&self.keys, dt, &mut self.camera, &mut self.player, &mut self.entities, &mut self.renderer); // drive
                if crate::bike_traffic::on() && !self.drive.driving() { crate::bike_traffic::hijack_frame44(&mut self.bikes, &mut self.player, dt); } // biketraffic44: QA hijack of a moving traffic motorbike
                self.bikes.pad55 = self.drive.pad_steer35; // bike55: analog stick steer for motorbikes
                if !self.drive.driving() { self.bikes.frame(&self.keys, dt, &mut self.camera, &mut self.player, &mut self.renderer, Some(&self.traffic)); } // bike42
                if !self.drive.driving() && !self.bikes.riding() { self.helis.frame(&self.keys, dt, &mut self.camera, &mut self.player, &mut self.renderer); } // heli47
                if crate::heli::on() || crate::heli::police_on() { let w = &self.world; self.helis.water48(&|x, z| w.water_height_at(x, z)); } // heli48: water under the helis
                { let pp = self.player.position(); let pa = self.player.active; let hr = self.look.hour; self.helis.police_frame(&mut self.combat, pp, pa, hr, if frozen171 { 0.0 } else { dt }, &mut self.renderer, self.player.physics()); } // heli47: police heli at notoriety 3-4 // main171 COPFREEZE171: dt 0 while frozen
            }
            let fired = !self.combat.shots.is_empty(); // adopt7: police hear shots
            if crate::traffic::kill158t_on() { let dmg = self.combat.ctl.inventory.current().map(|s| s.state.weapon.damage_max_npc).filter(|d| *d > 0.0).unwrap_or(25.0); self.traffic.shots158(&self.combat.shots, dmg); } // car132 KILL158T132 (#158): bullets kill traffic / police car occupants in their seats
            self.police.take_hits(&mut self.combat, self.player.position()); // adopt7
            self.mission.store_open = self.shops.menu_open(); // mission21: is_store_interface_open
            if crate::mission::actors::car128_on() { let npc131 = self.mission.npc_seats131(); /* car131 NPC131 */ let inp = self.drive.car128_in(self.player.physics()); let doors = self.mission.actors.car128(&inp, &npc131, self.player.physics(), dt); drop(inp); for (id, d, f) in doors { self.drive.set_door45(id, d, f); } } // follow128 CAR128 (#62): party members get in / ride visible / get out
            self.mission.update(dt, &self.keys, &mut self.player, &mut self.camera, &mut self.combat, Some(&mut self.renderer)); // lc01
            crate::mission::actors::follow108_qa(&mut self.mission.actors, &mut self.player, &mut self.camera, dt); // follow108 QA repro (env STILWATER_FOLLOW108_QA only)
            crate::mission::actors::vault124_qa(&mut self.mission.actors, &mut self.player, &mut self.camera, dt); // gang124 VAULT124 QA (env STILWATER_VAULT124_QA only)
            if let Some(v) = self.mission.vehicle_types48() { self.traffic.request_types48(&v); } // mission48: load the mission's exact retail car types
            { let types = self.traffic.parked_types(); self.drive.offer_sr2_types43(&types); /* sr2cars43 */ let mut types48 = types.clone(); types48.extend(self.traffic.mission_types48()); /* mission48 */ self.mission.vehicles33_frame(&mut self.drive, self.player.physics_mut(), &types48, Some((&self.traffic.director.graph, &self.traffic.director.offroad))); } // mission33: live mission vehicles; mission37: + lane graph (ROAD37)
            if !self.mission.veh33.blocked178.is_empty() { for l in self.traffic.director.yield178(&self.mission.veh33.blocked178, dt, self.player.physics()) { log::info!("{l}"); } } // drive178 JAM178 (#316): ambient cars clear the lane of a jammed mission car
            if let Some(tp) = self.mission.take_exit34() && self.player.in_vehicle() { self.drive.exit(&mut self.player); if let Some((p, y)) = tp { crate::mission::Mission::teleport(&mut self.player, &mut self.camera, p, y); } log::info!("mission34: script took the player out of the car (teleport {tp:?})"); } // mission34
            if self.player.active && let Some(id) = self.mission.take_enter47(dt) { let ok = self.drive.enter_id47(&mut self.player, id); log::info!("sweep47: script seated the player in mission car {id:?}: {ok}"); } // sweep47 (mission47)
            if mission_bot33::on() { let (d, c) = self.mission_bot33(dt, cinematic); if d { self.flow_done = true; } if c.is_some() { self.melee_cap = c; } } // mission33
            if let Some(next) = self.mission.take_next() {
                // play16: tss01_success -> mission_start("tss01a"): the next story mission starts at once.
                log::info!("play16: mission {} complete -> starting {next}", self.mission.name());
                let autostart = !self.mission.next_waived(); // front22: waived (respect) missions start at their marker
                self.mission = crate::mission::Mission::new(self.cs_packs.clone(), &next, autostart);
            }
            if let Some(l) = self.act145_frame(sdt, cinematic) { self.melee_cap = Some(l); } // act145 (#254): activities
            if let Some(l) = self.bowl161_frame(sdt, cinematic) { self.melee_cap = Some(l); } // bowl161: bowling (after the player / camera update: owns the camera in a game)
            self.train176_station(sdt, cinematic); // fix176 TRAIN176: station prompt / menu / ride
            if let Some(l) = self.hoop171_frame(sdt, cinematic) { self.melee_cap = Some(l); } // hoop171: basketball (owns the camera in a game)
            self.mods175_play(sdt, cinematic); // mods175: missions + scripts of mods (default off)
            crate::gang178::set_mission178(self.mission.active()); // gang178
            if !menu { self.police.freeze_log171(paused, self.pace.raw_dt); } // main171 COPFREEZE171: log proof
            if !freeze115 && !frozen171 && let Some(penalty) = self.police.update(dt, &self.player, fired, &mut self.combat, Some(&mut self.renderer), Some(&mut self.traffic)) { // cine115 #15: police frozen under the end splash // coord34: police cars
                // adopt7: busted -> respawn (crib / loft, GUESSED: SR1 uses a police station) and pay
                if crate::death33::on() {
                    let _ = penalty;
                    self.death33.start_busted(); // death33: retail YOU'RE BUSTED!, 10% cash, nearest police station
                } else {
                self.combat.ctl.wallet.remove(penalty);
                self.shops.respawn_player(&mut self.player, &mut self.camera, &mut self.combat);
                }
            }
        }
        crate::police35_live::camera(&self.player, &self.drive, &mut self.camera); // police35: QA rear shots
        if let Some(k) = keys178 { self.keys = k; } // mis178
        self.perf15.lap("player+mission+police"); // perf15
        // adopt1: creator preview follows the look (one rebuild at a time)
        if let Some(c) = self.frontend.creator.as_mut().filter(|_| self.frontend.screen == crate::frontend::Screen::Creator) {
            if c.preview_dirty() && !self.entities.look_pending() {
                self.entities.set_player_look(c.look());
                c.mark_preview_uploaded();
            }
            // creator7: put the body on the ground once the collision there has streamed in
            if let Some((feet, facing)) = c.anchor {
                if let Some(g) = self.player.ground_at(feet).filter(|g| (g - feet.y).abs() > 0.02 && (g - feet.y).abs() < 4.0) {
                    let feet = Vec3::new(feet.x, g, feet.z);
                    c.anchor = Some((feet, facing));
                    self.entities.set_showcase(Some((feet, facing)));
                }
            }
            // creator6: page camera (face close-up / body) + rotate / zoom
            let (w, h) = self.renderer.size();
            if let Some((p, yaw, pitch, fov)) = c.camera(w as f32 / h.max(1) as f32, dt) {
                self.camera.pos = p;
                self.camera.yaw_deg = yaw;
                self.camera.pitch_deg = pitch;
                self.camera.fov_y_deg = fov;
            }
        }
        self.perf15.lap("creator"); // perf15
        // interior9: free-roam interiors near the player/camera + the mission's own variants
        {
            let focus = if self.player.active { self.player.position() } else { self.camera.pos };
            self.interiors.story = crate::interiors::Story154::new(&self.saves.missions_done, self.mission.active().then(|| self.mission.name())); // int154 (#287)
            if self.interiors.update(focus, self.mission.wanted_variants()) || self.interiors.first {
                self.interiors.first = false;
                self.world.set_variants(&self.interiors.active);
            }
        }
        self.perf15.lap("interiors"); // perf15
        if !menu {
            self.cutscene9_frame(dt); // cutscene9: real cutscenes (camera, actors, clock, skip)
            if let Some(cmd) = crate::devcs129::auto_due(dt) { if !self.console.open { self.toggle_console(); } self.console.input = cmd; self.command(); if self.console.open { log::info!("devcs129 auto: {}", self.console.message); self.toggle_console(); } } // coord129 QA only (env STILWATER_DEVCS129_AUTO)
            if let Some(tag) = self.cutscene.as_ref().filter(|c| !c.finished() && !c.loading()).and_then(|c| crate::devcs129::cs_cap(&c.name, c.t)) { let f = self.camera.forward(); log::info!("play130 cscam {tag}: pos ({:.2},{:.2},{:.2}) fwd ({:.3},{:.3},{:.3}) fov {:.1}", self.camera.pos.x, self.camera.pos.y, self.camera.pos.z, f.x, f.y, f.z, self.camera.fov_y_deg); if let Some(c) = self.cutscene.as_ref() { crate::devcs129::near131(c, self.camera.pos, f, &tag); /* play131b QA */ } if self.melee_cap.is_none() { self.melee_cap = Some(tag); } } // coord129 QA only // play130: + camera log
            self.end112_frame(dt); // fin112: tss_final01 + teleport + credits when the endgame opens
        } else if let Some(c) = self.cutscene.as_mut() {
            c.pause_audio(); // cutscene10: pause menu over a cutscene
        }
        self.phone114_frame(dt, menu); // fix117 PHONE117: retail story phone calls (phone114 module)
        // s11-lights (cutscene11): apply the current retail named-light set before world/entity rendering.
        self.renderer.lighting.local_lights = self.cutscene.as_ref()
            .filter(|c| !c.finished())
            .map_or([sr_render::PointLight::default(); sr_render::PointLight::MAX], |c| c.point_lights());
        // scene24: a cutscene light set's ambient grid (lc01_scene01 Dex room Level 65 / Character 80) replaces the
        // time-of-day ambient while its lights are on (GUESSED: mean of level+character, night scaling divided out
        // like the creator set); back to the TOD ambient after.
        {
            static CS_AMB: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            let on = self.cutscene.as_ref().filter(|c| !c.finished()).is_some_and(|c| c.apply_light_ambient(&mut self.renderer.lighting));
            if on {
                if !CS_AMB.swap(true, std::sync::atomic::Ordering::Relaxed) { log::info!("scene24: cutscene light-set ambient on"); }
            } else if CS_AMB.swap(false, std::sync::atomic::Ordering::Relaxed) {
                crate::look::set_time(&mut self.renderer, &self.look.tod, self.look.hour);
            }
        }
        // front14: retail creator omni lights (custom_start_lightsets Midnight) while the creator is open.
        if let Some((feet, facing)) = self.frontend.creator.as_ref().filter(|_| self.frontend.screen == crate::frontend::Screen::Creator).and_then(|c| c.anchor) {
            self.renderer.lighting.local_lights = crate::creator::creator_lights(feet, facing);
        }
        // night38: retail street lamps (chunk level lights) when no cutscene / creator light set owns the array.
        {
            let owned = self.cutscene.as_ref().is_some_and(|c| !c.finished())
                || (self.frontend.screen == crate::frontend::Screen::Creator && self.frontend.creator.as_ref().is_some_and(|c| c.anchor.is_some()));
            if !owned { crate::night169::set_view(self.camera.forward()); } // night169
            if !owned { crate::sr1qa75::frame(self.traffic.director.cars.iter().filter(|c| self.traffic.enabled && !c.is_wreck()).map(|c| (glam::Mat4::from_rotation_translation(c.sim.rotation, c.sim.position), &c.model)).chain(self.drive.lit_car75(self.player.physics())), self.camera.pos, self.look.hour); } // sr1qa75: HEAD75
            crate::night38::apply(&self.world, self.camera.pos, self.look.hour, &mut self.renderer.lighting, owned);
            if !owned { self.shops.apply_lights143(dt, &mut self.renderer.lighting); } // cam143: the store's own light set on the player
            if !owned { crate::bldmod::lights160(&mut self.renderer.lighting, self.camera.pos, self.look.hour); } // int160 BOWL160: custom building interior lights
            if !owned { self.look174_lights(); } // look174: Projects court floodlights at dusk / night
            if !owned && crate::heli::police_on() { self.helis.apply_light47(&mut self.renderer.lighting, self.camera.pos); } // heli48: police searchlight lights the ground
        }

        self.perf15.lap("cutscene"); // perf15
        self.renderer.lighting.time += sdt; // pause28: shader time frozen
        // coord123 CREATOR123 (#110 USER s123 shot 01: 'buildings in the background load in too slowly the first time the player
        // creator opens'): the creator is a static menu scene - while streamed chunks wait for their GPU upload, spend 16 ms a frame
        // on them (was the gameplay 4 ms, 3-4x slower fill-in). STILWATER_CREATOR123=0 = old.
        let creator123 = self.frontend.screen == crate::frontend::Screen::Creator && self.world.uploads_waiting123() && creator123_on();
        crate::load147::creator_screen(self.frontend.screen == crate::frontend::Screen::Creator); // perf147 LODWAIT147
        let hold147 = crate::load147::holding(); // perf147 LODWAIT147: black hold -> big upload budget
        // coord148 PRELOAD148 (#255 USER s148: 'creator screen black 5-8 s'): while the fullscreen menu movie hides the 3D world,
        // stream the city around the fixed creator spot instead of the hidden menu camera, so New Game opens the creator on
        // detailed buildings. STILWATER_PRELOAD148=0 = old (stream at the menu camera).
        let hidden148 = crate::load147::preload148_on() && (self.frontend.world_hidden148() || (self.movie148 && self.frontend.wants_menu_movie()));
        let stream148 = if hidden148 { crate::creator::creation_spot().0 } else { self.camera.pos };
        let stream148 = crate::replay170::stream_pos().unwrap_or(stream148); // dir170: the world streams around the replay camera
        self.world.update(stream148, &mut self.renderer, Duration::from_millis(if creator123 || hold147 || hidden148 { 16 } else { 4 })); // perf15: 8 -> 4 ms (textures now spread over frames)
        self.lw147 = crate::load147::frame(self.world.settled_here147(self.camera.pos)); // perf147 LODWAIT147
        self.perf15.lap("world"); // perf15
        // adopt7: ambient traffic (lane graphs follow the streamed chunks)
        if menu {
            self.traffic.poll_roads();
        }
        if !menu && !freeze115 { // cine115 #15: traffic frozen under the end splash
            let mut tq146 = Instant::now(); // cpu146 diag
            self.traffic.sync_lanes(&self.world);
            crate::perf15::lap146("t.lanes", &mut tq146); // cpu146 diag
            if self.traffic.enabled {
                self.traffic.director.obstacles = self.peds.check_view().into_iter().map(|v| v.1).collect(); // traffic16: brake for peds
                if crate::peds::traf173_on() { let a = self.peds.walk_ahead173(); self.traffic.director.obstacles.extend(a); } // play173 TRAF173 (#214): where walkers will be
                // coord123 CARPED123 (#97 USER s122 'cars drive through the followers'): traffic braked only for ambient peds - mission
                // actors (Troy / Julius, gang members, cops on foot) were invisible to it. Now living, on-foot actors count too.
                if carped123_on() {
                    let extra: Vec<glam::Vec3> = self.mission.actors.list.iter().chain(self.police.actors.list.iter()).filter(|a| a.alive && !a.in_car && a.seat40.is_none()).map(|a| a.pos).collect();
                    self.traffic.director.obstacles.extend(extra);
                }
                // traffic16: the render camera, so cars never appear / vanish in view.
                let (w, h) = self.renderer.size();
                let vfov = (self.camera.fov_y_deg * 0.5).to_radians();
                let hfov = (vfov.tan() * w as f32 / h.max(1) as f32).atan();
                self.traffic.director.view = Some(stilwater_traffic2::TrafficView { position: self.camera.pos, forward: self.camera.forward(), horizontal_half_fov: hfov, vertical_half_fov: vfov });
            }
            self.traffic.director.player_vel124 = if self.player.active && !self.player.in_vehicle() && !self.bikes.riding() && !self.drive.driving() { self.player.velocity() } else { glam::Vec3::ZERO }; // traffic124 CARSEE124
            let focus = if self.player.active { self.player.position() } else { self.camera.pos };
            self.traffic.director.solid_boxes = self.player.physics().vehicle_boxes(); // veh21: AI cars never drive into the player's / parked cars
            self.traffic.director.solid_boxes.extend(crate::train176::solid(focus)); // fix176: + the El train on level crossings
            crate::perf15::lap146("t.view", &mut tq146); // cpu146 diag
            if crate::bike_traffic::on() { crate::bike_traffic::frame(&mut self.bikes, &mut self.traffic, focus, dt, self.player.physics()); } // biketraffic43
            crate::bike_traffic::receive45(&mut self.renderer); // biketraffic45: victim rider body upload
            self.bikes.step_world(dt, focus, self.player.physics(), Some(&self.traffic)); // bike44: world bikes keep moving while the player is in a car / fly cam
            crate::perf15::lap146("t.bikes", &mut tq146); // cpu146 diag
            self.traffic.update(dt, focus, self.look.hour, self.player.physics(), &mut self.renderer);
            crate::perf15::lap146("t.update", &mut tq146); // cpu146 diag
            let mut prop_boxes = if crate::props_dyn::enabled() { self.props27.obstacle_boxes(focus) } else { Vec::new() }; // world27: knockable props are obstacle boxes too
            if crate::bike::crash132_on() { prop_boxes.extend(self.bikes.boxes132(focus, self.drive.driving())); } else { // crash132 CRASH132 (#174): retail bike mass + lying bikes
            prop_boxes.extend(self.bikes.boxes125(focus).into_iter().map(|(id, center, rotation, half, velocity)| sr_physics::ObstacleBox { id: 0xB000_0000 | (id as u32 & 0x0FFF_FFFF), center, rotation, half, velocity, mass: 250.0 })); // car125 BIKEBOX125 (#121): bikes solid for the on-foot player (mass GUESSED)
            }
            let hits38 = self.player.physics_mut().take_obstacle_hits(); // drive38
            self.props27.apply_hits(&hits38); // drive38: lamp post damage / dislodge before the pushes
            if crate::props_dyn::enabled() { let br = self.props27.breakables(focus); self.player.physics_mut().set_obstacle_breakables(&br); } // drive38: lamp posts are walls until a hit breaks them loose
            if crate::bugrep176::qa_due() { self.bug_report176(); } // fix176 QA only
            crate::train176::frame(dt, focus, self.packs_dir143.as_deref(), &mut self.player, &mut self.traffic, &mut self.renderer); // fix176 TRAIN176 (#252)
            prop_boxes.extend(crate::train176::boxes(focus)); // fix176
            crate::mission::mover185::frame(dt, focus, &mut self.player, &mut self.traffic, &mut self.renderer); // mover185: scripted moving objects
            { let feet = (self.player.active && !self.player.in_vehicle()).then(|| self.player.position()); let cars = self.player.physics().vehicle_boxes(); prop_boxes.extend(crate::mission::mover185::boxes(focus, feet, &cars)); } // mover185
            crate::perf15::lap146("t.props", &mut tq146); // cpu146 diag
            let prop_pushes = self.traffic.sync_colliders(self.player.physics_mut(), focus, &prop_boxes); // veh21: traffic cars are solid (player, peds, bullets, player's car)
            // crash132 CRASH132 (#174): pushes the player's car gave bike boxes -> the bikes (knocked over / slide); the rest are props.
            let prop_pushes: Vec<(u32, glam::Vec3)> = if crate::bike::crash132_on() {
                let (bk, pr): (Vec<(u32, glam::Vec3)>, Vec<(u32, glam::Vec3)>) = prop_pushes.into_iter().partition(|(id, _)| (id & 0xF000_0000) == 0xB000_0000);
                for (id, dv) in &bk { crate::bike_traffic::knock132(&mut self.bikes, id & 0x0FFF_FFFF, *dv); }
                self.bikes.step132(dt, self.player.physics());
                for (id, _) in &bk { if let Some(v) = self.bikes.box_vel132(id & 0x0FFF_FFFF) { self.player.physics_mut().set_obstacle_velocity132(*id, v); } } // the box already set this frame had the old velocity
                pr
            } else { prop_pushes };
            crate::perf15::lap146("t.coll", &mut tq146); // cpu146 diag
            crate::traffic::player_frame124(&mut self.traffic, &mut self.player, &mut self.bikes, &self.entities, &mut self.combat, dt, self.camera.forward(), &mut self.mission.actors); // traffic124 CARHIT124 (#116): cars knock / push the player on foot
            if crate::traffic::caract124_on() && (!self.mission.actors.list.is_empty() || !self.police.actors.list.is_empty()) { let cars = self.traffic.car_boxes124(focus, self.player.physics()); let mut h137 = self.mission.actors.car_hits124(&cars); h137.extend(self.police.actors.car_hits124(&cars)); crate::mission::actors::car128::carhit137(&self.drive, self.player.physics_mut(), &h137); } // car137 CARHIT137 (#187): + the car side // traffic124 CARACT124 (#97): cars push / knock mission actors + foot cops
            self.props27.apply_pushes(&prop_pushes); // world27: the player's car knocked these
            let view = self.traffic.director.view.map(|v| (v.position, v.forward, v.horizontal_half_fov, v.vertical_half_fov)); // crowd22
            crate::perf15::lap146("t.p124", &mut tq146); // cpu146 diag
            self.parked.update(dt, focus, self.look.hour, view, &mut self.drive, &self.traffic, self.player.physics_mut()); // crowd22: parked cars
            crate::perf15::lap146("t.parked", &mut tq146); // cpu146 diag
        }
        self.perf15.lap("traffic"); // perf15
        // doors25: world doors swing when the player / peds / cars push into them
        {
            let focus = if self.player.active { self.player.position() } else { self.camera.pos };
            let mut pushers: Vec<crate::doors::Pusher> = Vec::new();
            if self.doors.any_near(focus, 60.0) {
                use crate::doors::Pusher;
                let car = |pushers: &mut Vec<Pusher>, p: Vec3, f: Vec3| {
                    let f = Vec3::new(f.x, 0.0, f.z).normalize_or_zero();
                    for k in [-1.6f32, 0.0, 1.6] { pushers.push(Pusher { pos: p + f * k, radius: 1.05 }); }
                };
                if let Some((p, _, hdg)) = self.drive.car_pose(self.player.physics()) {
                    let h = hdg.to_radians();
                    car(&mut pushers, p, Vec3::new(h.sin(), 0.0, h.cos()));
                } else if self.player.active && !crate::doors::door115_on() { // door115: the player opens doors with the action key
                    pushers.push(Pusher { pos: self.player.position(), radius: 0.45 });
                }
                for (p, f) in self.traffic.positions() {
                    if p.distance_squared(focus) < 80.0 * 80.0 { car(&mut pushers, p, f); }
                }
                for i in self.peds.instances() {
                    let p = i.transform.w_axis.truncate();
                    if p.distance_squared(focus) < 60.0 * 60.0 { pushers.push(Pusher { pos: p, radius: 0.4 }); }
                }
                for p in self.alley163.door_pushers166() { pushers.push(Pusher { pos: p, radius: 0.4 }); } // alley166 #296: bowling crowd runners push the entrance doors
            }
            let on_foot115 = self.player.active && !self.player.in_vehicle(); // door115
            self.doors.player115(sdt, on_foot115.then(|| self.player.position()));
            self.doors.update(sdt, focus, &mut self.renderer, &pushers); // pause28: sdt
            let pl115 = on_foot115.then(|| (self.player.position(), self.camera.forward()));
            self.door_prompt115 = self.doors.frame115(self.player.physics_mut(), pl115); // door115
            if crate::doors::QA_PRESS115.swap(false, std::sync::atomic::Ordering::Relaxed) && self.door_prompt115.is_some() { let p = self.player.position(); if self.doors.open115(p) { self.door_prompt115 = None; } } // door115 QA
        }
        // world27: knockable street props (traffic cars / the walking player shove them, awake ones tumble)
        if crate::props_dyn::enabled() {
            let focus = if self.player.active { self.player.position() } else { self.camera.pos };
            let mut shovers = self.traffic.shover_boxes(focus, 60.0);
            if self.player.active && !self.player.in_vehicle() {
                shovers.push(crate::props_dyn::Shover { center: self.player.position() + Vec3::Y * 0.9, rotation: glam::Quat::IDENTITY, half: Vec3::new(0.5, 0.9, 0.5), velocity: self.player.velocity(), strong: false });
            }
            self.props27.update(sdt, focus, &mut self.renderer, self.player.physics(), &shovers);
            self.bld160.update(&mut self.renderer); // bldmod (USER s160)
            for (b, n, k) in std::mem::take(&mut self.props27.water_out147) { self.combat.fx.hydrant_water147(b, n, k); } // world147 HYDRANT147 (#260)
        }
        self.entities.update(sdt, &self.player, &mut self.renderer); // pause28: sdt
        self.perf15.lap("entities"); // perf15
        self.peds.set_cars(self.traffic.positions()); // npc19: peds react to / wait for cars
        crate::sfx::set_traffic(self.traffic.director.cars.iter().filter(|_| self.traffic.enabled).map(|c| (c.id, crate::gang178::base178(&c.resource).to_owned() /* gang178 */, c.sim.position, c.sim.velocity, c.sim.rpm, if c.waiting { 0.0 } else if c.panic_t > 6.0 { 9.0 } else { c.blocked_time }))); // audio20: AI car engine loops
        // peds: collision under the free camera too, then the crowd
        self.player.plan_at(self.camera.pos, self.world.collision_boxes());
        self.perf15.lap("plan_at"); // perf15
        let sus = !self.scene22_ambient().0; // scene22: retail spawning_peds(false) / remove_all -> no ambient peds
        if sus != self.peds.suspended {
            log::info!("scene22: ambient peds {} (peds {}, cutscene {:?}, mission {})", if sus { "OFF" } else { "ON" }, self.peds.count(), self.cutscene.as_ref().filter(|c| !c.finished()).map(|c| c.name.clone()), self.mission.name());
        }
        self.peds.suspended = sus;
        if !paused { self.menu_life.update_peds(dt, &self.player, &self.camera, &self.world, &mut self.peds, &mut self.renderer); } // s10-merge_menu; pause28: peds frozen
        if !paused && self.player.active && !self.player.in_vehicle() { let mut others = self.solid_humans35(false); others.extend(self.peds.homie_feet35()); crate::peds::metric35(self.player.position(), &self.peds.alive_feet35(), &others, self.player.solid35_hits, dt); } // peds35 QA metric
        if !paused { self.traffic.update_drivers(self.peds.driver_presets(), if self.player.active { self.player.position() } else { self.camera.pos }, dt, Some(self.player.physics())); } // car138 SOLID138 // pause28 // traffic23: drivers in AI cars
        if !paused { self.traffic.update_cop_drivers34(self.police.actors.gpu_char(crate::police::OFFICER), if self.player.active { self.player.position() } else { self.camera.pos }, dt); } // coord34: officer driving the police car
        if !paused { self.traffic.update_gang_drivers178(&self.police.actors, if self.player.active { self.player.position() } else { self.camera.pos }, dt); } // gang178: people in the gang cars
        self.perf15.lap("peds"); // perf15
        // combat: aim/fire/reload, body pose, effects (after the body and peds moved)
        let no_fire = menu || self.shops.menu_open() || cinematic || self.death33.busy() || bowl161_app::busy() || train176_app::busy() || hoop171::playing(); // hoop171 // bowl162: no shots / weapon wheel (Q = aim) while bowling // death33 // adopt1 + play2: no shots in menus; cutscene10: nor in cutscenes
        if no_fire { self.combat_in = Default::default(); } // s31: no queued punches/kicks/reloads while in a store or menu
        let aim121 = if crate::gunwhip121::on() { crate::gunwhip121::aim_held(&self.keys) } else { self.rmb }; // play121 GUNWHIP121: RMB = gun melee, aim = Z (options.txt key_aim)
        let mut combat_input = self.combat_in.take(aim121 && !no_fire, self.lmb && !no_fire);
        if crate::grab36::QA_FIRE54.swap(false, std::sync::atomic::Ordering::Relaxed) && !no_fire { combat_input.fire_pressed = true; combat_input.fire_held = true; } // c54: hs38 harness click
        crate::grab36::filter_input(&mut combat_input, self.combat.ctl.inventory.current().is_some()); // sr2grab36: RMB = execute, aim up with a gun
        self.combat.wheel.held = self.keys.contains(&KeyCode::KeyQ) && !no_fire && self.player.active && (!self.player.in_vehicle() || crate::combat::wheel126_on()); // wheel20: hold Q = weapon radial (mission126 WHEEL126: also in vehicles)
        self.combat.block_held = (self.keys.contains(&KeyCode::KeyG) || (crate::gunwhip121::on() && self.rmb && self.lmb)) && !no_fire; // melee17: G = block (also LMB+RMB held); play121: LMB+RMB here (aim is Z)
        { // homie30: recruit (Y / pad D-pad up: tap = recruit, hold 2 s = dismiss), revive (E near a downed homie)
            let on_foot = (self.player.active && !no_fire).then(|| self.player.position());
            if crate::recruit167::on() { crate::recruit167::press(&mut self.mission, &mut self.peds, self.keys.contains(&KeyCode::KeyY), on_foot); } // recruit167 (#305): whistle + retail group recruit
            self.peds.homies30_input(self.keys.contains(&KeyCode::KeyY), self.keys.contains(&KeyCode::KeyE), on_foot, sdt);
            if !crate::recruit167::on() { self.mission.recruit_key44(self.keys.contains(&KeyCode::KeyY), on_foot); } // mission44: recruit mission NPCs (vk01 hos)
        }
        if crate::heli::on() || crate::heli::police_on() { self.combat.extra_cards.retain(|c| !c.texture.as_deref().is_some_and(|t| t.starts_with("heli47"))); self.combat.extra_cards.extend(self.helis.cards47()); } // heli47: rotor blur discs (particle pass)
        { self.combat.extra_cards.retain(|c| c.texture.as_deref() != Some(crate::doors::TEX_HAND141) && c.texture.as_deref() != Some(crate::doors::TEX_KICK141)); if !menu && !cinematic { self.combat.extra_cards.extend(self.doors.icons141(self.camera.pos)); } } // play141 #200c DOORICON141: door hand icons (particle pass)
        if !menu { let w = &self.world; crate::player55::frame(sdt, &mut self.player, &mut self.combat, &mut self.renderer, &|x, z| w.water_height_at(x, z)); } // player55: fall damage + water fx
        let real143 = self.shops.preview_begin143(&mut self.combat); // cam143: gun store: the selected gun in the hand, other stores: empty hands
        self.combat.update(sdt, combat_input, &mut self.player, &mut self.camera, &mut self.entities, &mut self.peds, &mut self.renderer);
        if let Some(inv) = real143 { self.combat.ctl.inventory = inv; } // cam143
        self.trainer184_apply(); // trainer184: shots, cash and notoriety of this frame
        crate::grab36::note_combat54(&self.combat, sdt); // c54: SR2 HS fire / reload layer state
        crate::grab36::player_pose38(&self.player, &mut self.entities); // sr2grab38: holder plays the SR2 GML1_HS_*_A clip
        if crate::grab36::hsfix54() && (crate::grab36::held_id().is_some() || crate::grab36::tail141()) { self.combat.rehand54(&self.entities); } // c54: gun follows the hostage-hold hand; play141: + whiff / tail clips
        self.bikes.player_pose53(&mut self.entities, &mut self.ragdolls, &mut self.player, sdt); // bike45: the player character rides the motorbike (SR2 rider clips on the SR1 rig); bike53: + crash ragdoll / get-up
        crate::sr2_cars::player_pose45(&mut self.entities); // sr2cars45: car-jack pull clip (SR2 AUTO_EntrL_Extct_Pull on the SR1 rig)
        self.bowl162_pose(); // bowl162: bowling body clips + ball in the hand (after every other player pose override)
        if !cinematic { self.combat.phone188_pose(sdt, &self.player, &mut self.entities); } // phone188
        self.hoop171_pose(); // hoop171: basketball moves + arms on the ball (after every other player pose override)
        self.helis.player_pose47(&mut self.entities); // heli47: retail pilot enter / seated / exit clips
        self.combat.gun165_diag(&self.entities, sdt); // gun165 (#294): weapon vs final drawn hand, STILWATER_GUN165_LOG=1 only
        if !menu { let me = if self.player.active { self.player.position() } else { self.camera.pos }; self.ragdolls.test_hook(&mut self.peds, me, dt); let car140 = self.drive.driving_id().and_then(|id| self.player.physics().vehicle(id).map(|v| (v.sim.position, v.sim.rotation, v.sim.velocity, v.sim.angular_velocity, v.chassis.center, v.chassis.half))); self.ragdolls.ground141 = self.drive.driving_id().and_then(|id| self.player.physics().vehicle(id)).map(|v| v.sim.wheels.iter().map(|w| w.mount.y - w.radius).fold(f32::MAX, f32::min)).filter(|g| *g < 10.0); /* car141 CARBODY141 */ self.ragdolls.car140(car140); self.ragdolls.traffic141(&self.traffic.director.cars); /* car141 CARBODY141: NPC traffic cars near ragdolls */ if let Some(p150) = crate::qa_live::QA_PED150.lock().ok().and_then(|q| *q) { let _ = self.peds.qa_place138(p150); } if let Some((p150, d150)) = crate::qa_live::QA_ROOF150.lock().ok().and_then(|mut q| q.take()) { if let Some(id) = self.peds.qa_place138(p150) { let r = self.peds.hit(id, crate::ped_react::PedHit { from: p150 - d150, dir: d150, damage: 50.0, kind: crate::ped_react::PedHitKind::Punch, knockdown: true, killed: true }); log::info!("life150 qa: ped {id} killed at {p150:.2?} {r:?}"); } } /* life150 QA */ let drv147 = self.drive.driving_id(); self.ragdolls.diag150(self.player.physics(), drv147, dt); self.ragdolls.cars147(self.player.physics(), drv147); self.ragdolls.test147(&mut self.peds, self.player.physics(), me, drv147, dt); self.ragdolls.test152(&mut self.peds, self.player.physics(), me, dt); /* npc152 QA (#223), env only */ /* world147: STILWATER_RAGTEST147 QA only */ /* world147 RAGCARS147 (#247): parked / mission / police cars + wrecks near ragdolls */ /* car140 CARBODY140 (#201a): the player's car in the ragdoll world */ self.ragdolls.frame(&mut self.peds, self.player.physics_mut(), dt); }
        { use sr_gameplay::Faction as F; for (i, f) in [(1usize, F::LosCarnales), (2, F::ViceKings), (3, F::Rollers)] { crate::peds::GANG_LEVELS123[i].store(self.combat.ctl.notoriety.get_level(f), std::sync::atomic::Ordering::Relaxed); } } // coord123 AGGRO123
        if !menu { let phys = self.player.physics_mut(); self.mission.actors.rag123(&mut self.ragdolls, phys, sdt); self.police.actors.rag123(&mut self.ragdolls, phys, sdt); } // deathrag123 (#113): mission / police actor death ragdolls // rag23: knocked-down peds -> physics ragdoll; rag24: STILWATER_RAGTEST car-hit test hook
        if !menu { let in_mission = self.mission.active(); self.death33.frame(sdt, &mut self.player, &mut self.camera, &mut self.combat, &mut self.entities, &mut self.ragdolls, &mut self.drive, in_mission); } // death33: smoked -> ragdoll, text, fade, hospital
        // vehdamage: bullets / crashes / fire / explosions on the drivable cars
        let mut hits = std::mem::take(&mut self.combat.world_hits);
        hits.append(&mut self.mission.veh33.bot_hits35); // mission35: test-bot shots (STILWATER_MISSION_BOT)
        { // police37: cop bullets on the player's car (at the car body origin, inside its chassis box)
            let car37 = self.drive.car_pose(self.player.physics()).map(|c| c.0);
            let ch37 = crate::police::take_car_hits37();
            // mission53: no gun damage on the player's car during a mission cutscene (vk06b: cops destroyed the parked
            // chariot inside the success cutscene vk06b_scene02, scene12_6102 run e -> DIED). STILWATER_MISSION53=0 old.
            let cs53 = crate::mission::script::on53() && (self.cutscene9_active() || self.mission.cutscene_request().is_some());
            if !cs53 { hits.extend(ch37.into_iter().filter_map(|(_, d)| car37.map(|c| (c, d)))); }
        }
        self.mission.mover185_hits(&hits, &mut self.combat); // mover185: the lc10 jet can be shot down
        self.mission.world_hits35(&hits); // mission35: on_take_damage for mission vehicles
        self.drive.apply_damage(sdt, &hits, &mut self.player, &mut self.combat);
        for (p, n, glass) in self.traffic.sync_damage33(&mut self.renderer) { // car33: dented traffic cars
            self.combat.fx.crash(p, n);
            if glass { self.combat.fx.glass_shards(p + Vec3::Y * 0.5, n); }
        }
        self.perf15.lap("combat"); // perf15
        // audio12: listener + everything the sound runtime derives (footsteps, engine, tyres, crashes, horn, ambience, menu music)
        {
            let o = &self.frontend.options;
            let driving = self.drive.driving();
            crate::ped_audio::set_voice_volume(o.voice); // feedback55: VOX55 options Voice slider -> ped voice bus
            crate::sfx::frame(&crate::sfx::Ctx {
                dt, cam_pos: self.camera.pos, cam_right: self.camera.right(),
                menu, pause: paused || self.frontend.screen == crate::frontend::Screen::Pause, creator: self.frontend.screen == crate::frontend::Screen::Creator,
                cinematic, hour: self.look.hour,
                on_foot: (self.player.active && !driving).then(|| (self.player.position(), self.player.horizontal_speed(), self.player.on_ground())),
                car: if driving { self.drive.audio_state(self.player.physics(), &self.keys) } else { None },
                horn: driving && self.keys.contains(&if crate::sfx::audio33_on() { KeyCode::KeyX } else { KeyCode::KeyQ }), // audio33: horn on X (Q/E = radio in a car)
                vol_sfx: o.sfx, vol_music: o.music, vol_ambience: o.ambience,
                radio_on_entry: o.radio_on_entry, // audio14
                // audio15: per-stage frontend music (boot logos own audio, creator/legal/pause no FE playlist)
                stage: crate::sfx::fe_stage(self.frontend.booting(), self.frontend.screen, self.frontend.in_game, cinematic),
                fe_music: crate::sfx::fe_music_wanted(self.frontend.booting(), self.frontend.screen, self.frontend.in_game, cinematic),
            });
        }
        self.perf15.lap("sfx"); // perf15
        if cinematic { self.shops.close143(&mut self.camera, &mut self.combat); } // cam143: a cutscene took the screen
        { let (rx, ry) = std::mem::take(&mut self.store_rs143); self.shops.cam_input143(&self.keys, rx, ry); } // cam143
        self.surgeon_frame143(); // cam143 #235
        self.shops.update(sdt, &mut self.player, &mut self.camera, &mut self.combat); // play2: stores, cribs, respawn
        if let Some((l, hair)) = self.shops.look_frame143(sdt, &mut self.saves.player_look, self.entities.look_pending()) { if hair { self.entities.set_player_look(&l) } else { self.entities.dress143(&l) } } // app143: store try-on / purchases
        self.shops.update_clerks(sdt, &self.player, &self.camera, &mut self.combat, &mut self.renderer); // shops27: store clerks
        if !paused { self.alley163.update(sdt, &self.cs_packs, &self.player, self.camera.pos, &mut self.combat, Some(self.peds.nav()), &mut self.renderer); } // alley163: bowling alley crowd
        self.play2_saves(sdt); // play2 (pause28: sdt): crib saves, mission progress
        let mut game_hud = self.combat.hud();
        game_hud.shop = self.shops.view(&self.combat); // play2
        if game_hud.shop.is_none() && let Some(p) = self.door_prompt115.clone() { game_hud.shop = Some(crate::shops::ShopView { prompt: Some(if crate::input_device::glyph122_on() { p } else { crate::input_device::plain(&p) }), ..Default::default() }); } // door115: retail door prompt; cine122 #93: keep {Interact} -> key glyph like the purchase prompt
        if game_hud.shop.is_none() && self.player.active && !self.player.in_vehicle() && let Some(p) = self.combat.pickup_prompt125(self.player.position()) { game_hud.shop = Some(crate::shops::ShopView { prompt: Some(if crate::input_device::glyph122_on() { p } else { crate::input_device::plain(&p) }), ..Default::default() }); } // loot125 #133: 'Press E to pick up VICE 9.'
        if game_hud.shop.is_none() && self.player.active && !self.player.in_vehicle() && crate::mission::actors::homie188::on() { // homie188: retail HUD_REVIVE_HOMIE_MESSAGE, party and street homies
            let me = self.player.position();
            let street = self.peds.homies30_prompt(Some(me)).map(|p| p.replace("Press E ", "Press {Interact} "));
            if let Some(p) = self.mission.can_revive188(me).then(|| "Press {Interact} to revive your homie.".to_string()).or(street) {
                game_hud.shop = Some(crate::shops::ShopView { prompt: Some(if crate::input_device::glyph122_on() { p } else { crate::input_device::plain(&p) }), ..Default::default() });
            }
        }
        self.hud.game = Some(game_hud);
        // play130 #153 STAM130: the SR1 sprint arc read HudState::sprint, which nothing set (stayed 1.0 = always full while the
        // player drained stamina). Now = the controller stamina (retail metered_sprint.xtbl Single Player: use 10 s, recharge 9 s
        // after a 2 s delay, pant at 0.25 - VERIFIED, already in stilwater-move sr1.rs). STILWATER_STAM130=0 = old.
        if self.sr2.is_none() && stam130_on() { self.hud.state.sprint = self.player.move_output().map_or(1.0, |o| o.stamina.clamp(0.0, 1.0)); }
        self.hud.followers = self.peds.homies30_hud(|id| { let hp = self.combat.target_hp_frac(id); if hp < 0.0 { 1.0 } else { hp } }); // homie30
        for (id, head) in self.mission.followers110() { if self.hud.followers.len() < 3 { let hp = self.combat.target_hp_frac(id); self.hud.followers.push(sr_ui::FollowerSlot { head: head.to_owned(), health: if hp < 0.0 { 1.0 } else { hp }, down: self.mission.down188(id) }); } } // follow110: mission party members get a HUD slot (retail max 3)
        // hud18: retail radar blips: store / crib icons once loaded, red dots for
        // enemies (mission attackers, peds fighting the player), blue for cops.
        if let Some(v) = self.radar_pois.poll() {
            if let Ok(d) = std::env::var("STILWATER_MAP30_DONE") {
                // map30 QA: seed completed missions (e.g. tss01,tss01a) to check the unlock gates.
                for id in d.split(',').map(|x| x.trim().to_ascii_lowercase()).filter(|x| !x.is_empty()) {
                    if !self.saves.missions_done.contains(&id) { self.saves.missions_done.push(id); }
                }
            }
            if crate::radar_pois::map30_on() {
                // map30 (user s30 item 4): only icons the player can use now (retail unlock gates).
                self.hud.pois = crate::radar_pois::visible_icons(&v, &self.saves.missions_done);
                log::info!("map30: radar icons {} of {} visible (done {:?})", self.hud.pois.len(), v.icons.len(), self.saves.missions_done);
                self.map30_all = Some(v);
            } else {
                self.hud.pois = v.icons;
                self.hud.mission_starts = v.missions;
            }
        }
        crate::sr1fix57::frame(&mut self.mission, self.cs_packs.clone(), &mut self.saves.missions_done); // sr1fix57 NEXTMIS57: QA fake save + re-arm near another storyline start
        crate::mission::comp110::frame112(&self.saves.missions_done); // rew112: apply unlockables (homie slots)
        if self.hud.missions_done != self.saves.missions_done {
            self.hud.missions_done = self.saves.missions_done.clone();
            if let Some(v) = &self.map30_all {
                self.hud.pois = crate::radar_pois::visible_icons(v, &self.saves.missions_done); // map30
                log::info!("map30: missions done {:?} -> {} icons visible", self.saves.missions_done, self.hud.pois.len());
            }
        }
        self.hud.dots.clear();
        for p in self.peds.hostile_positions() {
            self.hud.dots.extend(crate::hud::dot(p, "map_other_blip_human"));
        }
        for a in self.mission.actors.list.iter().filter(|a| a.alive && (a.attack_on_sight || a.aware)) {
            self.hud.dots.extend(crate::hud::dot(a.pos, "map_other_blip_human"));
        }
        for a in self.police.actors.list.iter().filter(|a| a.alive) {
            if a.group == crate::gang178::GROUP178 { if a.aware { self.hud.dots.extend(crate::hud::dot(a.pos, "map_other_blip_human")); } continue; } // gang178: gang crews
            self.hud.dots.extend(crate::hud::dot(a.pos, "map_other_blip_vehicle"));
        }
        self.perf15.lap("shops+saves"); // perf15
        match crate::map55::qa_save_step(dt) { 1 => self.quick_save_load(true), 2 => { if let Some(g) = self.saves.load_quick().ok().filter(|_| crate::map55::save_on()) { crate::map55::set_visited(g.unlocked_items.iter().filter_map(|s| s.strip_prefix(crate::map55::SAVE_PREFIX)).map(str::to_owned).collect()); } } _ => {} } // map55 QA: explored-hood save
        let placeholder = if self.entities.has_player_body() { None } else { self.player.mesh() };
        if crate::sr2_peds::roles44_on() { let cam = self.camera.pos; self.peds.sr2.update_actors(self.police.actors.posed44().chain(crate::sr2_peds::cop_drivers_posed45(&self.traffic.cop_drivers34, self.police.actors.gpu_char(crate::police::OFFICER))), cam); } // sr2peds44: SR2 cop bodies // sr2peds45: + police car drivers
        let bt45 = crate::bike_traffic::loose45(); // biketraffic45: pulled-off / thrown riders (guard outlives instances)
        self.entities.wear50_frame(&mut self.renderer);
        let mut instances = self.entities.instances();
        instances.extend(self.combat.instances()); // combat: weapon in hand
        instances.extend(self.drive.instances(self.player.physics())); // drive: cars
        instances.extend(self.bikes.instances()); // bike42
        instances.extend(self.helis.instances()); // heli47
        instances.extend(crate::train176::instances()); // fix176 TRAIN176 (#252)
        instances.extend(crate::mission::mover185::instances(self.camera.pos)); // mover185
        if let Some(l) = bt45.as_ref() { l.instances45(&mut instances); } // biketraffic45
        let g53 = crate::options::gfx(); // gfx53: vehicle / pedestrian draw distance
        let eye53 = self.camera.pos;
        let n53 = instances.len();
        instances.extend(self.drive.instances_borrowed(self.player.physics(), self.traffic.car_models())); // crowd22: parked cars
        gfx53_cull(&mut instances, n53, eye53, g53.car_draw_distance()); // gfx53
        let n53 = instances.len();
        instances.extend(self.peds.instances()); // peds
        gfx53_cull(&mut instances, n53, eye53, g53.ped_draw_distance()); // gfx53
        instances.extend(self.shops.clerk_instances()); // shops27: store clerks
        instances.extend(self.doors.instances()); // doors25
        instances.extend(self.props27.instances(if self.player.active { self.player.position() } else { self.camera.pos })); // world27
        instances.extend(self.bld160.instances(self.camera.pos)); // bldmod (USER s160)
        instances.extend(bowl161_app::bowl161_instances(&self.bld160)); // bowl161: pins + ball
        instances.extend(hoop171::hoop171_instances()); // hoop171: the basketball
        instances.extend(self.hoop172.instances()); // hoop172: the 1v1 CPU player
        instances.extend(self.hoop174.instances()); // team174: the 3v3 bodies
        instances.extend(hoop171::look174_instances()); // look174: court art, floodlight poles, player rings
        instances.extend(self.alley163.instances(&self.bld160)); // alley163
        let n53 = instances.len();
        instances.extend(self.peds.gun_instances(self.combat.weapon_model(crate::mission::actors::NPC_GUN_SLOT).map(|(m, _)| m))); // npc24: gang guns
        instances.extend(self.peds.item_instances176(self.combat.item_model176("item:40oz"), self.combat.item_model176("item:spliff"))); // gang176
        gfx53_cull(&mut instances, n53, eye53, g53.ped_draw_distance()); // gfx53
        instances.extend(self.menu_life.car_instances(&self.entities, menu && !paused)); // pause28: no menu car behind the pause menu // s10-merge_menu
        let n53 = instances.len();
        instances.extend(self.traffic.instances()); // adopt7: traffic
        instances.extend(self.traffic.driver_instances(self.peds.driver_presets())); // traffic23: drivers
        if crate::sr2_peds::roles44_on() && self.traffic.enabled { self.peds.sr2.cop_driver_instances45(&self.traffic.cop_drivers34, self.police.actors.gpu_char(crate::police::OFFICER), &mut instances); } // sr2peds45: SR2 police car drivers
        else { instances.extend(self.traffic.cop_driver_instances34(self.police.actors.gpu_char(crate::police::OFFICER))); } // coord34: police car drivers
        instances.extend(self.traffic.gang_driver_instances178(&self.police.actors)); // gang178
        gfx53_cull(&mut instances, n53, eye53, g53.car_draw_distance()); // gfx53: traffic + its drivers
        instances.extend(self.police.instances_sr2_44(self.combat.weapon_model(crate::mission::actors::NPC_GUN_SLOT).map(|(m, _)| m), &self.peds.sr2)); // adopt7: cops // sr2peds44: SR2 role bodies when STILWATER_SR2ROLES44=1
        instances.extend(self.mission.instances178(self.combat.weapon_model(crate::mission::actors::NPC_GUN_SLOT).map(|(m, _)| m), self.combat.models178())); // lc01: mission NPCs + guns
        if self.frontend.screen == crate::frontend::Screen::Creator {
            // front14: the retail creator shows only the player (no peds / traffic / cops / mission NPCs).
            instances = self.entities.instances();
        }
        let outro = self.cutscene.as_mut().and_then(|c| c.outro_fade(dt)); // cutscene10
        let cinema = self.cutscene.as_ref().filter(|c| !c.finished()).map(|c| c.cinema()); // cutscene9
        crate::world::CS_HIDE107.store(cinema.is_some(), std::sync::atomic::Ordering::Relaxed); // tree107
        if let Ok(mut g) = crate::world::CS_CAM131.lock() { *g = cinema.is_some().then(|| self.camera.pos.to_array()); } // play131 CSCAM131
        crate::world::CS_WALL138.store(crate::world::cswall138_on() && self.cutscene.as_ref().is_some_and(|c| !c.finished() && c.name.eq_ignore_ascii_case("tss_main_story_intro")), std::sync::atomic::Ordering::Relaxed); // world138 CSWALL138
        if let Some(c) = self.cutscene.as_ref().filter(|c| !c.finished()) {
            // cutscene9: the cutscene's actors replace the player body and the mission NPCs
            let base = if self.mission.active() { self.mission.ambient } else { (true, true) }; // scene22: mission spawning state persists
            let (peds_on, cars_on) = c.ambient_spawning_from(base); // scene15: the scene's spawning_* calls (tss_intro spawning_remove_all)
            // scene25 (user s25 item 3): retail shows no ambient peds/traffic standing in a cutscene's set. Even while the
            // scene's spawning is on, ambient peds/cars near the camera or any cutscene actor are hidden (GUESSED radius
            // 40 m, STILWATER_CS_CLEAR_R; STILWATER_CS_CLEAR=0 = old: all shown per the spawning flags).
            // arm158: the female player (fem157) is drawn in her SR2 body in cutscenes too (was: the SR1 male body)
            let fem_cs = c.player_pose158().is_some_and(|(_, pal)| self.entities.fem157_cs158(pal));
            let mut cs_inst = c.instances158(self.entities.player_body(), Some(&self.entities.wear50), fem_cs.then(|| self.entities.fem157_cs_grip158()));
            if fem_cs && let Some((t, _)) = c.player_pose158() { self.entities.push_fem157_cs158(t, &mut cs_inst); }
            let clear_r = crate::cutscene::Cutscene::clear_radius();
            let cam_p = self.camera.pos;
            let anchors: Vec<Vec3> = cs_inst.iter().map(|i| i.transform.w_axis.truncate()).collect();
            let cut32 = crate::cutscene::cut32_on(); // cut32 (user s32 item 1): no ambient peds/traffic at all in a cutscene
            let keep = |i: &sr_render::EntityInstance| {
                let p = i.transform.w_axis.truncate();
                if cut32 { return false; }
                clear_r <= 0.0 || (p.distance(cam_p) > clear_r && anchors.iter().all(|a| a.distance(p) > clear_r))
            };
            // front26: count what the clear hides (log every 2 s of cutscene time, for live checks)
            let (amb_p, amb_c) = (if peds_on { self.peds.instances() } else { Vec::new() }, if cars_on { self.traffic.instances() } else { Vec::new() });
            let (np, nc) = (amb_p.len(), amb_c.len());
            instances = amb_p.into_iter().filter(|i| keep(i)).collect();
            let kp = instances.len();
            instances.extend(amb_c.into_iter().filter(|i| keep(i)));
            {
                static LAST: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
                let slot = (c.t * 0.5) as i32;
                if LAST.swap(slot, std::sync::atomic::Ordering::Relaxed) != slot {
                    log::info!("front26: cs clear t {:.1}: ambient ped instances {np} kept {kp}, car instances {nc} kept {}, r {clear_r} spawning ({peds_on},{cars_on})", c.t, instances.len() - kp);
                }
            }
            instances.extend(self.doors.instances()); // doors25: doors are part of the set
            instances.extend(self.props27.instances_cs122(if self.player.active { self.player.position() } else { self.camera.pos }, &c.name, c.t, cam_p)); // world27; cine122 #90: minus the cutscene hide list
            instances.extend(self.bld160.instances(self.camera.pos)); // bldmod (USER s160)
            instances.extend(bowl161_app::bowl161_instances(&self.bld160)); // bowl161: pins + ball
        instances.extend(self.alley163.instances(&self.bld160)); // alley163
            instances.extend(cs_inst);
        }
        self.perf15.lap("instances"); // perf15
        // hud: refresh the overlay for this frame
        let hud_mode = if self.drive.driving() { "DRIVE" } else if self.player.active { "WALK" } else { "FLY" };
        let hud_pos = if self.player.active { self.player.position() } else { self.camera.pos };
        let mut mission_hud = self.mission.hud(hud_pos); // lc01
        act145_app::act145_hud(&mut mission_hud, &self.mission, &mut self.hud.state.respect); // act145 (#254)
        bowl161_app::bowl161_hud(&mut mission_hud); // bowl161
        hoop171::hoop171_hud(&mut mission_hud); // hoop171
        train176_app::hud(&mut mission_hud); // fix176
        mods175_app::mods175_hud(&mut mission_hud); // mods175: mission prompt / messages of mods
        if std::env::var("STILWATER_GPSUSER145_QA").is_ok_and(|v| v.trim() == "1") && !self.mission.active() && !(crate::gps64::flag("STILWATER_GPSTSS151") && self.saves.missions_done.iter().any(|d| d.eq_ignore_ascii_case("tss01"))) { self.intro_handoff = true; self.intro_post_fade_delay = Some(0.0); } // play145 QA: the 'go to the church' state
        if self.intro_handoff {
            // s13-prologue: lc01's marker must not leak into the retail
            // post-intro state before tss01 is unlocked.
            if self.mission.name() != "tss01" && !crate::sr1fix57::keep_prologue_icon(self.mission.name(), &self.saves.missions_done) { // sr1fix57 NEXTMIS57
                mission_hud.start_icons.clear(); // front15: only tss01's start marker belongs to the prologue
            }
            if self.intro_post_fade_delay.is_some_and(|t| t <= 0.0) && !self.mission.active() {
                // s13-prologue: tss01_go_church / saintsrow_church_gps.
                // English wording is a fallback until the retail string
                // key is routed through the HUD string table.
                let church = Vec3::new(712.575684, -4.0, 84.964355);
                // front14: retail tss01_go_church text when US_Strings has it (key VERIFIED in saintsrow.lua).
                if crate::mission::hud::hud33_on() {
                    // hud33: timed retail help line (fades), not a permanent objective.
                    if let Some((tag, left)) = self.hud33_intro.3 {
                        let rich = self.mission.string_rich(tag).or_else(|| self.mission.string_rich("tss01_go_church_repeat"));
                        mission_hud.help = self.mission.string(tag).or_else(|| self.mission.string("tss01_go_church_repeat")).or_else(|| Some("Go to the church.".into()));
                        mission_hud.help_rich = rich;
                        mission_hud.help_alpha = Some(crate::mission::hud::help_alpha33(left));
                    }
                    mission_hud.objective = None;
                    mission_hud.objective_rich = None;
                } else {
                let go = self.mission.string("tss01_go_church");
                log::debug!("front14: tss01_go_church = {go:?}");
                mission_hud.objective = Some(go.clone().unwrap_or_else(|| "Go to the church.".into()));
                mission_hud.help = None; // front14: one line (help duplicated the objective)
                mission_hud.objective_rich = self.mission.string_rich("tss01_go_church"); // front25
                let _ = go;
                }
                mission_hud.waypoint = Some(church);
                mission_hud.waypoint_dist = Some((church - hud_pos).length());
            }
        }
        if crate::radar_pois::map30_on() {
            // map30 (user s30 item 4): the story icon is the mission the player can start now
            // (armed marker, gang icon) - on the radar and the pause map; no per-gang pile.
            self.hud.mission_starts = crate::radar_pois::armed_starts(self.mission.name(), &mission_hud.start_icons);
            if let Some(v) = &self.map30_all { crate::sr1fix57::gang_starts(&mut self.hud.mission_starts, &v.missions, &self.saves.missions_done, self.mission.active()); crate::sr1fix57::want_near(self.mission.name(), self.mission.active(), &self.hud.mission_starts, hud_pos); } // sr1fix57 NEXTMIS57: next mission of each gang
            mission_hud.start_icons.clear(); // drawn once, as the gang icon
        }
        let personal = self.frontend.user_waypoint.map(|[x, z]| Vec3::new(x, 0.0, z));
        let in_mission = self.mission.active();
        // play145 GPSUSER145 (#248): free roam = the GPS goes to the player's own waypoint; the story point (church before tss01,
        // retail saintsrow.lua mission_waypoint_add) only shows while the player has none. STILWATER_GPSUSER145=0 = old.
        if personal.is_some() && !in_mission && crate::gps64::flag("STILWATER_GPSUSER145") {
            mission_hud.waypoint = None;
            mission_hud.waypoint_dist = None;
        }
        if !menu && !in_mission && mission_hud.waypoint.is_none()
            && personal.is_some_and(|p| (p.x - hud_pos.x).hypot(p.z - hud_pos.z) < 8.0)
        {
            self.frontend.user_waypoint = None;
        }
        let personal = personal.filter(|_| !in_mission && self.frontend.user_waypoint.is_some());
        let destination = mission_hud.waypoint.map(|p| (p, true)).or(personal.map(|p| (p, false)));
        self.gps.update(self.traffic.gps_roads.as_deref(), hud_pos, destination);
        mission_hud.gps_dots = self.gps.dots.clone();
        mission_hud.personal_waypoint = personal.filter(|_| mission_hud.waypoint.is_none());
        if menu && self.frontend.in_game && self.frontend.screen == crate::frontend::Screen::Pause { // pause29: also with PAUSE_WORLD=0
            // pause28: what the pause map draws (player heading, icons, objective)
            let dir = if let Some((_, _, hdg)) = self.drive.car_pose(self.player.physics()) { let h = hdg.to_radians(); [h.sin(), h.cos()] } else if self.player.active { let f = self.player.facing(); [-f.sin(), -f.cos()] } else { let f = self.camera.forward(); [f.x, f.z] };
            self.frontend.player_dir = dir;
            self.frontend.map_pois.clear();
            // s25-map_filter: preserve the retail map-filter family instead
            // of collapsing every radar blip into one unfilterable list.
            self.frontend.map_pois.extend(self.hud.pois.iter().map(|b| (b.x, b.z, b.sprite, crate::radar_pois::pause_filter_for_sprite(&b.sprite))));
            self.frontend.map_pois.extend(crate::radar_pois::next_missions(&self.hud.mission_starts, &self.hud.missions_done).into_iter().map(|b| (b.x, b.z, b.sprite, crate::radar_pois::pause_filter_for_sprite(&b.sprite))));
            self.frontend.map_objective = mission_hud.waypoint.map(|w| [w.x, w.z]);
            self.frontend.map_in_mission = in_mission;
            self.frontend.map_gps = self.gps.dots.clone();
            self.frontend.map_pois.extend(mission_hud.kill_icons.iter().map(|p| (
                p.x, p.z, sr_ui::sprites::BLIP_KILL, crate::radar_pois::MAP_FILTER_OBJECTIVES,
            )));
            self.frontend.map_pois.extend(mission_hud.map_icons130.iter().map(|(p, icon)| ( // play130 MAPICON130
                p.x, p.z, sr_ui::map_icon(icon).unwrap_or(sr_ui::sprites::BLIP_LOCATION), crate::radar_pois::MAP_FILTER_OBJECTIVES,
            )));
        }
        crate::map55::frame(&mut self.renderer, dt, [hud_pos.x, hud_pos.z], &self.saves.missions_done); // map55: hood overlay (explored / owners)
        crate::map55::set_cash(self.hud.state.cash); // map55: pause map cash
        crate::mission::comp110::prepare(&mut self.renderer, mission_hud.comp110.as_ref()); // comp110: unlock pictures
        self.hud.mission = Some(mission_hud); // s13-prologue
        // s7-options: make menu changes live without restarting.
        crate::options::apply(&mut self.renderer, &mut self.hud.hud, &self.frontend.options);
        if menu {
            // adopt1: the frontend replaces the HUD
            let (w, h) = self.renderer.size();
            self.frontend.player_xz = [hud_pos.x, hud_pos.z]; // menu6: pause map
            self.frontend.mods_upload175(&mut self.renderer); // mods175: preview pictures
            let mut quads = self.frontend.quads(self.hud.hud.font_big.as_ref(), w, h);
            self.frontend.theme_upload189(&mut self.renderer); // theme189
            let mut movie148 = false; // coord148 PRELOAD148
            if self.frontend.wants_menu_movie() {
                movie148 = self.menu_movie.draw(&mut self.renderer, &mut quads, false); // menu11: retail backdrop movie
            }
            self.movie148 = movie148; // coord148 PRELOAD148
            if self.frontend.booting() {
                self.frontend.draw_boot(&mut self.renderer, &mut quads, false); // front14: boot logos
            }
            gamesel56::loadcard64_quads(&mut quads, self.hud.hud.font_big.as_ref(), w, h); // fix64: LOADCARD64
            if let Some(a) = self.lw147.filter(|_| self.frontend.screen == crate::frontend::Screen::Creator) {
                quads.insert(0, sr_ui::UiQuad::solid(0.0, 0.0, w as f32, h as f32, [0.0, 0.0, 0.0, a])); // perf147 LODWAIT147: creator UI on black until the backdrop is resident
            }
            self.renderer.set_overlay(&quads);
        } else if let Some(q) = self.end112_overlay() {
            self.renderer.set_overlay(&q); // fin112: credits roll
        } else if let Some(c) = &cinema {
            // cutscene9: letterbox / fade / subtitles instead of the HUD
            let (w, h) = self.renderer.size();
            self.renderer.set_overlay(&crate::cutscene::overlay(&self.hud.hud, c, w, h));
        } else if let Some(a) = outro {
            // cutscene10: saintsrow_main fade_in(1) after the cutscene
            let (w, h) = self.renderer.size();
            self.renderer.set_overlay(&[sr_ui::UiQuad::solid(0.0, 0.0, w as f32, h as f32, [0.0, 0.0, 0.0, a])]);
        } else if let Some(a) = self.lw147 {
            // perf147 LODWAIT147 (#255): black until the detail ring is resident (then 0.3 s fade)
            let (w, h) = self.renderer.size();
            self.renderer.set_overlay(&[sr_ui::UiQuad::solid(0.0, 0.0, w as f32, h as f32, [0.0, 0.0, 0.0, a])]);
        } else if crate::mission::nat178::shot_on() {
            // mis178 NAT178: a scripted in-world shot: no HUD, letterbox + fade + line subtitles
            let (w, h) = self.renderer.size();
            let fade = self.mission.script().map_or(0.0, |s| s.view().fade);
            let c = crate::cutscene::Cinema { letterbox: crate::cutscene::LETTERBOX * crate::mission::nat178::letter(), fade, subtitle: None, hint: None };
            let mut q = crate::cutscene::overlay(&self.hud.hud, &c, w, h);
            crate::voice167::hud_quads(&self.hud.hud, w as f32, h as f32, &mut q);
            self.renderer.set_overlay(&q);
        } else if self.frontend.options.show_hud != self.hud.visible {
            self.hud.toggle(&mut self.renderer); // adopt1: Options > HUD
        } else {
            self.hud.update(&mut self.renderer, &self.world, self.fps, hud_pos, self.camera.yaw_deg, hud_mode, self.look.hour);
        }
        self.perf15.lap("hud"); // perf15
        let far = self.cutscene.as_ref().filter(|c| !c.finished()).and_then(|c| c.far_clip()).map_or(FAR, |f| f.clamp(10.0, FAR)); // cutscene10: set_far_clip
        let far = if self.frontend.screen == crate::frontend::Screen::Creator { crate::creator::backdrop_far(far) } else { far }; // front23: creator draws only the trees behind the body
        let mut cam53 = self.camera; // gfx53: menu FOV offset on gameplay cameras only (render copy; camera state untouched)
        if let Some((p, y, pt)) = crate::mission::actors::qa_cam116() { cam53.pos = p; cam53.yaw_deg = y; cam53.pitch_deg = pt; } // eng116 follow116 QA cam (env STILWATER_FOLLOW116_CAM only)
        if let Some((p, y, pt)) = crate::mission::gunai123::qa_cam() { cam53.pos = p; cam53.yaw_deg = y; cam53.pitch_deg = pt; } // gunai123 QA cam (STILWATER_GUNAI123_QA only)
        if let Some((p, y, pt)) = crate::tss139::cam139() { cam53.pos = p; cam53.yaw_deg = y; cam53.pitch_deg = pt; } // tss139 QA cam (STILWATER_CAM139 only)
        crate::mission::nat178::frame(sdt, &mut cam53, !menu && cinema.is_none()); // mis178 NAT178: scripted in-world camera of the mission
        if let Some(c) = crate::director::cam() { cam53 = c; } // director70: director camera
        if crate::options::gfx53_on() && !menu && cinema.is_none() { cam53.fov_y_deg = (cam53.fov_y_deg + crate::options::gfx().fov_offset()).clamp(20.0, 120.0); }
        crate::mission::actors::cam125(cam53.pos, cam53.forward(), cam53.fov_y_deg); // follow125: followers pop only out of this view
        let pb170 = crate::replay170::render_frame(&instances, &cam53, sdt, &mut self.renderer, &self.hud.hud); // dir170 (#309): record / replay frame
        if let Some(p) = pb170.as_ref() { cam53 = p.cam; } // dir170
        let instances = match pb170.as_ref() { Some(p) => p.instances(), None => instances }; // dir170
        let view = cam53.view(NEAR, far);
        if pb170.as_ref().is_some_and(|p| p.capture) { // dir170: export frame / QA shot (own texture + readback, not presented)
            match self.renderer.render_export170(&view, self.world.meshes().chain(placeholder), &instances) { Ok((w, h, rgba)) => crate::replay170::captured(w, h, rgba), Err(e) => log::error!("replay170 capture: {e:#}") }
        }
        if self.flow.is_some() {
            match self.renderer.render_to_image_with(&view, self.world.meshes().chain(placeholder), &instances) {
                Ok((w, h, rgba, s)) => {
                    self.last_stats = s;
                    if let Some(label) = self.flow.as_mut().and_then(|f| f.take_capture()) {
                        let pre = std::env::var("STILWATER_FLOW_PREFIX").unwrap_or_else(|_| "flow".into()); // front14: per-run prefix
                        let path = std::path::Path::new("out").join(format!("{pre}_{label}.png"));
                        let saved: anyhow::Result<()> = (|| { std::fs::create_dir_all("out")?; sr_render::save_png(&path, w, h, &rgba) })();
                        if let Err(e) = saved {
                            self.flow_failed = Some(format!("capture {}: {e}", path.display()));
                            log::error!("flow-test FAILED: {}", self.flow_failed.as_deref().unwrap_or("capture error"));
                        } else {
                            log::info!("flow-test screenshot: {}", path.display());
                        }
                    }
                }
                Err(e) => {
                    self.flow_failed = Some(format!("offscreen render: {e:#}"));
                    log::error!("flow-test FAILED: {}", self.flow_failed.as_deref().unwrap_or("render error"));
                }
            }
            if self.flow.as_ref().is_some_and(crate::flow_test::FlowTest::done) { self.flow_done = true; }
        } else if crate::fps70::take_shot() { // fix176: + F11 // director70: F12 screenshot // fix177 (#149): in every SR1 screen, and with render_export170: render_to_image fails in the real window (F11 / F12 wrote nothing there)
            match self.renderer.render_export170(&view, self.world.meshes().chain(placeholder), &instances) {
                Ok((w, h, rgba)) => crate::fps70::save_shot(w, h, rgba),
                Err(e) => log::error!("director70 shot: {e:#}"),
            }
        } else if self.qa_live.running() && crate::fps70::take_shot() { // menu88: QA 'shot' in the SR1 + main-menu path (QA_LIVE = offscreen renderer)
            match self.renderer.render_to_image_with(&view, self.world.meshes().chain(placeholder), &instances) {
                Ok((w, h, rgba, s)) => { self.last_stats = s; crate::fps70::save_shot(w, h, rgba); }
                Err(e) => log::error!("menu88 shot: {e:#}"),
            }
        } else if mods175_app::qa_on() /* mods175 QA */ || crate::interiors::tour154_on() /* int154 QA */ || self.melee_live.running() || self.traffic_live.running() || self.qa_live.running() || self.veh21_live.running() || crate::cs_live::running() || crate::veh27_live::running() || crate::door32_live::running() || crate::vdmg33_live::running() || crate::police35_live::running() || crate::col33_live::running() || mission_bot33::on() || sr1_cine115::qa_on() || act145_app::qa_on() || bowl161_app::qa_on() { // cine115 QA shots; bowl161 // drive40: + col33 shots // police35 // car33 // door32 // scene21 // qa19 // traffic18: + traffic live
            let label = mods175_app::shot176().or_else(|| self.melee_cap.take()); // mods176: + MODS QA
            // perf23: frames without a screenshot skip the readback (harness fps = real fps).
            if label.is_none() && std::env::var_os("STILWATER_PERF23_READBACK").is_none() {
                match self.renderer.render_offscreen_with(&view, self.world.meshes().chain(placeholder), &instances) {
                    Ok(s) => self.last_stats = s,
                    Err(e) => log::error!("perf23 live: render {e:#}"),
                }
            } else {
            // melee16: live screenshot (STILWATER_MELEE_LIVE)
            match self.renderer.render_to_image_with(&view, self.world.meshes().chain(placeholder), &instances) {
                Ok((w, h, rgba, s)) if label.is_some() => {
                    self.last_stats = s;
                    let path = std::path::Path::new("out").join(format!("{}.png", label.unwrap_or_default()));
                    let _ = std::fs::create_dir_all("out");
                    // perf23: PNG encode off the main thread (was the 50-70 ms 'worst frame' of QA runs).
                    PNG_PENDING.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    std::thread::spawn(move || {
                        match sr_render::save_png(&path, w, h, &rgba) {
                            Ok(()) => log::info!("melee16 live: screenshot {}", path.display()),
                            Err(e) => log::error!("melee16 live: screenshot {e:#}"),
                        }
                        PNG_PENDING.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                    });
                }
                Ok((_, _, _, s)) => self.last_stats = s,
                Err(e) => log::error!("melee16 live: render {e:#}"),
            }
            } // perf23
        } else {
            match self.renderer.render_with(&view, self.world.meshes().chain(placeholder), &instances) {
                Ok(Some(s)) => self.last_stats = s,
                Ok(None) => {}
                Err(e) => log::error!("render: {e:#}"),
            }
        }
        self.perf15.lap("render"); // perf15
        { let s = &self.last_stats; crate::perf15::sub("n.draws", s.draw_calls as f32); crate::perf15::sub("n.ktris", s.triangles as f32 / 1000.0); crate::perf15::sub("n.meshes", s.meshes_drawn as f32); crate::perf15::sub("n.ents", instances.len() as f32); } // perf21: counts in the avg line
        self.pace.end(); // motion12: wait for the next 60 FPS slot (after present)
        self.perf15.lap("pace"); // perf15
        self.perf15.end(self.world.loaded_count(), self.world.loader.pending()); // perf15

        self.gpu_lost_guard(); // scene12 (s11-vram_oom)
        self.frames += 1;
        let el = self.title_timer.elapsed().as_secs_f32();
        if el >= 0.5 {
            self.fps = self.frames as f32 / el;
            self.frames = 0;
            self.title_timer = Instant::now();
            let p = self.camera.pos;
            let (ntex, tex_bytes) = self.renderer.texture_stats();
            if let Some(c) = self.cutscene.as_ref().filter(|c| !c.finished()) { // cutscene11: VRAM watch during cutscenes (user OOM 18:07Z)
                log::info!("cutscene11 vram: t {:.1} fps {:.0} textures {} ({} MB) chunks {} cs_instances {}", c.t, self.fps, ntex, tex_bytes >> 20, self.world.loaded_count(), c.instances(None).len());
            }
            let probing = self.world.unprobed_count();
            let title = format!(
                "Stilwater | {:.0} fps | pos {:.0} {:.0} {:.0} yaw {:.0} pitch {:.0} | chunks {}/{}{} queue {} | {} drawn {}k tris | tex {} ({} MB) | speed {:.0}{}",
                self.fps,
                p.x,
                p.y,
                p.z,
                self.camera.yaw_deg,
                self.camera.pitch_deg,
                self.world.loaded_count(),
                self.world.slots.len(),
                if probing > 0 { format!(" (scanning {probing})") } else { String::new() },
                self.world.loader.pending(),
                self.last_stats.meshes_drawn,
                self.last_stats.triangles / 1000,
                ntex,
                tex_bytes >> 20,
                self.camera.speed,
                if self.captured { " | Esc: release mouse" } else { "" },
            );
            let title = match self.cutscene.as_ref().filter(|c| !c.finished()) { Some(c) => title + &crate::devcs129::title_tag(&c.name, c.t), None => title }; // coord129 devcs129: scene name in screenshots
            self.window.set_title(&title);
        }
    }

    /// scene22: ambient (peds, cars) spawning now: the running mission's state (script + its earlier
    /// cutscenes' spawning_* calls), then the playing cutscene's own calls on top.
    /// peds35: feet of the humans that are solid to the player. `crowd` = include the crowd members that
    /// cannot be pushed aside (homies, fighters, pinned); false = only mission NPCs, cops and clerks.
    fn solid_humans35(&self, crowd: bool) -> Vec<Vec3> {
        let mut s = if crowd { self.peds.solid35() } else { Vec::new() };
        s.extend(self.mission.actors.list.iter().filter(|a| a.alive && !a.in_car && crate::grab36::held_id() != Some(a.id)).map(|a| a.pos)); // grab113: not the held hostage (pushed the player 13 m, job 11403)
        s.extend(self.police.actors.list.iter().filter(|a| a.alive && !a.in_car && crate::grab36::held_id() != Some(a.id)).map(|a| a.pos)); // grab113
        s.extend(self.shops.clerks.feet35());
        if bowl161_app::alley163::on() { s.extend(self.alley163.feet()); } // alley163
        s
    }

    fn scene22_ambient(&self) -> (bool, bool) {
        let base = if self.mission.active() { self.mission.ambient } else { (true, true) };
        match self.cutscene.as_ref().filter(|c| !c.finished()) {
            Some(c) => c.ambient_spawning_from(base),
            None => base,
        }
    }

    /// pers165 EMOTEKEY165: Left / Right arrow may emote now (on foot, no store / bowling / death / cutscene).
    fn emote165_ok(&self) -> bool {
        crate::pers159::emotekey165_on() && self.player.active && !self.player.in_vehicle() && !self.drive.driving() && !self.shops.menu_open()
            && !bowl161_app::busy() && !train176_app::busy() && !self.death33.busy() && !self.cutscene9_active()
    }

    /// pers165 EMOTEKEY165: Left arrow = taunt, Right arrow = compliment (pers159 clips, no voice with VOICE165).
    fn emote165(&mut self, code: KeyCode) {
        log::info!("pers165: key {code:?} -> {} at {:.2?}", if code == KeyCode::ArrowRight { "compliment" } else { "taunt" }, self.player.position());
        crate::pers159::trigger(code == KeyCode::ArrowRight);
    }

    /// wheel168 QA only (STILWATER_ITEM168_QA, see item168::qa_due): Q hold / arrows through the same calls as the window key path,
    /// PU/PR/PD/PL through the pad path (fake d-pad press), GIVE / HURT set up the test.
    fn qa168(&mut self) {
        for e in crate::item168::qa_due() {
            let (k, arg) = e.split_once(' ').map_or((e.as_str(), ""), |(a, b)| (a, b.trim()));
            let h0 = self.combat.ctl.health.health.current;
            match k {
                "GIVE" => { let _ = self.combat.inv168.add(arg); }
                "HURT" => { let v: f32 = arg.parse().unwrap_or(50.0); self.combat.ctl.health.health.damage(v, sr_gameplay::DeathCause::Damage); }
                "F5" | "F8" => self.quick_save_load(k == "F5"), // the real quicksave / quickload
                // ui178 QA: turn the camera, kill, a gun, a drug at once, cash, a car
                "CAM" => { self.camera.yaw_deg += arg.parse::<f32>().unwrap_or(0.0); }
                "KILL" => self.combat.ctl.health.health.set_current(0.0),
                "CASH" => self.combat.ctl.wallet.cash = arg.parse().unwrap_or(0),
                "GUN" => { let (n, a) = arg.split_once(' ').unwrap_or((arg, "60")); if let Some(i) = self.combat.give_weapon(n, a.trim().parse().unwrap_or(60), true) { self.combat.ctl.inventory.selected = Some(i); } }
                "FIST" => self.combat.ctl.inventory.selected = None,
                "MAG" => if let Some(s) = self.combat.ctl.inventory.selected.and_then(|i| self.combat.ctl.inventory.slots.get_mut(i)).and_then(|s| s.as_mut()) { s.state.magazine = arg.parse().unwrap_or(1); },
                "MOVE" => { let p = self.player.position(); let v: Vec<f32> = arg.split_whitespace().filter_map(|x| x.parse().ok()).collect(); if let [x, z] = v[..] { crate::mission::Mission::teleport(&mut self.player, &mut self.camera, p + Vec3::new(x, 0.5, z), 1.0); } }
                "W+" => { self.keys.insert(KeyCode::KeyW); }
                "W-" => { self.keys.remove(&KeyCode::KeyW); }
                "Q+" => { self.keys.insert(KeyCode::KeyQ); }
                "Q-" => { self.keys.remove(&KeyCode::KeyQ); }
                "U" | "R" | "D" | "L" => {
                    let code = match k { "U" => KeyCode::ArrowUp, "R" => KeyCode::ArrowRight, "D" => KeyCode::ArrowDown, _ => KeyCode::ArrowLeft };
                    if crate::item168::on() && self.player.active && self.combat.wheel.held && let Some(d) = crate::item168::arrow_dir(code) { self.combat.item_press168(d); }
                    else { log::info!("wheel168 qa: arrow {k} not taken by the item radial (held {})", self.combat.wheel.held); }
                }
                "PU" | "PR" | "PD" | "PL" => {
                    use crate::input_device as p;
                    let b = match k { "PU" => p::DPAD_UP, "PR" => p::DPAD_RIGHT, "PD" => p::DPAD_DOWN, _ => p::DPAD_LEFT };
                    crate::pers159::QA_PAD165.store(b, std::sync::atomic::Ordering::Relaxed);
                }
                _ => {}
            }
            let h = &self.combat.ctl.health.health;
            log::info!("wheel168 qa: {e}: health {h0:.1} -> {:.1} / {:.0} (dmg scale {:.2}) slots {:?} held {} open {}", h.current, h.maximum, h.damage_scale, self.combat.inv168.slots, self.combat.wheel.held, self.combat.wheel.open);
        }
    }

    /// pers165 QA only (STILWATER_EMOTEKEY165_QA, see pers159::qa165_due): the same calls as the window key path / pad path.
    fn qa165(&mut self) {
        for k in crate::pers159::qa165_due() {
            let p = self.player.position();
            match k.as_str() {
                "L" | "R" => {
                    let code = if k == "R" { KeyCode::ArrowRight } else { KeyCode::ArrowLeft };
                    if self.emote165_ok() { self.emote165(code); }
                    else if !crate::pers159::emotekey165_on() { log::info!("pers165 qa: {k} (=0: arrows strafe, no emote)"); }
                    else { log::info!("pers165 qa: {k} blocked (not on foot / busy)"); }
                }
                "PL" | "PR" => { crate::pers159::QA_PAD165.store(if k == "PR" { crate::input_device::DPAD_RIGHT } else { crate::input_device::DPAD_LEFT }, std::sync::atomic::Ordering::Relaxed); log::info!("pers165 qa: fake pad d-pad {}", if k == "PR" { "right" } else { "left" }); }
                "HL+" => { self.keys.insert(KeyCode::ArrowLeft); log::info!("pers165 qa: hold Left arrow start at {:.2} {:.2} {:.2}", p.x, p.y, p.z); }
                "HL-" => { self.keys.remove(&KeyCode::ArrowLeft); log::info!("pers165 qa: hold Left arrow end at {:.2} {:.2} {:.2}", p.x, p.y, p.z); }
                _ => log::info!("pers165 qa: unknown event {k}"),
            }
        }
    }

    /// cutscene9: a real cutscene is loading or playing.
    fn cutscene9_active(&self) -> bool {
        self.cutscene.as_ref().is_some_and(|c| !c.finished())
    }

    /// load30: preload the armed mission's first cutscene while the player is near its start marker
    /// (STILWATER_PRELOAD30=0 = off): the loader thread reads/decodes actors, clips, props and the
    /// soundtrack in the background, the interior variant chunks stream in; when the script asks for the
    /// cutscene it starts from memory (GPU uploads under the fade-out black).
    fn preload30_tick(&mut self) {
        if !preload30() {
            return;
        }
        let near = !self.mission.active()
            && !self.mission.completed()
            && self.cutscene.as_ref().is_none_or(|c| c.finished())
            && self.mission.marker().is_some_and(|(p, _)| {
                let me = if self.player.active { self.player.position() } else { self.camera.pos };
                (me - p).length() < PRELOAD30_RADIUS
            });
        if !near {
            if !self.mission.active()
                && let Some(c) = self.cs_prefetch.take()
            {
                log::info!("preload30: {} dropped (left the marker area)", c.name);
                self.interiors.first = true; // its interior variant goes again
            }
            return;
        }
        if self.cs_prefetch.is_none()
            && let Some(name) = self.mission.first_cutscene()
        {
            log::info!("preload30: preloading {name} for mission {}", self.mission.name());
            self.cs_prefetch = Some(crate::cutscene::Cutscene::new(self.cs_packs.clone(), &name));
        }
        if let Some(c) = self.cs_prefetch.as_mut() {
            c.prefetch_tick();
            if let Some(d) = &c.def
                && !d.chunks.is_empty()
            {
                let v = crate::interiors::with_cutscene154(&self.interiors.active, &d.chunks); // int154
                self.world.set_variants(&v); // the cutscene's interior streams in before the mission starts
            }
        }
    }

    /// cutscene9: start the mission's cutscene, run the clock, drive the camera, skip.
    fn cutscene9_frame(&mut self, dt: f32) {
        // A mission script asked for a cutscene (cutscene_play_do): play the real one.
        match self.mission.cutscene_request() {
            Some(name) if self.cs_started.as_deref() != Some(name.as_str()) => {
                log::info!("cutscene9: mission cutscene {name}");
                self.cs_started = Some(name.clone());
                // load30: use the preloaded cutscene when it is this one (CPU loading already done).
                let pre = self.cs_prefetch.take().filter(|c| c.name.eq_ignore_ascii_case(&name));
                if pre.is_some() { log::info!("preload30: {name} taken from the preload"); }
                let mut c = pre.unwrap_or_else(|| crate::cutscene::Cutscene::new(self.cs_packs.clone(), &name));
                if preload30() { c.set_warm_max(PRELOAD30_WARM_MAX); }
                self.cutscene = Some(c);
            }
            None => self.cs_started = None,
            _ => {}
        }
        self.preload30_tick(); // load30
        let skip = self.keys.contains(&KeyCode::Space) || self.keys.contains(&KeyCode::Enter);
        let skip_edge = (skip && !self.cs_skip_down) || std::mem::take(&mut self.flow_skip); // flow11: --flow-test skip
        self.cs_skip_down = skip;
        let Some(c) = self.cutscene.as_mut() else { return };
        if c.finished() {
            return;
        }
        if skip_edge && !c.loading() {
            c.skip();
        }
        c.world_ready = c.def.as_ref().is_some_and(|d| d.chunks.is_empty()) || (c.def.is_some() && self.world.variants_ready()); // scene24: interior resident before the clock runs
        if preload30() && c.loading() {
            // load30: also the exterior detail around the cutscene camera (no chunk pop-in in the opening shot).
            c.world_ready = c.world_ready && self.world.settled(self.camera.pos);
        }
        c.update(dt, self.entities.player_body(), &mut self.renderer);
        c.ground119(self.entities.player_body(), |p| self.player.ground_at(p)); // cine119 #50: humans below the collision ground stand on it (STILWATER_FEET119)
        // front26 (user s25 item 5): soundtrack gunshots -> muzzle flash + tracer from a gun held in view.
        for (m, d) in c.take_gun_fx(self.entities.player_body()) {
            let cut32 = crate::cutscene::cut32_on(); // cut32 (user s32 item 3): flash at the muzzle, tracer from the muzzle
            if m.distance(self.camera.pos) > if cut32 { 0.5 } else { 1.6 } {
                self.combat.fx.muzzle_flash(m, d); // a flash right at the lens fills the screen: tracer only
            } else if let Some(f) = crate::cutscene::cs140::flash_at(m, d, self.camera.pos) {
                self.combat.fx.muzzle_flash(f, d); // cs140 FLASH140 (#197): close-up muzzle 0.3-0.5 m from the lens still flashes
                log::info!("flash140: {} t {:.2} muzzle {:.2} m from the lens -> flash at {:.2} m", c.name, c.t, m.distance(self.camera.pos), f.distance(self.camera.pos));
            }
            self.combat.fx.tracer(if cut32 { m + d * 0.05 } else { m + d * 0.3 }, m + d * 25.0);
            log::info!("front26: cutscene {} t {:.2} gunshot fx at {m:.2?} dir {d:.2?} cam {:.2} m{}", c.name, c.t, m.distance(self.camera.pos), if m.distance(self.camera.pos) > if cut32 { 0.5 } else { 1.6 } { "" } else { " (< 0.5 m: old cut32 rule = no flash)" }); // cs140 #197 diag
            if crate::cs_live::running() && self.melee_cap.is_none() {
                // live check: capture this frame (the flash lives 50 ms, the periodic shots miss it)
                static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                if N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 40 {
                    let tag = std::env::var("STILWATER_CS_LIVE_TAG").unwrap_or_else(|_| "cs21".into());
                    self.melee_cap = Some(format!("{tag}_gun_{:04}", (c.t * 100.0) as u32));
                }
            }
        }
        for (m, d, hit) in crate::cutscene::flash118::take_free() { // flash118 (SR1 #26): retail flash with no held gun near
            if hit { self.combat.fx.impact(m, d, -d); } else if m.distance(self.camera.pos) > 0.5 { self.combat.fx.muzzle_flash(m, d); }
            if crate::cs_live::running() && self.melee_cap.is_none() { self.melee_cap = Some(format!("{}_gun_{:04}", std::env::var("STILWATER_CS_LIVE_TAG").unwrap_or_else(|_| "cs21".into()), (c.t * 100.0) as u32)); }
        }
        crate::cutscene::spray118::tick(&c.name, c.t); // spray118 (SR1 #25): tss_intro retail paint puffs on the tag
        // boom118 (SR1 #27): tss_intro LC car blows up at the soundtrack blast (101.8 s), then burns (gameplay wreck fx).
        for e in crate::cutscene::boom118::take(&c.name, c.t, c.actor_bones_world(crate::cutscene::boom118::CAR)) {
            match e {
                crate::cutscene::boom118::Fx::Blast(p) => self.combat.fx.explosion(p),
                crate::cutscene::boom118::Fx::Puff(p, fire) => { self.combat.fx.smoke_puff(p, 1.0); if fire { self.combat.fx.flame(p); } }
            }
        }
        // fx118 (SR1 #36): tss_intro remaining retail scene effects (blood hits, ground debris, crash glass, car fire, spray mist)
        for e in crate::cutscene::fx118::take(&c.name, c.t, &|| c.actor_positions().into_iter().filter_map(|(n, _)| { let b = c.actor_bones_world(&n)?; Some((n, b.into_iter().map(|x| x.1).collect())) }).collect()) {
            if crate::cutscene::fx118::apply(&mut self.combat.fx, e) && crate::cs_live::running() && self.melee_cap.is_none() {
                self.melee_cap = Some(format!("{}_fx_{:04}", std::env::var("STILWATER_CS_LIVE_TAG").unwrap_or_else(|_| "cs21".into()), (c.t * 100.0) as u32));
            }
        }
        if let Some(h) = c.take_time_of_day() {
            // cutscene10: the scene's set_time_of_day (tss_intro 22:00, back to 09:00 at the end)
            self.look.hour = h.rem_euclid(24.0);
            crate::look::set_time(&mut self.renderer, &self.look.tod, self.look.hour);
            log::info!("cutscene10: {} time of day {:.2}", c.name, self.look.hour);
        }
        if let Some(d) = &c.def {
            if !d.chunks.is_empty() {
                let v = crate::interiors::with_cutscene154(&self.interiors.active, &d.chunks); // int154
                self.world.set_variants(&v); // the cutscene's interior (sr_chunk02_church ...)
            }
        }
        if c.finished() {
            if let Some(h) = c.take_time_of_day() {
                self.look.hour = h.rem_euclid(24.0); // cutscene10: cutscene_end set_time_of_day
                crate::look::set_time(&mut self.renderer, &self.look.tod, self.look.hour);
            }
            log::info!("cutscene9: {} finished", c.name);
            sr_render::set_view_up(None); // cutscene10: no roll in gameplay
            self.camera.fov_y_deg = FlyCamera::default().fov_y_deg;
            if let Some((pos, yaw, pitch, fov)) = self.cs_return_camera.take() {
                // cutscene10 (s10-tss_livepath): back to the gameplay camera (tss_intro: saintsrow_prologue_start)
                self.camera.pos = pos;
                self.camera.yaw_deg = yaw;
                self.camera.pitch_deg = pitch;
                self.camera.fov_y_deg = fov;
            }
            self.interiors.first = true; // re-apply the interior variants
            if c.error.is_some() {
                return; // the mission placeholder card plays instead
            }
            if self.intro_handoff && c.name.eq_ignore_ascii_case("tss_intro") {
                // s13-prologue: saintsrow_main teleports before enabling
                // controls; use the verified engine-space navpoint from the
                // creator helper rather than the restored cutscene camera.
                let (eye, yaw, _) = crate::creator::prologue_camera();
                self.player.place(eye - Vec3::Y * 1.8, yaw.to_radians());
                self.intro_post_fade_delay = Some(9.0); self.hud33_intro = (0.0, 1, 120.0, None); // hud33
            }
            if self.mission.active() {
                // scene22: retail spawning state is global: tss01_scene01's spawning_peds(false) holds until tss01's spawning_on.
                self.mission.ambient = c.ambient_spawning_final(self.mission.ambient);
                log::info!("scene22: after {} mission ambient peds {} cars {}", c.name, self.mission.ambient.0, self.mission.ambient.1);
            }
            self.mission.skip_cutscene(); // the script resumes (cutscene_play_check_done)
        } else {
            self.mission.hold_cutscene();
            c.apply_camera(&mut self.camera);
            crate::cutscene::faces::debug_camera(c, &mut self.camera, self.entities.player_body()); // scene17: STILWATER_FACE_CAM close-ups live (env unset = no-op)
        }
    }

    /// Rendering: move the time of day by `hours` and relight the scene.
    fn step_time(&mut self, hours: f32) {
        self.look.hour = (self.look.hour + hours).rem_euclid(24.0);
        crate::look::set_time(&mut self.renderer, &self.look.tod, self.look.hour);
        log::info!("time of day {:02}:{:02}", self.look.hour as u32, ((self.look.hour.fract()) * 60.0) as u32);
    }

    fn reload(&mut self, args: &Args, assets: &Arc<Assets>) {
        log::info!("reloading scene");
        self.world = make_world(args, assets);
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.state.is_some() {
            return;
        }
        if let Err(e) = self.start(el) {
            log::error!("startup failed: {e:#}");
            self.error = Some(e);
            el.exit();
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(st) = self.state.as_mut() else { return };
        if matches!(event, WindowEvent::KeyboardInput { .. } | WindowEvent::MouseInput { .. } | WindowEvent::MouseWheel { .. }) {
            crate::input_device::note_kbm(); // pad27: keyboard / mouse glyphs
        }
        if st.trainer184_event(&event) { return; } // trainer184: F10 menu
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(size) => st.renderer.resize(size.width, size.height),
            WindowEvent::ModifiersChanged(mods) => st.console.modifiers = mods.state(),
            WindowEvent::Focused(true) => crate::sr2_audio67::focus70(true), // audio70: mute when unfocused
            WindowEvent::Focused(false) => {
                crate::sr2_audio67::focus70(false); // audio70
                let harness113 = mission_bot33::on() || act145_app::qa_on() || bowl161_app::qa_on() || mods175_app::qa_on() || std::env::var("STILWATER_QA_LIVE").is_ok(); // qa113: automated runs never pause on focus loss (the bot sat on the pause menu when the PC was used)
                if !harness113 && crate::tweak70::b("pause_focus") && !st.frontend.open() && (st.frontend.in_game || st.sr2.as_ref().is_some_and(|m| m.creator.is_none() && m.cutscene.is_none())) { st.frontend.pause(); log::info!("settings70: focus lost -> pause menu"); } // settings70: Pause When Unfocused
                st.console.modifiers = Default::default();
                st.keys.clear();
                st.rmb = false;
                st.lmb = false; // combat
                st.set_capture(false);
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let PhysicalKey::Code(code) = event.physical_key else { return };
                let pressed = event.state == ElementState::Pressed;
                if code == KeyCode::KeyC && st.console.modifiers.control_key() && st.console.modifiers.shift_key() {
                    if pressed && !event.repeat { st.toggle_console(); }
                    return;
                }
                if st.console.open {
                    if pressed {
                        match code {
                            KeyCode::Enter | KeyCode::NumpadEnter if !event.repeat => st.command(),
                            KeyCode::Escape if !event.repeat => st.toggle_console(),
                            KeyCode::Backspace => { st.console.input.pop(); }
                            _ => if let Some(text) = event.text {
                                for c in text.chars().filter(|c| !c.is_control()) {
                                    if st.console.input.len() < 160 { st.console.input.push(c); }
                                }
                            }
                        }
                    }
                    return;
                }
                if pressed && !event.repeat && code == KeyCode::F11 && crate::bugrep176::on() { st.bug_report176(); return; } // fix176 #149: F11 = bug report
                if st.sr2.is_some() {
                    if st.gamesel56_key(code, pressed, event.repeat) { return; } // gamesel56: SR2 pause menu / F5 / F8
                    if pressed { st.keys.insert(code); } else { st.keys.remove(&code); }
                    if pressed && !event.repeat && code == KeyCode::F12 { crate::fps70::request_shot(); return; } // settings70: F12 screenshot
                    if pressed && !event.repeat && st.sr2_key55(code) { return; } // sr2play55: V/F1 fly, C first person, creator keys
                    if pressed && code == KeyCode::Escape { st.set_capture(false); }
                    return;
                }
                // adopt1: menu keys go to the frontend
                if st.frontend.open() {
                    if st.frontend.map_key(code, event.state == ElementState::Pressed) { st.keys.clear(); return; } // pause28: pause map pan / filter keys
                    // creator6: the creator reads keys itself (Q/E tabs, R randomize, Y start, Z/C rotate ...)
                    if st.frontend.screen == crate::frontend::Screen::Creator && event.state == ElementState::Pressed {
                        if let Some(c) = st.frontend.creator.as_mut() {
                            match c.key(code) {
                                crate::creator::CreatorExit::Start => {
                                    let look = c.look().clone();
                                    st.frontend.enter_game(); // creator7: also sets in_game (was screen = InGame)
                                    st.menu_action(crate::frontend::Action::StartGame(Some(look)), self.assets.packs_dir.as_deref());
                                }
                                crate::creator::CreatorExit::Quit => {
                                    st.frontend.screen = crate::frontend::Screen::Main;
                                    st.entities.set_showcase(None);
                                    st.camera.fov_y_deg = FlyCamera::default().fov_y_deg;
                                }
                                crate::creator::CreatorExit::None => {}
                            }
                        }
                        st.keys.clear();
                        return;
                    }
                    if event.state == ElementState::Pressed && st.frontend.mp3_typing() && !matches!(code, KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Escape) { // play180: playlist name
                        if code == KeyCode::Backspace { st.frontend.mp3_erase(); } else if let Some(t) = event.text { st.frontend.mp3_type(&t); }
                        st.keys.clear();
                        return;
                    }
                    if event.state == ElementState::Pressed {
                        if let Some(k) = crate::frontend::MenuKey::from_key(code) {
                            crate::sfx::menu_key(k); // audio12: SYS_MENU_* clicks
                            let a = st.frontend.key(k);
                            if st.menu_action(a, self.assets.packs_dir.as_deref()) {
                                el.exit();
                            }
                        }
                    }
                    st.keys.clear();
                    return;
                }
                if pressed && st.shops.menu_open() { crate::store_mouse178::keys_used(); } // ui178
                if pressed && crate::shops::surgeon143::editing() { st.shops.key(code, &mut st.combat); st.keys.insert(code); return; } // cam143: surgeon pages (repeats move sliders)
                if crate::replay170::key(code, pressed, event.repeat) { if crate::replay170::editing() { st.keys.clear(); st.lmb = false; st.rmb = false; } return; } // dir170 (#309): F9 record, F7 editor, editor keys
                if pressed && !event.repeat && code == KeyCode::F10 /* trainer184: Shift+F10 gets here, F10 alone opens the trainer (or leaves the director) */ { crate::director::toggle(&st.camera); st.keys.clear(); st.lmb = false; st.rmb = false; if !crate::director::on() { st.window.set_title("Stilwater"); } return; } // director70
                if crate::director::on() { // director70: the game never sees director keys
                    if pressed && !event.repeat && code == KeyCode::Escape { crate::director::off(); st.window.set_title("Stilwater"); return; }
                    if pressed && !event.repeat && code == KeyCode::F12 { crate::fps70::request_shot(); return; }
                    if crate::director::key(code, pressed, event.repeat) { return; }
                }
                if event.state == ElementState::Pressed {
                    if crate::item168::on() && st.player.active && st.combat.wheel.held && let Some(d) = crate::item168::arrow_dir(code) { // wheel168 (#307): arrows pick the item while Q holds the radial (no emote / walk)
                        if !event.repeat { st.combat.item_press168(d); }
                        return;
                    }
                    if !event.repeat {
                        match code {
                            // combat: number keys and R are weapon keys in walk mode
                            KeyCode::KeyE if st.player.active && crate::phone188::try_answer() => {} // phone188: a ringing phone owns the button
                            KeyCode::KeyE if st.player.active && !st.player.in_vehicle() && { let p = st.player.position(); st.combat.pickup_take125(p) } => {} // loot125 #133: retail HUD_PICK_UP_MESSAGE action key takes the weapon on the ground
                            KeyCode::KeyE if st.player.active && !st.player.in_vehicle() && st.door_prompt115.is_some() && { let p = st.player.position(); st.doors.open115(p) } => { st.door_prompt115 = None; } // door115: action key opens the door
                            _ if st.player.active && !st.player.in_vehicle() && st.shops.key(code, &mut st.combat) => {} // play2: stores
                            KeyCode::F5 | KeyCode::F8 => st.quick_save_load(code == KeyCode::F5), // play2: quicksave / quickload
                            _ if st.player.active && !st.player.in_vehicle() && st.combat_in.key(code) => {}
                            KeyCode::KeyQ | KeyCode::KeyE if crate::sfx::audio33_on() && st.player.active && st.player.in_vehicle() && !(code == KeyCode::KeyQ && crate::combat::wheel126_on()) => crate::sfx::radio_key(code == KeyCode::KeyE), // audio33: Q/E = previous/next station in a car (mission126 WHEEL126: Q = on release, below)
                            KeyCode::Escape => {
                                // menu6: Esc = pause menu (as START on the 360)
                                st.set_capture(false);
                                st.frontend.pause();
                                st.keys.clear();
                                st.lmb = false;
                                st.rmb = false;
                            }
                            KeyCode::Tab => {
                                let c = !st.captured;
                                st.set_capture(c);
                            }
                            KeyCode::KeyV => st.player.toggle(&st.camera), // phys: walk mode
                            KeyCode::ArrowLeft | KeyCode::ArrowRight if st.emote165_ok() => st.emote165(code), // pers165 EMOTEKEY165: Left = taunt, Right = compliment
                            KeyCode::KeyB | KeyCode::KeyN if crate::pers159::on() && !crate::pers159::emotekey165_on() && st.player.active && !st.player.in_vehicle() => crate::pers159::trigger(code == KeyCode::KeyN), // pers159: taunt / compliment (pers165: only with EMOTEKEY165=0)
                            KeyCode::F1 => crate::fps70::request_cycle(), // settings70: F1 = FPS counter Off -> FPS -> Detailed (V = walk mode)
                            KeyCode::KeyH if crate::hud::hud107_on() => st.frontend.options.show_hud = !st.frontend.options.show_hud, // hud107: H flips the Options HUD row (a bare toggle was undone next frame)
                            KeyCode::KeyH => st.hud.toggle(&mut st.renderer), // hud: show/hide HUD
                            KeyCode::KeyP => {
                                st.mods176_info(); // mods176: modder tools (nothing without a modinfo/ folder)
                                let c = &st.camera;
                                log::info!(
                                    "camera: --pos {:.1} {:.1} {:.1} --look {:.1} {:.1}",
                                    c.pos.x,
                                    c.pos.y,
                                    c.pos.z,
                                    c.yaw_deg,
                                    c.pitch_deg
                                );
                            }
                            KeyCode::KeyT => {
                                let back = st.keys.contains(&KeyCode::ShiftLeft) || st.keys.contains(&KeyCode::ShiftRight);
                                st.step_time(if back { -1.0 } else { 1.0 });
                            }
                            KeyCode::KeyK => {
                                // world2: sun shadow maps on / off
                                let on = st.renderer.toggle_shadows();
                                log::info!("sun shadows {}", if on { "on" } else { "off" });
                            }
                            KeyCode::KeyR => {
                                let (args, assets) = (self.args.clone(), self.assets.clone());
                                st.reload(&args, &assets);
                            }
                            KeyCode::KeyF if st.player.active => { crate::veh_enter::toggle_nearest53(&mut st.drive, &mut st.bikes, &mut st.helis, &st.player) /* cars53: nearest vehicle, no spawn (old chain inside: heli47 / bike42) */ } // drive: get in / out // bike42: bike in reach first
                            KeyCode::Period => crate::sfx::radio_key(true), // audio14: next radio station
                            KeyCode::Comma => crate::sfx::radio_key(false), // audio14: previous radio station
                            KeyCode::KeyF => {
                                st.fog_on = !st.fog_on;
                                if st.fog_on {
                                    apply_fog(&mut st.renderer, &self.args);
                                } else {
                                    crate::look::disable_fog(&mut st.renderer);
                                }
                            }
                            _ => {}
                        }
                    }
                    st.keys.insert(code);
                } else {
                    // mission126 #138 WHEEL126: in a car a Q TAP is still the previous radio station (on release, the radial did not open);
                    // holding Q opens the weapon radial like on foot.
                    if code == KeyCode::KeyQ && crate::combat::wheel126_on() && crate::sfx::audio33_on() && st.player.active && st.player.in_vehicle() && st.keys.contains(&code) && !st.combat.wheel.open {
                        crate::sfx::radio_key(false);
                    }
                    st.keys.remove(&code);
                }
            }
            // mouse63: retail SR2 creator screen: free cursor, hover/click rows + tabs, drag = rotate, wheel = zoom
            WindowEvent::CursorMoved { position, .. } if !st.console.open && !st.gamesel56_paused() && st.sr2.as_ref().is_some_and(|m| m.creator.as_ref().is_some_and(|c| c.mouse63())) => {
                if st.captured { st.set_capture(false); }
                if let Some(c) = st.sr2.as_mut().and_then(|m| m.creator.as_mut()) { c.mouse_move63(position.x as f32, position.y as f32); }
            }
            WindowEvent::MouseInput {state, button, ..} if !st.console.open && !st.gamesel56_paused() && st.sr2.as_ref().is_some_and(|m| m.creator.as_ref().is_some_and(|c| c.mouse63())) => {
                if st.captured { st.set_capture(false); }
                let left = match button { MouseButton::Left => Some(true), MouseButton::Right => Some(false), _ => None };
                if let Some(left) = left && let Some(c) = st.sr2.as_mut().and_then(|m| m.creator.as_mut()) { c.mouse_button63(left, state == ElementState::Pressed); }
            }
            WindowEvent::MouseWheel { delta, .. } if !st.console.open && !st.gamesel56_paused() && st.sr2.as_ref().is_some_and(|m| m.creator.as_ref().is_some_and(|c| c.mouse63())) => {
                let steps = match delta { MouseScrollDelta::LineDelta(_, y) => y, MouseScrollDelta::PixelDelta(p) => (p.y / 40.0) as f32 };
                if let Some(c) = st.sr2.as_mut().and_then(|m| m.creator.as_mut()) { c.wheel63(steps); }
            }
            WindowEvent::MouseInput {state, button, ..} if st.sr2.is_some() && !st.console.open && !st.gamesel56_paused() => { // gamesel56: paused = menu mouse
                st.sr2_button84(button, state == ElementState::Pressed); // wheel84: shared with QA clicks
            }
            WindowEvent::MouseWheel { delta, .. } if st.sr2.is_some() && !st.console.open && !st.gamesel56_paused() => { // sr2play55: fly speed
                let steps = match delta { MouseScrollDelta::LineDelta(_, y) => y, MouseScrollDelta::PixelDelta(p) => (p.y / 40.0) as f32 };
                if let Some(map) = st.sr2.as_mut() { map.wheel(steps); }
            }
            WindowEvent::MouseInput { .. } | WindowEvent::MouseWheel { .. } | WindowEvent::CursorMoved { .. }
                if st.console.open || (st.sr2.is_some() && !st.gamesel56_paused()) => {} // gamesel56
            // cam143: surgeon pages + store camera zoom
            WindowEvent::CursorMoved { position, .. } if crate::shops::surgeon143::editing() && !st.frontend.open() => crate::shops::surgeon143::mouse_move(position.x as f32, position.y as f32),
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } if crate::shops::surgeon143::editing() && !st.frontend.open() => {
                if state == ElementState::Pressed { st.lmb = !st.shops.surgeon_click143(&mut st.combat); } else { st.lmb = false; crate::shops::surgeon143::mouse_up(); }
            }
            // ui178 STOREMOUSE178: the cursor in the store lists
            WindowEvent::CursorMoved { position, .. } if st.store_mouse178() => {
                if !st.lmb && !st.rmb { crate::store_mouse178::moved(&mut st.shops, &mut st.combat, position.x as f32, position.y as f32); }
            }
            WindowEvent::MouseInput { state, button, .. } if st.store_mouse178() && matches!(button, MouseButton::Left | MouseButton::Right) => {
                let down = state == ElementState::Pressed;
                if button == MouseButton::Right { st.rmb = down; }
                else { st.lmb = down && !crate::store_mouse178::click(&mut st.shops, &mut st.combat); }
            }
            WindowEvent::MouseWheel { delta, .. } if !st.frontend.open() && st.shops.menu_open() && crate::shops::store_cam143::on() => {
                let y = match delta { MouseScrollDelta::LineDelta(_, y) => y, MouseScrollDelta::PixelDelta(p) => (p.y / 40.0) as f32 };
                if !(st.store_mouse178() && crate::store_mouse178::wheel(&mut st.shops, &mut st.combat, y)) { st.shops.cam_mouse143(0.0, y); } // ui178
            }
            // menu6: the mouse in the menus
            WindowEvent::CursorMoved { position, .. } => {
                if crate::sr2_audio180::mouse_move(position.x as f32, position.y as f32) { return; } // play180: SR2 AUDIO tab
                if st.frontend.open() {
                    st.frontend.mouse_move(position.x as f32, position.y as f32);
                    // creator7: hover / slider drag in the creator
                    if let Some(c) = st.frontend.creator.as_mut().filter(|_| st.frontend.screen == crate::frontend::Screen::Creator) {
                        c.mouse_move(position.x as f32, position.y as f32);
                    }
                }
            }
            WindowEvent::MouseInput { state, button, .. } if crate::sr2_audio180::is_open() => { if state == ElementState::Pressed && matches!(button, MouseButton::Left | MouseButton::Right) { crate::sr2_audio180::click(button == MouseButton::Left); } } // play180
            WindowEvent::MouseInput { state, button, .. } if st.frontend.open() => {
                // creator7: left click on the creator's tabs / rows / sliders / hints / YES-NO
                let mut ui_hit = false;
                if st.frontend.screen == crate::frontend::Screen::Creator && button == MouseButton::Left {
                    let mut exit = crate::creator::CreatorExit::None;
                    if let Some(c) = st.frontend.creator.as_mut() {
                        if state == ElementState::Pressed {
                            (ui_hit, exit) = c.mouse_down();
                        } else {
                            c.mouse_up();
                        }
                    }
                    st.creator7_exit(exit, self.assets.packs_dir.as_deref());
                }
                if state == ElementState::Released && button == MouseButton::Left { st.frontend.mouse_up(); } // pause28: map drag end / click = waypoint
                if state == ElementState::Pressed {
                    let a = match button {
                        MouseButton::Left => st.frontend.click(),
                        MouseButton::Right => st.frontend.right_click(),
                        _ => crate::frontend::Action::None,
                    };
                    if st.menu_action(a, self.assets.packs_dir.as_deref()) {
                        el.exit();
                    }
                }
                // coord7: in the creator a held button drags (orbit) until release
                let held = state == ElementState::Pressed && st.frontend.screen == crate::frontend::Screen::Creator && !ui_hit; // creator7: !ui_hit
                match button {
                    MouseButton::Left => st.lmb = held,
                    MouseButton::Right => st.rmb = held,
                    _ => {}
                }
            }
            WindowEvent::MouseWheel { delta, .. } if crate::replay170::editing() && !st.frontend.open() => { crate::replay170::wheel(match delta { MouseScrollDelta::LineDelta(_, y) => y, MouseScrollDelta::PixelDelta(p) => (p.y / 40.0) as f32 }); } // dir170
            WindowEvent::MouseWheel { delta, .. } if crate::director::on() && !st.frontend.open() => { crate::director::wheel(match delta { MouseScrollDelta::LineDelta(_, y) => y, MouseScrollDelta::PixelDelta(p) => (p.y / 40.0) as f32 }); } // director70: wheel = FOV
            WindowEvent::MouseWheel { delta, .. } if st.frontend.open() => {
                let steps = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => (p.y / 40.0) as f32,
                };
                if crate::sr2_audio180::wheel(steps) { return; } // play180
                if st.frontend.screen == crate::frontend::Screen::Creator {
                    if let Some(c) = st.frontend.creator.as_mut() {
                        c.zoom(steps); // coord7: wheel zooms the creator
                    }
                } else {
                    st.frontend.wheel(steps);
                }
            }
            WindowEvent::MouseInput { state, button, .. } => match button {
                MouseButton::Right => {
                    st.rmb = state == ElementState::Pressed;
                    if st.rmb {
                        st.combat_in.alt_pressed = true; // melee16: unarmed secondary attack
                    }
                }
                MouseButton::Middle if state == ElementState::Pressed => st.combat_in.special_pressed = true, // melee16: kick
                MouseButton::Back | MouseButton::Forward => crate::gunwhip121::mouse_side(button == MouseButton::Forward, state == ElementState::Pressed), // play121: Mouse4/5 aim binding
                MouseButton::Left => {
                    // combat: left button fires in walk mode (and captures the mouse)
                    st.lmb = state == ElementState::Pressed;
                    if st.lmb {
                        st.combat_in.fire_pressed = true;
                        if !st.captured && !st.frontend.open() { // creator6: no capture in menus (drag rotates the creator body)
                            st.set_capture(true);
                        }
                    }
                }
                _ => {}
            },
            WindowEvent::MouseWheel { delta, .. } => {
                let steps = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => (p.y / 40.0) as f32,
                };
                if let Some(c) = st.frontend.creator.as_mut().filter(|_| st.frontend.screen == crate::frontend::Screen::Creator) {
                    c.zoom(steps); // creator6
                } else if st.player.active && !st.player.in_vehicle() {
                    st.combat_in.wheel += steps; // combat: switch weapons
                } else {
                    st.camera.speed = (st.camera.speed * 1.25f32.powf(steps)).clamp(0.5, 2000.0);
                }
            }
            WindowEvent::RedrawRequested => {
                let args = self.args.clone();
                st.frame(&args);
                if st.flow_done || st.flow_failed.is_some() {
                    if let Some(e) = st.flow_failed.take() { self.error = Some(anyhow!("flow-test FAILED: {e}")); }
                    el.exit();
                }
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _el: &ActiveEventLoop, _id: DeviceId, event: DeviceEvent) {
        let Some(st) = self.state.as_mut() else { return };
        if st.console.open || trainer184::open() { return; } // trainer184: the mouse belongs to the menu
        if st.sr2.is_some() {
            if let DeviceEvent::MouseMotion { delta } = event && st.captured && crate::sr2_map64::mouse98(delta.0 as f32, delta.1 as f32, false) { return; } // map98: open M map pans with the mouse (user OK 2026-12-07)
            if let DeviceEvent::MouseMotion { delta } = event && st.captured { st.sr2_mouse84(delta.0, delta.1); } // wheel84: one handler for real + QA mouse
            return;
        }
        if crate::replay170::editing() { if let DeviceEvent::MouseMotion { delta } = event && st.captured { let o = st.frontend.options; crate::replay170::mouse(delta.0 as f32, delta.1 as f32, o.sensitivity, o.invert_look); } return; } // dir170
        if crate::director::on() { if let DeviceEvent::MouseMotion { delta } = event && st.captured { let o = st.frontend.options; crate::director::mouse(delta.0 as f32, delta.1 as f32, o.sensitivity, o.invert_look); } return; } // director70
        if let DeviceEvent::MouseMotion { delta } = event
            && delta.0.abs() + delta.1.abs() > 3.0
        {
            crate::input_device::note_kbm(); // pad27: a real mouse move (not jitter) -> keyboard glyphs
        }
        if let DeviceEvent::MouseMotion { delta } = event
            && st.frontend.screen == crate::frontend::Screen::Creator
            && (st.rmb || st.lmb)
        {
            if let Some(c) = st.frontend.creator.as_mut() {
                c.orbit(delta.0 as f32, delta.1 as f32); // creator6: drag = rotate
            }
            return;
        }
        if let DeviceEvent::MouseMotion { delta } = event
            && st.combat.wheel.grabs_mouse()
        {
            st.combat.wheel.mouse(delta.0 as f32, delta.1 as f32); // wheel20: mouse aims the radial, camera holds still
            return;
        }
        if let DeviceEvent::MouseMotion { delta } = event
            && !st.frontend.open() && st.shops.menu_open() && crate::shops::store_cam143::on()
        {
            if st.rmb || (st.lmb && !st.captured) || (st.captured && !crate::shops::surgeon143::editing()) { st.shops.cam_mouse143(delta.0 as f32, 0.0); } // cam143: drag / captured mouse turns the player
            return;
        }
        if let DeviceEvent::MouseMotion { delta } = event
            && (st.rmb || st.captured)
        {
            // adopt1: Options sensitivity / invert look
            let o = st.frontend.options;
            let k = if st.player.active { crate::camera_follow::MOUSE_DEG_PER_PIXEL } else { MOUSE_DEG_PER_PIXEL } * o.sensitivity; // move6: SR1 PC mouse in walk mode
            st.camera.rotate(-delta.0 as f32 * k, -delta.1 as f32 * k * if o.invert_look { -1.0 } else { 1.0 });
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        // flow11: --flow-test uses a hidden window; Windows never sends RedrawRequested to a hidden
        // window, so drive the frame directly from here (job flow11_1 hung forever otherwise).
        if self.args.flow_test {
            let args = self.args.clone();
            if let Some(st) = self.state.as_mut() {
                st.frame(&args);
                if st.flow_done || st.flow_failed.is_some() {
                    if let Some(e) = st.flow_failed.take() { self.error = Some(anyhow!("flow-test FAILED: {e}")); }
                    el.exit();
                }
            }
            return;
        }
        if let Some(st) = &self.state {
            st.window.request_redraw();
        }
    }
}

/// gfxmenu64: the SR2 gameplay view with the menu Field of View offset (not in cutscenes / the creator).
fn sr2_view64(map: &crate::sr2_map::WalkMap) -> sr_render::View {
    let mut v = map.camera.view(NEAR, FAR);
    if crate::options::gfxmenu64_on() && map.cutscene.is_none() && map.creator.is_none() {
        v.fov_y_deg = (v.fov_y_deg + crate::options::gfx().fov_offset()).clamp(20.0, 120.0);
    }
    v
}

/// gfx53: frame cap = --fps / STILWATER_FPS when given, else the menu Frame Limit (default Off = uncapped).
fn gfx53_cap(args: &Args, g: &crate::options::GfxSettings) -> f32 {
    let cap = crate::frame_pace::cap_from(args.fps);
    if cap > 0.0 || !crate::options::gfx53_on() { cap } else { g.fps_cap() }
}

/// gfx53: drop instances[from..] farther than `max` m from `eye` (draw distance menu rows; INFINITY = keep all).
fn gfx53_cull(instances: &mut Vec<sr_render::EntityInstance<'_>>, from: usize, eye: glam::Vec3, max: f32) {
    if !max.is_finite() || from >= instances.len() { return; }
    let m2 = max * max;
    let tail = instances.split_off(from);
    instances.extend(tail.into_iter().filter(|i| i.transform.w_axis.truncate().distance_squared(eye) <= m2));
}

// play2: saves glue (F5 quicksave, F8 quickload, crib saves, mission progress).
impl Running {
    /// gfx53: push changed Graphics-menu values to the engine (live rows only; MSAA / shadow map size need a restart).
    fn apply_gfx53(&mut self, args: &Args) {
        if !crate::options::gfx53_on() { return; }
        let (mut g, a) = (self.frontend.options.gfx, self.gfx53_applied);
        g.sr2 = self.sr2.is_some() || self.frontend.gfx_edit_sr2(); // fxmenu64: the running game's look (main-menu VISUALS: the edited one)
        if g == a { return; }
        if g.window != a.window {
            use winit::window::Fullscreen;
            let fs = match g.window {
                0 => None,
                1 => Some(Fullscreen::Borderless(None)),
                _ => self.window.current_monitor()
                    .and_then(|m| m.video_modes().max_by_key(|v| (v.size().width as u64 * v.size().height as u64, v.refresh_rate_millihertz())))
                    .map(Fullscreen::Exclusive)
                    .or(Some(Fullscreen::Borderless(None))),
            };
            self.window.set_fullscreen(fs);
        }
        let vsync = g.vsync || !args.no_vsync;
        if g.vsync != a.vsync { self.renderer.set_vsync(vsync); }
        if g.vsync != a.vsync || g.fps_limit != a.fps_limit {
            let hz = self.window.current_monitor().and_then(|m| m.refresh_rate_millihertz()).map(|mhz| mhz as f32 / 1000.0);
            self.pace = crate::frame_pace::Pacer::new(gfx53_cap(args, &g), vsync, hz);
        }
        if g.shadows_on() != a.shadows_on() { self.renderer.set_shadows_enabled(g.shadows_on()); }
        if g.shadow_dist != a.shadow_dist { self.renderer.set_shadow_distance(g.shadow_distance()); }
        if g.traffic != a.traffic { self.traffic.director.config.density_scale = g.traffic_scale(); }
        if g.draw_world != a.draw_world {
            self.world.radius = g.world_radius();
            self.renderer.detail_cull = g.world_detail();
        }
        if g.post_differs(&a) { // gfx53 x look53: post rows -> Renderer::set_post (no-op without the HDR target)
            let p = g.post_settings(self.renderer.post());
            self.renderer.set_post(p);
            log::info!("gfx53 post: {p:?} (available {})", self.renderer.post_available());
        }
        log::info!("gfx53 apply: {g:?}");
        self.gfx53_applied = g;
    }

    // s10-merge_menu: apply persisted display/minimap options and request live resize.
    /// settings70: F1 (SR1 / SR2) cycles Graphics > FPS Counter Off -> FPS -> Detailed (saved); frame timing for the overlay.
    fn fps70_frame(&mut self) {
        crate::fps70::tick();
        if let Some((qw, qh)) = crate::tweak70::take_qa_size88() { let r = self.window.request_inner_size(PhysicalSize::new(qw, qh)); log::info!("hud88 QA: window resize request {qw}x{qh} -> {r:?}"); } // hud88
        if crate::tweak70::take_qa_unfocus71() { // settings71: QA stand-in for WindowEvent::Focused(false) (same rule)
            if crate::tweak70::b("pause_focus") && !self.frontend.open() && (self.frontend.in_game || self.sr2.as_ref().is_some_and(|m| m.creator.is_none() && m.cutscene.is_none())) { self.frontend.pause(); log::info!("settings70: focus lost -> pause menu (QA)"); } else { log::info!("settings71: QA unfocus - no pause (row off or menu open)"); }
        }
        if crate::fps70::take_cycle() {
            let o = &mut self.frontend.options;
            o.gfx.fps_counter = (o.gfx.fps_counter + 1) % crate::options::FPS_COUNTER_LABELS.len() as u8;
            o.save();
            log::info!("settings70: F1 FPS counter -> {}", crate::options::FPS_COUNTER_LABELS[o.gfx.fps_counter as usize]);
        }
    }

    fn apply_menu_options(&mut self) {
        crate::options::apply(&mut self.renderer, &mut self.hud.hud, &self.frontend.options);
        let selected = self.frontend.options.resolution;
        if selected == self.applied_resolution {
            return;
        }
        let size = crate::frontend::resolution_size(selected, self.startup_size);
        if size.0 > 0 && size.1 > 0 {
            let _ = self.window.request_inner_size(PhysicalSize::new(size.0, size.1));
            self.applied_resolution = selected;
        }
    }

    fn quick_save_load(&mut self, save: bool) {
        if save {
            if !self.player.active || self.combat.ctl.health.health.is_dead() {
                return;
            }
            let g = self.saves.snapshot(&self.player, &self.combat, &self.shops, self.look.hour, crate::savefile::SaveSource::PauseMenu);
            match self.saves.save_quick(&g) {
                Ok(p) => self.shops.say(format!("Quicksaved ({})", p.display())),
                Err(e) => self.shops.say(format!("Quicksave failed: {e:#}")),
            }
        } else {
            match self.saves.load_quick() {
                Ok(g) => {
                    self.trainer184_reset("quickload"); // trainer184
                    self.before_load178();
                    let h = self.saves.apply(&g, &mut self.player, &mut self.camera, &mut self.combat, &mut self.shops);
                    crate::sr1fix57::arm_after_load(&mut self.mission, self.cs_packs.clone(), &self.saves.missions_done); // sr1fix57 NEXTMIS57
                    self.look.hour = h;
                    crate::look::set_time(&mut self.renderer, &self.look.tod, h);
                    // creator11: quickload restores the saved creator body as well as gameplay state.
                    if let Some(text) = self.saves.look_to_apply.take() {
                        match crate::creator::PlayerLook::from_text(&text) {
                            Ok(l) => self.entities.restore_player_look(&l, &text),
                            Err(e) => log::warn!("quickload: player look: {e:?}"),
                        }
                    }
                    self.shops.say("Quickloaded");
                }
                Err(e) => self.shops.say(format!("No quicksave: {e:#}")),
            }
        }
    }

    /// ui178 SAVE178: quickload does what LOAD GAME does before the state is replaced: out of the car, running mission / activity
    /// cancelled, death sequence ended. Default OFF = old (none of it).
    fn before_load178(&mut self) {
        if !crate::save178::on() { return; }
        if self.drive.driving() {
            self.drive.cancel_seq33(&mut self.player);
            self.drive.exit(&mut self.player);
        }
        if !self.player.active { self.player.toggle(&self.camera); }
        self.death33.reset178(&mut self.ragdolls);
        if sr1_newgame105::on() { self.newgame105_before_load(); }
    }

    fn play2_saves(&mut self, dt: f32) {
        self.saves.play_time += dt as f64;
        self.saves.tick178(dt, &self.player, &mut self.combat, &self.shops, self.look.hour); // ui178 SAVE178
        if std::mem::take(&mut self.shops.save_request) {
            let g = self.saves.snapshot(&self.player, &self.combat, &self.shops, self.look.hour, crate::savefile::SaveSource::Crib);
            if let Err(e) = self.saves.save_slot(crate::saves::CRIB_SLOT, &g) {
                self.shops.say(format!("Save failed: {e:#}"));
            }
        }
        if self.mission.outcome() == Some(crate::mission::script::Outcome::Success) && self.mission.name() != crate::activity145::ID { // act145: an activity is not a story mission
            // map30: record the mission that actually succeeded (saves.mission_id is only the
            // --mission arg, default lc01: tss01 used to be saved as 'lc01'). MAP30=0 = old.
            let id = if crate::radar_pois::map30_on() { self.mission.name().to_ascii_lowercase() } else { self.saves.mission_id.clone() };
            if !self.saves.missions_done.contains(&id) {
                log::info!("saves: mission {id} completed");
                self.saves.missions_done.push(id);
            }
        }
    }
}

// menu6: frontend glue (menu backdrop, load / save from the menus).
impl Running {
    /// creator7: the creator asked to start the game / quit (mouse path; keys do the same inline).
    fn creator7_exit(&mut self, exit: crate::creator::CreatorExit, packs_dir: Option<&std::path::Path>) {
        match exit {
            crate::creator::CreatorExit::Start => {
                let Some(look) = self.frontend.creator.as_ref().map(|c| c.look().clone()) else { return };
                self.frontend.enter_game(); // creator7: screen InGame + in_game
                self.menu_action(crate::frontend::Action::StartGame(Some(look)), packs_dir);
            }
            crate::creator::CreatorExit::Quit => {
                self.keys.clear(); // flow11 (s11-rev_flow P1): fresh input boundary at a screen transition
                self.lmb = false;
                self.rmb = false;
                self.combat_in = Default::default();
                self.set_capture(false);
                self.frontend.screen = crate::frontend::Screen::Main;
                crate::creator::scene_leave(&mut self.renderer); // creator11
                self.entities.set_showcase(None);
                self.camera.fov_y_deg = FlyCamera::default().fov_y_deg;
            }
            crate::creator::CreatorExit::None => {}
        }
    }

    /// cam143 #235: plastic surgeon: open the pages, preview on the player, keep / restore the look.
    fn surgeon_frame143(&mut self) {
        // cam143 QA: STILWATER_CAM143_QA_F5F8="<save s>,<load s>" after the start = quicksave / quickload (saves beside the job's exe)
        if let Ok(v) = std::env::var("STILWATER_CAM143_QA_F5F8") {
            static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
            static STEP: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let t = T0.get_or_init(std::time::Instant::now).elapsed().as_secs_f32();
            let n = STEP.load(std::sync::atomic::Ordering::Relaxed);
            if v.split(',').nth(n).and_then(|x| x.trim().parse::<f32>().ok()).is_some_and(|at| t >= at) {
                STEP.store(n + 1, std::sync::atomic::Ordering::Relaxed);
                log::info!("cam143 qa: quick {} look {:?}", if n == 0 { "save" } else { "load" }, self.saves.player_look);
                self.quick_save_load(n == 0);
                log::info!("cam143 qa: look after {:?}", self.saves.player_look);
            }
        }
        // gang176 QA: STILWATER_SHOP176_QA_LOAD=<s> = quickload once, <s> after the start (a save of an earlier run)
        if let Some(at) = std::env::var("STILWATER_SHOP176_QA_LOAD").ok().and_then(|v| v.trim().parse::<f32>().ok()) {
            static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
            static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if T0.get_or_init(std::time::Instant::now).elapsed().as_secs_f32() >= at && !DONE.swap(true, std::sync::atomic::Ordering::Relaxed) { self.quick_save_load(false); log::info!("gang176 qa: loaded, look {:?}", self.saves.player_look); }
        }
        let was = crate::shops::surgeon143::editing();
        let act = self.shops.surgeon_frame143(&self.saves.player_look, self.entities.look_pending(), self.packs_dir143.as_deref());
        if !was && crate::shops::surgeon143::editing() { self.set_capture(false); self.lmb = false; } // free cursor for the sliders
        match act {
            crate::shops::surgeon143::Act::None => {}
            crate::shops::surgeon143::Act::Show(l) => self.entities.restore_player_look(&l, &self.saves.player_look),
            crate::shops::surgeon143::Act::Done(new) => {
                if let Some(t) = new { self.saves.player_look = t; }
                let text = self.saves.player_look.clone();
                let look = if text.trim().is_empty() { Ok(crate::creator::PlayerLook::default()) } else { crate::creator::PlayerLook::from_text(&text) };
                match look {
                    Ok(l) => self.entities.restore_player_look(&l, &text),
                    Err(e) => log::warn!("surgeon143: look: {e}"),
                }
                self.keys.clear();
            }
        }
    }

    /// While a frontend screen wants the city backdrop: the menu camera and
    /// dusk; the previous time of day comes back when the game starts.
    fn menu6_backdrop(&mut self) {
        if self.frontend.wants_menu_camera() {
            if self.frontend.creator.take().is_some() {
                self.entities.set_showcase(None); // left the creator back to the main menu
                crate::creator::scene_leave(&mut self.renderer); // creator11
            }
            let (p, yaw, pitch) = crate::frontend::MENU_CAMERA;
            self.camera.pos = Vec3::from(p);
            self.camera.yaw_deg = yaw;
            self.camera.pitch_deg = pitch;
            self.camera.fov_y_deg = crate::frontend::MENU_CAMERA_FOV; // menu7: menu projection
            if self.frontend.saved_hour.is_none() {
                self.frontend.saved_hour = Some(self.look.hour);
                self.look.hour = crate::frontend::MENU_HOUR;
                crate::look::set_time(&mut self.renderer, &self.look.tod, self.look.hour);
            }
        } else if !self.frontend.open() {
            if let Some(h) = self.frontend.saved_hour.take() {
                self.look.hour = h;
                if self.sr2.is_some() && crate::sr2_teardown88::take_save_tod88() { log::info!("load88: menu closed over a loaded SR2 save - SR1 menu clock {h:.2} not applied (SR2 save time of day kept)"); } // load88: the SR1 time_of_day table overwrote the SR2 save's lighting
                else if crate::sr2_state89::keep_sr2_clock89(self.sr2.is_some(), h) {} // state89: NEW GAME (and any SR2 game) keeps the SR2 clock + SR2 time_of_day table
                else { crate::look::set_time(&mut self.renderer, &self.look.tod, h); }
            }
        }
    }

    fn menu6_load(&mut self, r: crate::frontend::SaveRef) {
        let g = match r {
            crate::frontend::SaveRef::Quick => self.saves.load_quick(),
            crate::frontend::SaveRef::Slot(s) => self.saves.load_slot(s),
        };
        let g = match g {
            Ok(g) => g,
            Err(e) => {
                self.frontend.say(format!("LOAD FAILED: {e:#}"));
                return;
            }
        };
        self.trainer184_reset("save loaded"); // trainer184
        self.frontend.user_waypoint = None;
        self.entities.set_showcase(None);
        if self.drive.driving() {
            self.drive.exit(&mut self.player); // coord7: leave the car before teleporting
        }
        if !self.player.active {
            self.player.toggle(&self.camera);
        }
        if crate::save178::on() { self.death33.reset178(&mut self.ragdolls); } // ui178 SAVE178
        self.frontend.saved_hour = None; // the save's time of day wins
        if sr1_newgame105::on() { self.newgame105_before_load(); } // newgame105: a running mission is cancelled by a load
        let h = self.saves.apply(&g, &mut self.player, &mut self.camera, &mut self.combat, &mut self.shops);
        crate::sr1fix57::arm_after_load(&mut self.mission, self.cs_packs.clone(), &self.saves.missions_done); // sr1fix57 NEXTMIS57
        self.look.hour = h;
        crate::look::set_time(&mut self.renderer, &self.look.tod, h);
        if !g.player_look.is_empty() {
            match crate::creator::PlayerLook::from_text(&g.player_look) {
                Ok(l) => {
                    self.entities.restore_player_look(&l, &g.player_look);
                    self.saves.player_look = g.player_look.clone();
                }
                Err(e) => log::warn!("load: player look: {e:?}"),
            }
        }
        self.frontend.enter_game();
        crate::load147::arm("save load"); // perf147 LODWAIT147 (#255)
        self.shops.say("Game loaded");
    }

    fn menu6_save(&mut self, slot: u8) {
        if !self.player.active || self.combat.ctl.health.health.is_dead() {
            self.frontend.say("SAVE FAILED");
            return;
        }
        let g = self.saves.snapshot(&self.player, &self.combat, &self.shops, self.frontend.saved_hour.unwrap_or(self.look.hour), crate::savefile::SaveSource::PauseMenu);
        match self.saves.save_slot(slot, &g) {
            Ok(_) => self.frontend.say("Game saved."),
            Err(e) => self.frontend.say(format!("SAVE FAILED: {e:#}")),
        }
        self.frontend.set_saves(crate::frontend::list_saves(&self.saves));
    }
}

/// spawn20: STILWATER_DEMO_CARS=1 brings back the 3 parked demo cars in the normal game.
fn demo_cars() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(demo_cars_raw146); } demo_cars_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn demo_cars_raw146() -> bool {
    std::env::var("STILWATER_DEMO_CARS").is_ok_and(|v| v != "0")
}

/// pause28: true while the in-game pause menu (map, tabs, dialogs) is open and the world is frozen.
/// traffic / peds / anything with its own clock can check this (app.rs already passes them no dt then).
pub static WORLD_PAUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn world_paused() -> bool {
    WORLD_PAUSED.load(std::sync::atomic::Ordering::Relaxed)
}
/// pause28: STILWATER_PAUSE_WORLD=0 (or STILWATER_OLD_PAUSE=1) = old: the city keeps running behind the pause menu.
fn pause28_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PAUSE_WORLD").map_or(true, |v| v != "0") && std::env::var("STILWATER_OLD_PAUSE").map_or(true, |v| v != "1"))
}

/// load30: STILWATER_PRELOAD30=0 = old cutscene loading (load on cutscene_play, 4 s warm-up cap, interior only).
fn preload30() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PRELOAD30").map_or(true, |v| v.trim() != "0"))
}
/// load30: preload the first cutscene when the player is this close to the mission start marker (GUESSED).
const PRELOAD30_RADIUS: f32 = 60.0;
/// load30: black warm-up cap while waiting for actors + exterior detail (was 4 s).
const PRELOAD30_WARM_MAX: f32 = 6.0;

/// coord123 CREATOR123 (#110): bigger chunk upload budget in the player creator (STILWATER_CREATOR123=0 = old 4 ms).
fn creator123_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CREATOR123").map_or(true, |v| v.trim() != "0"))
}

/// coord123 CARPED123 (#97): traffic also brakes for mission actors / foot cops (STILWATER_CARPED123=0 = old, ambient peds only).
fn carped123_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CARPED123").map_or(true, |v| v.trim() != "0"))
}

/// play130 #153: SR1 HUD sprint arc follows the player stamina. STILWATER_STAM130=0 = old (always full).
fn stam130_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_STAM130").map_or(true, |v| v.trim() != "0"))
}

/// coord145: STILWATER_QA_NOFOCUS=1 (set by the agent job runner only): the QA window opens without taking focus or the
/// mouse from the game the USER is playing. Unset = unchanged.
fn qa_nofocus145() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(qa_nofocus145_raw146); } qa_nofocus145_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn qa_nofocus145_raw146() -> bool {
    std::env::var("STILWATER_QA_NOFOCUS").is_ok_and(|v| v.trim() == "1")
}
