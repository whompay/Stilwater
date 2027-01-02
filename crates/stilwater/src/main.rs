// SPDX-License-Identifier: Apache-2.0
//! Stilwater: a Saints Row (2006) engine.
//!
//! Milestone 1: a free camera flying through textured city chunks streamed
//! around the camera. See `docs/sr-render.md` for controls and flags.

mod app;
mod chase152; // npc152 CHASE152 (#278)
mod carvar150; // rend150 CARVAR150: retail car variants (#190 #204)
mod mem147; // perf147 MEM147 diag
mod bigcache176; // world176 BIGCACHE176: reuse of big heap blocks (#314)
mod heap148; // mem148 HEAP148 diag (#259 memory census)
#[global_allocator]
static HEAP148: heap148::Count148 = heap148::Count148; // mem148 (counts only with STILWATER_HEAP148=1)
mod load147; // perf147 LODWAIT147 (#255): black hold until the detail ring is resident
mod skid141; // car141 SKID141: tyre skid marks + smoke (#216)
mod fence135; // climb135 FENCE135: followers climb the fence the player climbed
mod vdmg33; // car33: visible vehicle damage
mod vdmg33_live; // car33: STILWATER_VDMG33_LIVE harness
mod police35_live; // police35: STILWATER_POLICE35_LIVE chase harness
mod col33; // col33: N-worker look-ahead collision streaming + hold ground
mod col33_live; // col33: STILWATER_COL33_LIVE fast-drive streaming QA
mod assets;
mod chunk;
mod far; // far: distant city layer (`_al` chunks)
mod look;
mod player; // phys: walk mode
mod movement; // adopt1: SR1 move state machine
mod move_probe; // move6: clip measurements (tests)
mod camera_follow; // move6: third-person follow camera
mod perf15; // perf15: HITCH logger + STILWATER_PERF_LIVE
mod envc146; // cpu146 ENVCACHE146: cached env switch functions
mod prof70; // perfcpu70: STILWATER_PROF70 per-subsystem CPU frame breakdown + top3() for the F1 overlay
mod frame_pace; // motion12: 60 FPS pacing + retail frame-time clamp
mod move_script; // move6: --move-script scripted input + per-frame log
mod frontend; // adopt1: title / main menu / pause
mod input_device; // pad27: XInput pad + KBM/pad button glyphs
mod ps_pad; // pspad179: DualShock 4 / DualSense over HID
mod ps_glyphs; // pspad179: generated PlayStation button glyphs
mod creator; // adopt1: character creator
mod entities;
mod peds; // peds: ambient pedestrians
mod ped_audio; // vox19: ambient ped voices (retail persona barks) + ped footsteps
mod death33; // death33: player death (ragdoll, YOU'RE SMOKED!, hospital respawn)
mod ragdoll; // rag23: physics ragdolls for knocked-down / killed peds
mod ped_react; // melee17: ped hit reactions + fight-back (retail GML1 clips)
mod menu_life; // s10-menu_life: retail menu ambient life
mod drive; // drive: enter/drive cars
mod hud; // hud: in-game HUD (H)
mod map55; // map55: retail pause map hood overlay + GPS look
mod gps64; // gps64: SR1 radar / GPS retail feel + QA autopilot
mod sr1fix57; // sr1fix57: SR1 leftovers (NEXTMIS57 ...)
mod sr1qa75; // sr1qa75: SR1 car head/tail lights at night (HEAD75)
mod radar_pois; // hud18: retail radar icons (stores, cribs, activities, mission starts)
mod options; // s7-options: runtime option application
mod tweak70; // settings70: tweak registry (ADVANCED menu pages)
mod fps70; // settings70: F1 FPS overlay
mod gfx70; // perfgpu70: tweak70 graphics rows -> sr_render::gfx70
mod combat; // combat: weapons, health, cash, notoriety
mod gang175; // gang175: #264 retail notoriety sender rules + gang fights (s175)
mod gang178; // gang178: gang cars + police patrols (s178)
mod melee; // melee16: retail unarmed melee (melee.xtbl + GML1)
mod sr2_peds; // sr2peds41: SR2 NPC models on ambient peds (STILWATER_SR2PEDS41=1)
mod grab36; // sr2grab36: SR2 grab / human shield (STILWATER_GRAB36=0 = off)
mod melee_live; // melee16: STILWATER_MELEE_LIVE scripted live melee check
mod arsenal; // play2: full SR1 weapon set
mod shops;
mod doors150; // play150: retail door table: icon position + hand / foot per door (#200c, STILWATER_DOORTAB150)
mod mp3player180; // play180: pause-menu audio player (playlists, shuffle, repeat; STILWATER_MP3180)
mod music150; // play150: music store stock + CUSTOM radio station (#236, STILWATER_MUSIC150)
mod store_app143; // app143: retail SR1 clothes / jewelry / tattoo stock // play2: stores + cribs
mod store_ui; // shop30: retail store screen
mod clerks; // shops27: store clerks
mod savefile; // play2: SRS1 save format
mod saves; // play2: save / load glue
mod fx; // combat: gunfire particles
mod blood176; // blood176: Options > Gore, retail blood spray, pools + splats (#262, STILWATER_BLOOD176)
mod mission; // lc01: story missions
mod cutscene; // cutscene9: in-engine mission cutscenes
mod flow_test; // s10-newgame_e2e: scripted new-game smoke flow
mod ped_nav; // npc11: ped navmesh + --ped-check
mod ped_spawn; // spawn20: ped spawn point selection (no water/road/indoor/roof, no pop-in)
mod ped_life; // npc19: ped idle life (retail fidget/talk/phone/react clips)
mod world;
mod night38; // night38: retail street lamps at night (chunk level lights)
mod night169; // night169: NIGHTLIGHT169 real night lights (#308)
mod interiors; // interior9: SR1 interiors (variant chunks streamed by proximity)
mod trees; // world: SpeedTrees placed by the chunks
mod water; // world2: water surfaces (height queries)
mod player55; // player55: retail fall damage + water fx (splash / ripples / swim spray)
mod traffic; // adopt7: ambient road traffic
mod corpse188; // corpse188: killed actors stay down, ragdolls stay out of walls
mod hit178; // fix178 #63: retail melee flinch pick + stagger step
mod keypost177; // fix177 QA only: real key messages to our own window (#149)
mod bugrep176; // fix176 #149: F11 = one-key bug report
mod train176; // fix176 #252: the retail El train
mod heli; // heli47: one flyable SR2 helicopter (STILWATER_HELI47=1)
mod bike; // bike42: SR2 motorcycles (STILWATER_BIKE42=1)
mod bike_traffic; // biketraffic43: motorbikes in traffic (STILWATER_BIKETRAFFIC43=1)
mod bike_snd124; // bike124 (#115): retail SR2 motorbike engine audio (STILWATER_BIKESND124=0 = off)
mod sr2_cars; // sr2cars41: SR2 cars in traffic/parked (STILWATER_SR2CARS41=1)
mod sr2_drivers; // sr2anim44: SR2 NPC drivers in SR2 traffic cars (STILWATER_SR2DRIVERS44=1)
mod sr2_assets;
mod sr2_chunk;
mod sr2_cutscene; // sr2story55: SR2 cutscenes in SR2 mode
mod look71; // look71: character material + cutscene motion fixes
mod sr2_mission; // sr2story55: SR2 mission Lua (tss01)
mod sr2_npc65; // npc65
mod sr2_police66; // npc66: SR2 police / guard AI (STILWATER_NPC66)
mod sr2_civ67; // civ67: SR2 civilian perception + reactions (STILWATER_CIV67)
mod sr2_nav65; // story65: npc move_to pathing (grid A* on static collision)
mod sr2_story64; // story64: SR2 story progression after tss01 (mission table, start markers)
mod sr2_flow61; // flow61: tss01 progression natives + camera-in-head fix
mod sr2_flow62; // flow62: tss01 mission vehicles drawn + boat ride
mod sr2_missionveh65; // veh65: SR2 mission cars as physics cars (STILWATER_MISSIONVEH65)
mod sr2_drivecam77; // cam77: SR2 driving camera, mouse orbit (STILWATER_DRIVECAM77)
mod sr2_traffic77; // traffic77: SR2 ambient traffic + parked cars on the SR2 map (STILWATER_TRAFFIC77)
mod sr2_jack77; // jack77: animated SR2 car enter / exit / car-jack (STILWATER_JACK77)
mod sr2_esc66; // esc66: tss01 escape police response (STILWATER_ESC66)
mod sr2_carfx73; // carfx73: retail engine loops / impacts / exhaust, damage smoke, sparks, light bar cast for SR2 mission cars (STILWATER_CARFX73)
mod sr2_esc67; // esc67: police cars drive the SR2 roads, sirens, SR2 notoriety (STILWATER_ESC67)
mod sr2_mis103; // mis103: retail SR2 gang notoriety natives + HUD rows (STILWATER_MIS103)
mod sr2_sfx61; // sound61: SR2 mission audio (voice lines, foley, emitters, footsteps, combat, doors, UI)
mod sr2_audio67; // audio67: SR2 audio fidelity (personas, bark throttle, grab/throw/fall, UI events; STILWATER_AUDIO67)
mod sr2_audio180; // play180: SR2 pause AUDIO tab = retail Pause_menu_radio (STILWATER_SR2AUDIO180)
mod sr2_radio181; // radio181: SR2 vehicle radio (STILWATER_SR2RADIO181=0 = off)
mod sr2_audio; // sr2audio57: SR2 voice audio (xWMA cutscene dialogue, barks) + cutscene Voice bus
mod sr2_map; // sr2tex42: SR2 textures + materials (load once, GPU cache)
mod sr2_player; // sr2play55: SR2-mode player body + clips
mod fem157; // fem157: SR2 female player body in the SR1 game (creator BODY > Gender)
mod head158; // head158: SR1 HEAD/EYES/HAIR/SKIN pages drive the fem157 female head
mod pers159; // pers159: SR2 PERSONALITY options (walk style) in the SR1 creator
mod store_mouse178; // ui178: mouse in the store screens
mod save178; // ui178 SAVE178: loads give back everything that was saved
mod item168; // wheel168 (#307): retail SR1 item radial (food / drinks / booze / weed) + inventory + drug effects
mod wear158; // wear158: SR1 store / wardrobe clothes on the fem157 female body
mod sr2clothes188; // sr2clothes188: SR2 clothing in the SR1 stores and wardrobe, male and female player
mod sr2_creator; // sr2play55: SR2-mode player creator (F2)
mod sr2_qa55; // sr2play55: STILWATER_SR2_MAP=1 + SR2-mode QA shots
mod sr2_wear; // wear51: SR2 clothes + hair for the player (STILWATER_WEAR50=1)
mod traffic_drivers; // traffic23: drivers in AI cars
mod parked; // crowd22: ambient parked cars at the curbs
mod traffic_live; // traffic18: STILWATER_TRAFFIC_LIVE harness
mod qa_live; // qa19: STILWATER_QA_LIVE independent QA run
mod tss139; // tss139 #195 #194: SEED139 / HIDE139 switches + CAM139 QA harness
mod beat140; // play140 #199: BEAT140 retail melee pacing + STRIP140 inv_item_remove_all
mod veh21_live; // veh21: STILWATER_VEH21_LIVE car collision / driver checks
mod cs_live; // scene21: STILWATER_CS_LIVE live cutscene check
mod sfx; // audio12: game audio runtime (menu, foley, vehicles, ambience)
mod veh_enter; // veh27: vehicle enter/exit sequence + car doors
mod door32_live; // door32: STILWATER_DOOR32_LIVE door tour QA
mod cam37_live; // qa37: STILWATER_CAM37_LIVE camera vs parked car check
mod veh27_live; // veh27: STILWATER_VEH27_LIVE scripted enter/exit check
mod sfx_live; // audio14: --audio-live scripted live audio check
mod audio; // verify9: sound output (cutscene10: enabled)
mod menu_theme189; // theme189: SR1 / SR2 look and music of the main menu
mod menu_movie; // menu11: retail main-menu backdrop movie (baked SR_nite_01.bik)
mod boot_logos; // front14: retail THQ + Volition boot logo movies
mod doors; // doors25: openable world doors
mod sr2fix57; // sr2fix57: SR2 mode visual/UI leftovers
mod sr2creator58; // sr2creator58: SR2 creator scene in the prison ward (STILWATER_SR2PCR58)
mod sr2look58; // sr2look58: SR2 character look (normal/spec, cutscene light set per character)
mod sr2light60; // sr2light60: SR2 character normal/spec + retail light-set receivers (STILWATER_SR2LIGHT60)
mod sr2light62; // light62: retail SR2 prison level lights (STILWATER_LIGHT62)
mod sr2_marker66; // look66: retail SR2 in-world objective markers (STILWATER_MARKER66)
mod sr2_grade86; // grade86: SR2 colour grading - menu rows live in SR2 + retail cutscene grades (STILWATER_GRADE86)
mod sr2_grade90; // grade90: SR2 retail grade persists indoors (creator / ward / int87 interiors), not only in interior cutscenes (STILWATER_GRADE90)
mod sr2look64; // sr2look64: SR2 retail look (TOD-driven bloom/tone map/grade, STILWATER_SR2LOOK64)
mod sr2_vint; // sr2ui59: retail SR2 interface runtime (vint_doc + Lua)
mod sr2_pcr59; // sr2ui59: retail SR2 creator screen (pcr01) on the vint runtime
mod sr2_pose90; // pose90: creator preview body (relaxed stand, walk-style / taunt / voice previews)
mod sr2_pose94; // pose94: player body in retail store screens (customization_categories State + Choose anims), STILWATER_POSE94
mod sr2_lips60; // sr2lips60: SR2 lip sync / facial morph curves (STILWATER_SR2LIPS60)
mod sr2_lip91; // lip91: player mouth moves with creator voice samples (retail lipsync clips, STILWATER_LIP91)
mod sr2_morph60; // sr2morph60: SR2 creator gender blend + eye/voice + regional figures (STILWATER_SR2MORPH60)
mod sr2_hud59; // sr2ui59: retail SR2 HUD + help text + subtitles (hud.vint_doc, hud_msg.vint_doc)
mod sr2_map64; // sr2map64: SR2 pause map + GPS on retail SR2 lanes
mod sr2_probe61; // coord61: session 61 data probes (test-only)
mod sr2_col65; // col65: missing prop colliders (STILWATER_COL65)
mod sr2_coll78; // coll78: invisible collider audit + fixes (STILWATER_COLL78)
mod sr2_cars78; // copnpc78: NPCs vs car bodies (STILWATER_CARS78)
mod sr2_door61; // door61: real doors in SR2 interiors
mod sr2_door65; // door65: doors open on the action key + retail prompt
mod sr2_door93; // door93: SR2 city store doors (STILWATER_DOOR93)
mod sr2_mover67; // story67: SR2 chunk mesh movers (courtyard gate), STILWATER_MOVER67
mod sr2_store67; // next67: tss02 city navs + Sloppy Seconds store, STILWATER_NEXT67
mod sr2_shop87; // shop87: retail SR2 shops (weapons/food/liquor/club/surgeon, prices, cash), STILWATER_SHOP87
mod sr2_store89; // store89: retail SR2 store screens (clothing_store vint/lua) on the vint runtime, STILWATER_STORE89
mod sr2_intlight69; // next69: level lights of every streamed chunk (STILWATER_INTLIGHT69)
mod sr2_look89; // look89: SR2 interior render fixes (STILWATER_LOOK89)
mod sr2_int87; // int87: SR2 store/interior sub-chunks stream with the city (STILWATER_INT87)
mod sr2_clerk89; // clerk89: retail SR2 store clerks behind the counters (STILWATER_CLERK89)
mod sr2_life101; // life101: SR2 outdoor action-node street life (STILWATER_LIFE101)
mod sr2_density101; // dens101: SR2 density / draw-distance API (STILWATER_DENS101)
mod sr2_club96; // club96: retail interior action-node population (Tee'N'Ay strippers / patrons), STILWATER_CLUB96
mod sr2_npc102; // npc102: SR2 gun-NPC bullet flinch (retail weapon-group clips) + ragdoll from the rendered pose (STILWATER_NPC102)
mod sr2_rag91; // rag91: SR2 ped deaths -> physics ragdolls (retail Ragdoll_Force_Shoot / melee impulse; STILWATER_RAG91)
mod sr2_grab89; // grab89: SR2 free-roam street peds = sr2_combat fighters (Ctrl grab / human shield on street peds) (STILWATER_GRAB89)
mod sr2_tss69; // next69: tss03+ natives (objective_text, on_mover_destroyed), STILWATER_TSS69
mod sr2_combat; // sr2combat57: SR2 mode melee combat + NPC AI
mod sr2_gun70; // combat70: SR2 player firearms (STILWATER_GUN70)
mod sr2_weap75; // gun75: SR2 player weapon inventory (STILWATER_WEAP75)
mod sr2_wheel82; // wheel82: SR2 weapon wheel on Q (retail hud.lua radial, STILWATER_WHEEL82)
mod sr2_gun79; // gun79: SR2 player gunfire effects (impacts, splashes, brass, tracers, fire loop, recoil) (STILWATER_GUN79)
mod sr2_gun102; // gun102: SR2 player shotgun + shooting feel vs retail (STILWATER_GUN102)
mod sr2_gun103; // gun103: SR2 player gun feel round 2 (pump brass on the retail eject-brass trigger, auto fire, per-weapon kick/flash) (STILWATER_GUN103)
mod sr2_loot77; // story77: dead NPCs drop their weapon + retail cts +Loot (STILWATER_LOOT77)
mod sr2_cam79; // cam79: SR2 camera while riding a vehicle as a passenger (tss01 boat) (STILWATER_CAM79)
mod sr2_tipped79; // tipped79: exit from flipped cars + player stuck in car bodies (STILWATER_TIPPED79)
mod sr2_water78; // water78: SR2 sea near the player (_al water) + SR2 water material maps (STILWATER_WATERAL78 / WATERMAT78)
mod sr2_sea79; // sea79: tss01 boat chase formation / crews fire / flee + boat swell + wakes (STILWATER_SEA79)
mod sr2_wake79; // wake79: SR2 boat / heli effects: wakes, spray, running lights, rotor wash, wreck fire (STILWATER_WAKE79)
mod sr2_wreck80; // wreck80: destroyed boats / helis stay as burning wrecks (sink / fall + crash) (STILWATER_WRECK80)
mod sr2_crew81; // crew81: dead boat / heli riders thrown out of their seats by the blast, fall into the sea (STILWATER_CREW81)
mod sr2_smoke80; // smoke80: SR2 vehicle damage smoke / fire (flow62 boats / helis) + burn80 API for wreck80 (STILWATER_SMOKE80)
mod sr2_move82; // move82: move / strafe while shooting, smooth aim/fire anim layering (STILWATER_MOVE82)
mod sr2_look81; // look81: SR2 boat / heli retail paint + siren lamps on the drawn hull xform (STILWATER_LOOK81)
mod sr2_dup80; // dup80: retail mission spawning_vehicles(false) stops SR2 ambient traffic (tss01 duplicate car line) (STILWATER_DUP80)
mod sr2_boatmov79; // boatmov79: SR2 mission boats steer along paths + hull bob/pitch/roll (STILWATER_BOATMOV79)
mod sr2_natives83; // next83: shared SR2 mission natives + coverage census test (STILWATER_NEXT83)
mod mods175_lua; // mods175: sandbox for the scripts of mods
mod mods176_obj; // mods176: .obj models for mods
mod mods175; // USER s175: mods/ folder (manifests, choices, active set, limits)
mod bldmod; // USER s160: replace a map building with a custom one (bowling alley)
mod propmod; // USER s160: replacement prop meshes (propmods/*.swpm)
mod bowl161; // s161: bowling alley tools (stock furniture export) + bowling minigame
mod props_dyn; // world27: knockable street props (cars knock over trash cans, shove dumpsters)
mod roadcol54; // roads54: invisible road colliders (scan + STILWATER_ROADCOL54)
mod sr2_city84; // city84: SR2 city render quality (STILWATER_CITY84)
mod sr2_world86; // world86e: retail SR2 half-Lambert world sun (STILWATER_WORLD86)
mod sr2_white87; // white87: Sloppy Seconds white boxes (STILWATER_WHITE87)
mod sr2_flicker95; // flicker95: simplesign wall paint z-fight at Sloppy Seconds (STILWATER_FLICKER95)
mod sr2_sloppy93; // sloppy93: Sloppy Seconds exterior flicker / materials (STILWATER_SLOPPY93)
mod sr2_sky85; // sky85: distant skyline / night windows (STILWATER_SKY85)
mod sr2_boat85; // boat85: mid ring of full city chunks streamed on a worker (STILWATER_BOAT85)
mod sr2_stream86; // stream86: async city streaming, N workers, near ring async (STILWATER_STREAM86)
mod sr2_boatsnd85; // boatsnd85: retail boat / heli engine + water audio in the tss01 boat chase (STILWATER_BOATSND85)
mod sr2_amb87; // amb87: SR2 free-roam world ambience (STILWATER_AMB87)
mod sr2_shoot86; // shoot86: tss01 boat chase - enemy boat / heli crews shoot at the player's yacht (STILWATER_SHOOT86)
mod sr2_yacht86; // yacht86f: tss01 yacht hp + retail GSI damage meter + failure, Carlos damage lines, player combat ready (STILWATER_YACHT86)
mod sr2_buddy86; // buddy86d: SR2 follower / homie (tss01 Carlos): HUD follower slot, follower boards the player's car (STILWATER_BUDDY86)
mod sr2_follow92; // follow92: party members (tss01 Carlos) follow the player on foot like a retail homie (STILWATER_FOLLOW92)
mod sr2_teardown88; // load88: shared SR2 teardown for in-game load / quit to main menu (STILWATER_LOAD88)
mod sr2_state89; // state89: world state reset on NEW GAME / LOAD / quit to menu (clock, notoriety, weapons), STILWATER_STATE89
mod sr2_stuck93; // stuck93: player never inside colliders / softlocked (STILWATER_STUCK93)
mod sr2_prompt95; // prompt95: retail prompt look (probe; drawing in sr2_vint key_imgs95 + sr2_story64 next95)
mod sr2_drive91; // drive91: SR2 player car = retail steering wheel rates + keysteer53 + handling53 (STILWATER_DRIVE91)
mod sr2_tat90; // tat90: tattoos on the player body (strip try-on, QA), STILWATER_TAT90
mod sr2_odd96; // odd96: cutscene slates outside the scene chunks (TSSP02-01 slate_courthouse), STILWATER_ODD96
mod sr2_bottle96; // bottle96: retail cutscene CSEffects (TSSP02-01 bottle smash ctscn_tssp02-01), STILWATER_BOTTLE96
mod mvoice119; // play119 #65: SR1 mission dialogue (audio_play_for_character) playback
mod los188; // los188: walls / cars stop NPC bullets and hide the player
mod phone188; // phone188: phone animation on foot + the ringing phone owns the action button
mod persona128; // play128 #60: retail mission persona overrides (companion run-over / crash lines)
mod voice167; // voice167 #304: retail mission voice table (voice_xbox2 hash lookup), overrides, mission subtitles
mod recruit167; // recruit167 (#305): retail group recruit, max followers, follower portraits, empty slots, whistle
mod fnf120; // play120 #86: Forgive and Forget (drive-through confessional clears notoriety)
mod gunwhip121; // play121 #56: RMB = retail gun melee (pistol-whip), aim -> Z (rebindable)
mod lo119; // world119: retail level_objects rows by chunk level-object type (#48 prop weights)
mod int54; // interior54: interior shells + lights (STILWATER_INT54_SHELL / _LIGHT)
mod police2; // adopt7: police director (Codex police2 / s8-police)
mod police; // adopt7: cops in the exe
mod director; // director70 (#70): F10 director / photo mode
mod replay170; // dir170 (#309): replay recorder + Replay Editor (F9 / Shift+F9 / F7, nothing runs until used; STILWATER_REPLAY170=0 = off)
mod board145; // homie145 BOARD145 (#240 #241 #245): homies walk to the car doors in world space, round props / cars
mod respect176; // act176 (#254): respect price of story missions (default OFF)
mod hijack176; // act176 (#254): SR1 Hijacking (tables)
mod respect178; // act178 (#254): the retail respect meter
mod traffick178; // act178 (#254): SR1 Drug Trafficking (tables)
mod race176; // act176 (#254): SR1 Racing (tables, route)
mod activity145; // act145 (#254): SR1 activities (tables, generated missions, progress)
mod mission_creator; // dev144 (#150): mission creator v1 (director M + 1-7), OFF unless used
mod vehspd127; // drive127 (#122): QA waypoint driver + speed log (STILWATER_VEHSPD127_QA only)
mod devcs129; // coord129 (#172 prep): console "cs ..." plays any cutscene
mod fall153; // life153 (#281): headless fuzz drives on the vk01-area collision (test only)

use anyhow::{Context, Result, anyhow};
use assets::Assets;
use glam::Vec3;
use sr_render::{FlyCamera, Renderer};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use world::{StartHint, World};

pub const NEAR: f32 = 0.25;
pub const FAR: f32 = 5000.0;

const HELP: &str = "\
stilwater - Saints Row (2006) engine, milestone 1 viewer

USAGE: stilwater [options]

Data:
  --packfiles <dir>   folder with *.vpp_xbox2 (default: $SR1_PACKFILES, else an
                      'extracted/packfiles' folder next to/above the exe or cwd)
  --loose <dir>       folder with extracted files (searched before packfiles;
                      may be given several times)
Scene:
  --chunk <name>      load only this chunk (repeatable), e.g. sr_chunk01
  --all-chunks        stream every *.bbchunk_xbox2 (bounds learned by parsing),
                      instead of the exterior city from sr_city.bbcity_xbox2
  --smesh <name>      view one static mesh (e.g. foo.smesh_xbox2) instead of the city
  --radius <m>        streaming radius in metres (default 1500)
Camera:
  --pos <x> <y> <z>   start position
  --look <yaw> <pitch> start orientation in degrees (yaw 0 = -Z, 90 = -X)
  --speed <m/s>       base fly speed (default 30)
Output:
  --screenshot <out.png>  render one frame offscreen (no window), save PNG, exit
  --walk              with --screenshot: drop into walk mode at the camera, wait
                      for the player body (and demo characters/cars), shoot from
                      the third-person camera
  --no-menu           start in the game (no title / main menu); --screenshot and
                      --mission runs never show the menus
  --creator           open the character creator at start (with --screenshot:
                      the same as --menu-shot creator)
  --creator-page <p>  creator tab (presets head eyes hair body skin quit), optionally
                      /group[/adv] or /row, e.g. head/nose/adv, hair/2
  --creator-look <l>  creator look: `preset=black1;slider.fat=1;hair=afro` or a file
  --menu-shot <s>     with --screenshot: draw a frontend screen (title main
                      creator pause options)
  --move-script <f>   with --screenshot: like --walk, then play a scripted input
                      file (see move_script.rs), log every frame to out/<stem>.csv
  --move-demo <s>     with --screenshot: like --walk, then play a move state
                      (idle walk run sprint crouch crouchwalk jump climb swim car)
  --drive             with --screenshot: like --walk, then get into the nearest
                      demo car (or a spawned one) and drive forward 3 s
  --police-demo <n>   adopt7: with --screenshot: --walk, police notoriety n stars,
                      cops spawn and chase 12 s, camera behind the player
  --traffic           adopt7: ambient road traffic (cars on the streets; traffic16: default ON)
  --no-traffic        traffic16: no ambient road traffic (or STILWATER_TRAFFIC=0)
  --traffic-demo      adopt7: with --screenshot: --walk + --traffic, simulate
                      traffic 20 s, camera behind the nearest car
  --wreck-demo <s>    with --screenshot: walk, shoot the nearest parked car
                      into damage stage s (smoke, fire, wreck)
  --shop-demo K       with --screenshot: visit guns, food, liquor, clothing,
                      hair, tattoo, jewelry, or crib
                      (guns, food, crib), open it, buy the first line
  --save-demo         play2: with --screenshot: quicksave, scramble, quickload, compare
  --give W[,W]        play2: start with these weapons (weapons.xtbl names)
  --combat-demo       with --screenshot: like --walk, then aim the pistol at the
                      nearest ped and shoot until it falls, then once more
  --mission <name>    start a story mission at once (default: walk into the
                      mission start marker; only lc01 is wired up). F9 warps to
                      the current waypoint / kill marker, E wrecks equipment,
                      Space/Enter skips the cutscene placeholder
  --mission-shot <stage>  with --screenshot: play lc01 to a stage first:
                      cutscene | start | lab2 | lab3 | end
  --cutscene <name>   cutscene9: with --screenshot: draw cutscene <name> (e.g.
                      lc01_scene01) at --cs-time <s>; without: play it at start
  --cutscene-check    cutscene9: no GPU: load every cutscene, write
                      out/cutscene9_check.csv
  --flow-test         scripted legal -> title -> main -> creator -> tss_intro
                      (skip at 10 s) -> gameplay; writes out/flow_*.png
  --mission-headless <name>  no GPU: run the mission script against a fake
                      world, print the native trace and the result, exit
  --size <w> <h>      window / screenshot size (default 1280 720)
  --plan              no GPU: print which chunks would stream in at the start
                      position, load them on the worker threads (parse +
                      texture decode) and report timings, then exit
  --waypoint <x> <y> <z>  with --plan: then move the camera here and report
                      what unloads/loads (repeatable)
Render:
  --no-bc             decode textures to RGBA instead of uploading BC1/2/3
  --vsync             enable vsync (default OFF = uncapped frame rate; --no-vsync kept for compatibility)
  --fps <n>           optional frame cap (default 0 = uncapped; env STILWATER_FPS)
  --no-cull           draw back faces too (debug winding problems)
  --no-msaa           disable 4x multisampling
  --time <hours>      time of day, 0..24 (default 14; T / Shift+T step it in the window)
  --detail <ratio>    skip draws smaller than ratio x distance (default 0.004, 0 = off)
  --no-demo-entities  do not place demo characters and parked cars around the
                      player when walk mode starts (V / F1)
  --workers <n>       loader threads (default: cores - 1, between 2 and 4)
  --no-far            do not draw the distant low-detail city (_al chunks)
  --no-shadows        no sun/moon shadow maps (K toggles them in the window)
                      beyond the streaming radius (fog then ends at the radius)
Env: WGPU_BACKEND=vulkan|dx12|gl to force a graphics API; RUST_LOG=debug for more log.
";

/// Default `--radius` (metres).
const DEFAULT_RADIUS: f32 = 1500.0;

#[derive(Debug, Clone)]
pub struct Args {
    pub packfiles: Option<PathBuf>,
    pub loose: Vec<PathBuf>,
    pub chunks: Vec<String>,
    pub all_chunks: bool,
    pub smesh: Option<String>,
    pub radius: f32,
    pub pos: Option<Vec3>,
    pub look: Option<(f32, f32)>,
    pub speed: f32,
    pub screenshot: Option<PathBuf>,
    pub width: u32,
    pub height: u32,
    pub no_bc: bool,
    pub no_vsync: bool,
    pub fps: Option<f32>, // motion12: --fps
    pub no_cull: bool,
    pub no_msaa: bool,
    pub time: f32,
    pub detail: f32,
    pub workers: usize,
    pub plan: bool,
    pub waypoints: Vec<Vec3>,
    pub walk: bool,
    pub no_demo_entities: bool,
    pub move_demo: Option<movement::MoveDemo>, // adopt1: --move-demo <state>
    pub move_script: Option<PathBuf>,          // move6: --move-script <file>
    pub no_menu: bool,                         // adopt1: --no-menu
    pub creator: bool,                         // adopt1: --creator
    pub creator_page: Option<String>,          // creator6: --creator-page <tab[/group[/adv]]>
    pub creator_look: Option<String>,          // creator6: --creator-look <k=v;k=v>
    pub menu_shot: Option<frontend::Screen>,   // adopt1: --menu-shot <screen>
    pub no_far: bool, // far: distant city layer off
    pub no_shadows: bool, // world2: sun shadow maps off
    pub drive: bool, // drive: --drive screenshot
    pub combat_demo: bool, // combat: --combat-demo screenshot
    pub give: Vec<String>, // play2: --give weapon[,weapon]
    pub shop_demo: Option<String>, // play2: --shop-demo guns|food|crib
    pub save_demo: bool, // play2: --save-demo
    pub wreck_demo: Option<String>, // vehdamage: --wreck-demo <smoke|fire|wreck>
    pub mission: Option<String>, // lc01: --mission <name>
    pub mission_shot: Option<String>, // lc01: --mission-shot <stage>
    pub mission_headless: Option<String>, // lc01
    pub traffic: bool, // adopt7: --traffic
    pub traffic_demo: bool, // adopt7: --traffic-demo
    pub police_demo: Option<u8>, // adopt7: --police-demo <stars>
    pub cutscene: Option<String>, // cutscene9: --cutscene <name>
    pub cs_time: f32, // cutscene9: --cs-time <s>
    pub cs_times: Vec<f32>, // scene12: --cs-times a,b,c (more frames from one load)
    pub cs_chunks: Vec<String>, // cutscene9: interiors the cutscene loads
    pub cutscene_check: bool, // cutscene9: --cutscene-check
    pub flow_test: bool, // s10-newgame_e2e
    pub ped_check: Option<f32>, // npc11: --ped-check <secs>
}

fn parse_args() -> Result<Args> {
    let mut a = Args {
        packfiles: None,
        loose: Vec::new(),
        chunks: Vec::new(),
        all_chunks: false,
        smesh: None,
        radius: DEFAULT_RADIUS,
        pos: None,
        look: None,
        speed: 30.0,
        screenshot: None,
        width: 1280,
        height: 720,
        no_bc: false,
        no_vsync: true, // coord13: uncapped by default
        fps: None, // motion12
        no_cull: false,
        no_msaa: false,
        time: 14.0,
        detail: 0.004,
        workers: std::thread::available_parallelism().map(|n| n.get().saturating_sub(1)).unwrap_or(1).clamp(2, 4),
        plan: false,
        waypoints: Vec::new(),
        walk: false,
        no_demo_entities: false,
        move_demo: None, // adopt1
        move_script: None, // move6
        no_menu: false,
        creator: false,
        creator_page: None, // creator6
        creator_look: None, // creator6
        menu_shot: None,
        no_far: false, // far
        no_shadows: false, // world2
        drive: false,
        combat_demo: false,
        give: Vec::new(), // play2
        shop_demo: None, // play2
        save_demo: false, // play2
        wreck_demo: None, // combat
        mission: None, // lc01
        mission_shot: None,
        mission_headless: None,
        traffic: std::env::var("STILWATER_TRAFFIC").map_or(true, |v| v != "0"), // traffic16: ON by default (--no-traffic / STILWATER_TRAFFIC=0 = off)
        traffic_demo: false, // adopt7
        police_demo: None, // adopt7
        cutscene: None, // cutscene9
        cs_time: 0.0,
        cs_times: Vec::new(), // scene12
        cs_chunks: Vec::new(),
        cutscene_check: false,
        flow_test: false, // s10-newgame_e2e
        ped_check: None, // npc11
    };
    let mut it = std::env::args().skip(1);
    fn val(it: &mut impl Iterator<Item = String>, flag: &str) -> Result<String> {
        it.next().ok_or_else(|| anyhow!("{flag} needs a value"))
    }
    fn num<T: std::str::FromStr>(it: &mut impl Iterator<Item = String>, flag: &str) -> Result<T> {
        let v = val(it, flag)?;
        v.parse().map_err(|_| anyhow!("{flag}: bad number '{v}'"))
    }
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                std::process::exit(0);
            }
            "--packfiles" => a.packfiles = Some(val(&mut it, &arg)?.into()),
            "--walk" => a.walk = true,
            "--no-menu" => a.no_menu = true, // adopt1
            "--creator" => a.creator = true, // adopt1
            "--creator-page" => a.creator_page = Some(val(&mut it, &arg)?), // creator6
            "--creator-look" => {
                // creator6: inline `k=v;k=v` or a file with to_text() lines
                let v = val(&mut it, &arg)?;
                a.creator_look = Some(if v.contains('=') { v } else { std::fs::read_to_string(&v)? });
            }
            "--menu-shot" => {
                // adopt1: screenshot of a frontend screen
                let v = val(&mut it, &arg)?;
                a.menu_shot = Some(frontend::Screen::parse(&v).ok_or_else(|| anyhow::anyhow!("--menu-shot: unknown screen {v}"))?);
            }
            "--move-demo" => {
                // adopt1: walk, then play a move state for the shot
                let v = val(&mut it, &arg)?;
                a.move_demo = Some(movement::MoveDemo::parse(&v).ok_or_else(|| anyhow::anyhow!("--move-demo: unknown state {v}"))?);
                a.walk = true;
            }
            "--move-script" => {
                // move6: scripted walk-mode input + per-frame log (out\<stem>.csv)
                a.move_script = Some(val(&mut it, &arg)?.into());
                a.walk = true;
            }
            "--drive" => {
                // drive: walk, get into a car, drive 3 s
                a.drive = true;
                a.walk = true;
            }
            "--traffic" => a.traffic = true, // adopt7
            "--no-traffic" => a.traffic = false, // traffic16
            "--police-demo" => {
                // adopt7
                a.police_demo = Some(val(&mut it, &arg)?.parse().map_err(|_| anyhow!("--police-demo <0-5>"))?);
                a.walk = true;
            }
            "--traffic-demo" => {
                // adopt7
                a.traffic = true;
                a.traffic_demo = true;
                a.walk = true;
            }
            "--wreck-demo" => {
                // vehdamage: walk, shoot the nearest parked car into a damage stage
                a.wreck_demo = Some(val(&mut it, &arg)?.to_ascii_lowercase());
                a.walk = true;
            }
            "--shop-demo" => {
                a.shop_demo = Some(val(&mut it, &arg)?.to_ascii_lowercase()); // play2
                a.walk = true;
            }
            "--save-demo" => {
                a.save_demo = true; // play2
                a.walk = true;
            }
            "--give" => a.give = val(&mut it, &arg)?.split(',').map(|w| w.trim().to_owned()).filter(|w| !w.is_empty()).collect(), // play2
            "--combat-demo" => {
                // combat: walk, aim and shoot a ped
                a.combat_demo = true;
                a.walk = true;
            }
            // lc01: story missions
            "--mission" => a.mission = Some(val(&mut it, &arg)?.to_ascii_lowercase()),
            "--mission-shot" => {
                a.mission_shot = Some(val(&mut it, &arg)?);
                a.walk = true;
            }
            // cutscene9
            "--cutscene" => {
                a.cutscene = Some(val(&mut it, &arg)?.to_ascii_lowercase());
                a.no_menu = true;
            }
            "--cs-time" => a.cs_time = num(&mut it, &arg)?,
            "--cs-times" => a.cs_times = val(&mut it, &arg)?.split(',').filter_map(|x| x.trim().parse().ok()).collect(), // scene12
            "--cutscene-check" => a.cutscene_check = true,
            "--flow-test" => a.flow_test = true, // s10-newgame_e2e
            "--ped-nav" => unsafe { std::env::set_var("STILWATER_PED_NAV", val(&mut it, &arg)?) }, // npc11: 0/1 A/B switch
            "--ped-check" => {
                // npc11: walk mode, run the crowd N game seconds, log nav stats
                a.ped_check = Some(num(&mut it, &arg)?);
                a.walk = true;
            }
            "--mission-headless" => a.mission_headless = Some(val(&mut it, &arg)?.to_ascii_lowercase()),
            "--no-demo-entities" => a.no_demo_entities = true,
            "--no-far" => a.no_far = true, // far
            "--set-env" => {
                // world12: A/B switches for tests, `--set-env NAME=VALUE` (before any thread starts).
                let kv = val(&mut it, &arg)?;
                if let Some((k, v)) = kv.split_once('=') {
                    unsafe { std::env::set_var(k, v) }
                }
            }
            "--no-shadows" => a.no_shadows = true, // world2
            "--shadows" => a.no_shadows = false, // world2
            "--loose" => a.loose.push(val(&mut it, &arg)?.into()),
            "--chunk" => {
                let mut c = val(&mut it, &arg)?;
                if !c.contains('.') {
                    c.push_str(".bbchunk_xbox2");
                }
                a.chunks.push(c);
            }
            "--all-chunks" => a.all_chunks = true,
            "--probe-doors25" => {
                doors::probe(); // doors25: door object probe, then exit
                std::process::exit(0);
            }
            "--probe-doors" => {
                interiors::probe_doors(); // interior9: door collision probe, then exit
                std::process::exit(0);
            }
            "--no-interiors" => unsafe { std::env::set_var("STILWATER_NO_INTERIORS", "1") }, // interior9: A/B switch
            "--smesh" => a.smesh = Some(val(&mut it, &arg)?),
            "--radius" => a.radius = num(&mut it, &arg)?,
            "--pos" => a.pos = Some(Vec3::new(num(&mut it, &arg)?, num(&mut it, &arg)?, num(&mut it, &arg)?)),
            "--look" => a.look = Some((num(&mut it, &arg)?, num(&mut it, &arg)?)),
            "--speed" => a.speed = num(&mut it, &arg)?,
            "--screenshot" => a.screenshot = Some(val(&mut it, &arg)?.into()),
            "--size" => {
                a.width = num::<u32>(&mut it, &arg)?.clamp(16, 8192);
                a.height = num::<u32>(&mut it, &arg)?.clamp(16, 8192);
            }
            "--no-bc" => a.no_bc = true,
            "--no-vsync" => a.no_vsync = true,
            "--audio-live" => {} // audio14: scripted live drive/walk audio check (sfx_live.rs)
            "--sfx" => {} // audio13: force game audio on (read by sfx::enabled, e.g. with --flow-test)
            "--vsync" => a.no_vsync = false, // coord13
            "--fps" => a.fps = Some(num::<f32>(&mut it, &arg)?.max(0.0)), // motion12
            "--no-cull" => a.no_cull = true,
            "--no-msaa" => a.no_msaa = true,
            "--time" => a.time = num::<f32>(&mut it, &arg)?.rem_euclid(24.0),
            "--detail" => a.detail = num::<f32>(&mut it, &arg)?.clamp(0.0, 1.0),
            "--plan" => a.plan = true,
            "--cs-audio" => {} // cutscene10: cutscene soundtrack on (same as STILWATER_CS_AUDIO=1, read in cutscene::audio_cs)
            "--waypoint" => a.waypoints.push(Vec3::new(num(&mut it, &arg)?, num(&mut it, &arg)?, num(&mut it, &arg)?)),
            "--workers" => a.workers = num::<usize>(&mut it, &arg)?.clamp(1, 16),
            other => return Err(anyhow!("unknown argument '{other}' (see --help)")),
        }
    }
    if a.creator && a.pos.is_none() {
        // creator7: --creator starts at the retail creation spot (saintsrow_$player_start)
        let (feet, facing) = creator::creation_spot();
        let (p, yaw, pitch) = frontend::creator_camera(feet, facing);
        a.pos = Some(p);
        a.look = a.look.or(Some((yaw, pitch)));
    }
    Ok(a)
}

fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf))
}

/// `--packfiles`, else `$SR1_PACKFILES`, else the first `extracted/packfiles`
/// found walking up from the exe folder and from the current directory.
fn find_packfiles(arg: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = arg {
        return Some(p.to_path_buf());
    }
    if let Ok(p) = std::env::var("SR1_PACKFILES")
        && !p.is_empty()
    {
        return Some(p.into());
    }
    let bases = [exe_dir(), std::env::current_dir().ok()];
    for base in bases.into_iter().flatten() {
        for anc in base.ancestors() {
            let cand = anc.join("extracted").join("packfiles");
            if cand.is_dir() {
                return Some(cand);
            }
        }
    }
    None
}

/// Writes every log line to stdout and to `stilwater.log`.
struct Tee {
    file: Option<Mutex<std::fs::File>>,
    q147: Option<Arc<LogQ147>>, // perf147 LOGQ147
}

/// perf147 LOGQ147: log bytes queue drained by the 'logw147' thread. The old path wrote stdout + stilwater.log
/// synchronously under env_logger's lock, so one slow write (console / pipe / AV) stalled every logging thread
/// incl. the main loop (14056: 2.3 s between two consecutive log lines in peds receive = the 2.5 s drive freeze).
/// STILWATER_LOGQ147=0 = old synchronous writes.
struct LogQ147 {
    st: Mutex<(Vec<u8>, bool)>, // (pending bytes, writer busy)
    cv: std::sync::Condvar,
    idle: std::sync::Condvar,
}

static LOGQ147: std::sync::OnceLock<Arc<LogQ147>> = std::sync::OnceLock::new();

fn logq147_on() -> bool {
    std::env::var("STILWATER_LOGQ147").map_or(true, |v| v.trim() != "0")
}

fn logq147_start(mut file: Option<std::fs::File>) -> Arc<LogQ147> {
    let q = Arc::new(LogQ147 { st: Mutex::new((Vec::with_capacity(1 << 16), false)), cv: std::sync::Condvar::new(), idle: std::sync::Condvar::new() });
    let qw = q.clone();
    let _ = std::thread::Builder::new().name("logw147".into()).spawn(move || {
        let mut out = Vec::with_capacity(1 << 16);
        loop {
            {
                let mut g = qw.st.lock().unwrap_or_else(|e| e.into_inner());
                g.1 = false;
                qw.idle.notify_all();
                while g.0.is_empty() {
                    g = qw.cv.wait(g).unwrap_or_else(|e| e.into_inner());
                }
                std::mem::swap(&mut g.0, &mut out);
                g.1 = true;
            }
            let mut so = std::io::stdout().lock();
            let _ = so.write_all(&out);
            let _ = so.flush();
            drop(so);
            if let Some(f) = file.as_mut() {
                let _ = f.write_all(&out);
            }
            out.clear();
        }
    });
    let _ = LOGQ147.set(q.clone());
    q
}

/// perf147: wait (max 3 s) until every queued log line is written. Called by log::logger().flush() and exit147.
pub(crate) fn logq147_drain() {
    let Some(q) = LOGQ147.get() else { return };
    let t0 = std::time::Instant::now();
    let mut g = q.st.lock().unwrap_or_else(|e| e.into_inner());
    while !g.0.is_empty() || g.1 {
        let left = Duration::from_secs(3).saturating_sub(t0.elapsed());
        if left.is_zero() {
            break;
        }
        g = q.idle.wait_timeout(g, left).unwrap_or_else(|e| e.into_inner()).0;
    }
}

/// perf147: std::process::exit after writing the queued log lines (LOGQ147).
pub(crate) fn exit147(code: i32) -> ! {
    logq147_drain();
    std::process::exit(code)
}

/// perf147: env_logger wrapper whose flush() drains the LOGQ147 queue.
struct LogWrap147(env_logger::Logger);

impl log::Log for LogWrap147 {
    fn enabled(&self, m: &log::Metadata) -> bool {
        log::Log::enabled(&self.0, m)
    }
    fn log(&self, r: &log::Record) {
        log::Log::log(&self.0, r)
    }
    fn flush(&self) {
        log::Log::flush(&self.0);
        logq147_drain();
    }
}

impl Write for Tee {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if let Some(q) = &self.q147 { // perf147 LOGQ147: enqueue only, never block on I/O
            let mut g = q.st.lock().unwrap_or_else(|e| e.into_inner());
            if g.0.len() < (64 << 20) {
                g.0.extend_from_slice(buf);
            }
            drop(g);
            q.cv.notify_one();
            return Ok(buf.len());
        }
        let _ = std::io::stdout().write_all(buf);
        if let Some(f) = &self.file {
            let _ = f.lock().unwrap_or_else(|e| e.into_inner()).write_all(buf);
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        if self.q147.is_some() {
            return Ok(()); // perf147 LOGQ147: the writer thread flushes; logger().flush() drains
        }
        let _ = std::io::stdout().flush();
        if let Some(f) = &self.file {
            let _ = f.lock().unwrap_or_else(|e| e.into_inner()).flush();
        }
        Ok(())
    }
}

fn init_logging() -> Option<PathBuf> {
    let candidates = [exe_dir(), std::env::current_dir().ok()];
    let mut log_path = None;
    let mut file = None;
    for dir in candidates.into_iter().flatten() {
        let p = dir.join("stilwater.log");
        if let Ok(f) = std::fs::File::create(&p) {
            file = Some(Mutex::new(f));
            log_path = Some(p);
            break;
        }
    }
    // perf147 LOGQ147: async writer thread (default ON); =0 = old synchronous Tee.
    let (file, q147) = if logq147_on() {
        let f = file.map(|m| m.into_inner().unwrap_or_else(|e| e.into_inner()));
        (None, Some(logq147_start(f)))
    } else {
        (file, None)
    };
    let logger = env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("info,wgpu_core=warn,wgpu_hal=warn,naga=warn,winit=warn"),
    )
    .target(env_logger::Target::Pipe(Box::new(Tee { file, q147 })))
    .format_timestamp_millis()
    .build();
    let max = logger.filter();
    if log::set_boxed_logger(Box::new(LogWrap147(logger))).is_ok() {
        log::set_max_level(max);
    }
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current().name().unwrap_or("?").to_owned();
        log::error!("panic in thread '{thread}': {info}");
        logq147_drain(); // perf147
        default_hook(info);
    }));
    log_path
}

/// Which files make up the scene, with streaming boxes when already known,
/// and a start position.
fn scene_names(args: &Args, assets: &Assets) -> world::Scene {
    let plain = |entries: Vec<(String, Option<(Vec3, Vec3)>)>| world::Scene { entries, start: None };
    if let Some(m) = &args.smesh {
        return plain(vec![(m.clone(), None)]);
    }
    if !args.chunks.is_empty() {
        return plain(args.chunks.iter().map(|c| (c.clone(), None)).collect());
    }
    if !args.all_chunks
        && let Some(scene) = world::city_scene(assets)
    {
        return scene;
    }
    plain(fallback_names(args, assets))
}

/// Without a city index: every base city chunk `sr_chunkNN[b].bbchunk_xbox2`,
/// bounds learned by probing. `_al` variants overlap their base chunk, so
/// they are used only when the base chunk is missing.
fn fallback_names(args: &Args, assets: &Assets) -> Vec<(String, Option<(Vec3, Vec3)>)> {
    let all: Vec<String> = assets.names().into_iter().filter(|n| n.ends_with(".bbchunk_xbox2")).collect();
    if args.all_chunks {
        return all.into_iter().map(|n| (n, None)).collect();
    }
    let is_base = |mid: &str| {
        mid.strip_prefix("sr_chunk").is_some_and(|d| {
            let d = d.strip_suffix('b').unwrap_or(d);
            !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())
        })
    };
    let mut names: Vec<String> =
        all.iter().filter(|n| is_base(n.trim_end_matches(".bbchunk_xbox2"))).cloned().collect();
    for n in &all {
        let mid = n.trim_end_matches(".bbchunk_xbox2");
        if let Some(base) = mid.strip_suffix("_al")
            && is_base(base)
            && !all.contains(&format!("{base}.bbchunk_xbox2"))
        {
            log::info!("{base} missing, using {n}");
            names.push(n.clone());
        }
    }
    names.into_iter().map(|n| (n, None)).collect()
}

/// A starting camera for the scene bounds.
pub fn default_camera(args: &Args, bounds: Option<(Vec3, Vec3)>, hint: Option<StartHint>) -> FlyCamera {
    let mut cam = FlyCamera { speed: args.speed, ..Default::default() };
    let (lo, hi) = bounds.unwrap_or((Vec3::splat(-10.0), Vec3::splat(10.0)));
    let c = (lo + hi) * 0.5;
    if args.smesh.is_some() {
        let size = (hi - lo).length().max(1.0);
        cam.pos = c + Vec3::new(0.6, 0.45, 0.8).normalize() * size * 0.6;
        cam.look_at(c);
        cam.speed = (size * 0.5).clamp(1.0, 100.0);
    } else {
        cam.yaw_deg = 45.0;
        cam.pitch_deg = -15.0;
        match hint {
            // About 60 m above the street of the most central chunk.
            Some(StartHint::Ground { centre, ground }) => cam.pos = Vec3::new(centre.x, ground + 60.0, centre.z),
            Some(StartHint::Exact { pos, yaw, pitch }) => {
                cam.pos = pos;
                cam.yaw_deg = yaw;
                cam.pitch_deg = pitch;
            }
            None => cam.pos = Vec3::new(c.x, lo.y + (hi.y - lo.y) * 0.25 + 40.0, c.z),
        }
    }
    if let Some(p) = args.pos {
        cam.pos = p;
    }
    if let Some((y, p)) = args.look {
        cam.yaw_deg = y;
        cam.pitch_deg = p.clamp(-89.0, 89.0);
    }
    cam
}

pub fn apply_fog(renderer: &mut Renderer, args: &Args) {
    look::apply_fog(renderer, args);
    renderer.set_shadows_enabled(!args.no_shadows); // world2
}

pub fn make_world(args: &Args, assets: &Arc<Assets>) -> World {
    world::TRAFFIC_LANES.store(args.traffic, std::sync::atomic::Ordering::Relaxed); // adopt7: lane graphs while streaming
    let scene = scene_names(args, assets);
    let names = scene.entries;
    log::info!("scene: {} file(s)", names.len());
    if names.is_empty() {
        log::error!(
            "no city chunks found (looked for sr_chunkNN.bbchunk_xbox2 in loose dirs and packfiles); \
             try --loose <dir with extracted chunks> or --smesh <name>"
        );
    }
    let radius = if args.smesh.is_some() || !args.chunks.is_empty() { 1.0e9 } else { args.radius };
    let mut w = World::new(assets.clone(), names, radius, args.workers);
    w.start = scene.start;
    w.never_unload = args.smesh.is_some() || !args.chunks.is_empty();
    // far: distant (`_al`) city layer for the streamed city.
    if far_enabled(args) {
        w.start_far(assets.clone());
    }
    w
}

/// far: the distant layer is used for the streamed city only.
pub fn far_enabled(args: &Args) -> bool {
    !args.no_far && args.smesh.is_none() && args.chunks.is_empty()
}

fn screenshot(args: &Args, assets: Arc<Assets>, out: &Path) -> Result<()> {
    shot_watchdog(); // front23
    let opts = look::options(args, false);
    let mut renderer = Renderer::new_offscreen(args.width, args.height, &opts)?;
    apply_fog(&mut renderer, args);
    let tod = look::load_tod(&assets);
    look::set_time(&mut renderer, &tod, args.time);
    let mut world = make_world(args, &assets);
    world.never_unload = true;
    if !args.cs_chunks.is_empty() {
        world.set_variants(&args.cs_chunks); // cutscene9: the cutscene's interior chunks
    }
    if args.mission_shot.is_some() {
        // lc01: the shot teleports across the city (church -> lab two -> lab three);
        // stream like the live game instead of keeping everything (GPU OOM at 1500 m).
        world.never_unload = false;
        if args.radius == DEFAULT_RADIUS {
            world.radius = 700.0;
        }
    }
    // interior9: free-roam interiors near the shot position
    if let Some(p) = args.pos {
        let mut ist = interiors::InteriorStreamer::new();
        ist.update(p, &args.cs_chunks); // keeps cutscene9's --cs-chunks variants in the same set
        world.set_variants(&ist.active);
    }
    let t = std::time::Instant::now();
    world.load_all_near(|w| default_camera(args, w.combined_bounds(), w.start_hint()).pos, Some(&mut renderer), Duration::from_secs(1800));
    let cam = default_camera(args, world.combined_bounds(), world.start_hint());
    log::info!(
        "loaded {} of {} in {:.1}s ({} failed); camera pos ({:.1}, {:.1}, {:.1}) yaw {:.1} pitch {:.1}",
        world.loaded_count(),
        world.slots.len(),
        t.elapsed().as_secs_f32(),
        world.failed_count(),
        cam.pos.x,
        cam.pos.y,
        cam.pos.z,
        cam.yaw_deg,
        cam.pitch_deg
    );
    if let Some((lo, hi)) = world.combined_bounds() {
        log::info!("scene bounds: ({:.0}, {:.0}, {:.0}) .. ({:.0}, {:.0}, {:.0})", lo.x, lo.y, lo.z, hi.x, hi.y, hi.z);
    }
    // world2: water under the camera and in a 400 m cross around it.
    let wh = |dx: f32, dz: f32| world.water_height_at(cam.pos.x + dx, cam.pos.z + dz);
    log::info!(
        "water height: here {:?}, +x {:?}, -x {:?}, +z {:?}, -z {:?}",
        wh(0.0, 0.0),
        wh(200.0, 0.0),
        wh(-200.0, 0.0),
        wh(0.0, 200.0),
        wh(0.0, -200.0)
    );
    look::set_ground(&mut renderer, look::hint_ground(world.start_hint()));
    // interior54: STILWATER_INT54_SHOTLIGHTS=1 = level lights (night38 + interior lights) in --screenshot too (opt-in).
    if std::env::var("STILWATER_INT54_SHOTLIGHTS").as_deref() == Ok("1") { night38::apply(&world, cam.pos, args.time, &mut renderer.lighting, false); }
    let mut cam = cam;
    let mut player = player::Player::new(assets.clone());
    let mut ents = entities::Entities::new(assets.packs_dir.clone(), !args.no_demo_entities);
    let mut drive = drive::Drive::new(assets.packs_dir.clone(), !args.no_demo_entities); // drive
    let mut peds = peds::Peds::new(assets.packs_dir.clone(), args.time); // peds
    let mut combat = combat::Combat::new(if args.combat_demo || args.shop_demo.is_some() || args.save_demo || args.mission_shot.is_some() || args.wreck_demo.is_some() || args.police_demo.is_some() { assets.packs_dir.clone() } else { None }); // combat, lc01, adopt7
    combat.give = args.give.clone(); // play2
    // lc01: the mission (marker + script); --mission-shot plays it to a stage below
    let mut mission = mission::Mission::new(
        if args.mission.is_some() || args.mission_shot.is_some() { assets.packs_dir.clone() } else { None },
        args.mission.as_deref().unwrap_or("lc01"),
        false,
    );
    if args.walk {
        // Walk mode at the camera: wait for collision, the body and the demo.
        player.toggle(&cam);
        let keys = std::collections::HashSet::new();
        let t0 = std::time::Instant::now();
        let dt = 1.0 / 30.0;
        let mut settle = 0;
        while t0.elapsed() < Duration::from_secs(240) {
            player.frame(&keys, dt, &mut cam, &world, &mut renderer);
            ents.update(dt, &player, &mut renderer);
            peds.update(dt, &player, &cam, &world, &mut renderer); // peds
            let ready = player.on_ground() && !ents.loading() && (args.no_demo_entities || ents.demo_done()) && peds.settled(); // peds: settled
            if ready {
                settle += 1;
                if settle > 45 {
                    break;
                }
            } else {
                std::thread::sleep(Duration::from_millis(15));
            }
        }
        log::info!(
            "walk screenshot: player at {:?} on ground {} body {} after {:.1}s",
            player.position(),
            player.on_ground(),
            ents.has_player_body(),
            t0.elapsed().as_secs_f32()
        );
    }
    // creator6: `--walk --creator-look <l>`: the game starts with the created look
    if let (true, Some(text), Some(dir)) = (args.walk, args.creator_look.as_deref(), assets.packs_dir.as_deref()) {
        match creator::look_from_text_in(dir, text) {
            Ok(look) => {
                ents.set_player_look(&look);
                let t0 = std::time::Instant::now();
                while ents.look_pending() && t0.elapsed() < Duration::from_secs(60) {
                    ents.update(1.0 / 30.0, &player, &mut renderer);
                    std::thread::sleep(Duration::from_millis(20));
                }
                ents.update(1.0 / 30.0, &player, &mut renderer);
                log::info!("creator6: walk with look {look}");
            }
            Err(e) => log::warn!("creator6: --creator-look: {e}"),
        }
    }
    if let Some(secs) = args.ped_check {
        ped_nav::run_check(secs, &mut player, &mut ents, &mut peds, &mut cam, &world, &mut renderer); // npc11
    }
    if let Some(d) = args.move_demo {
        movement::run_demo(d, &mut player, &mut ents, &mut drive, &mut cam, &world, &mut renderer); // adopt1
    }
    if let Some(script) = &args.move_script {
        move_script::run(script, &mut player, &mut ents, &mut drive, &mut cam, &world, &mut renderer); // move6
    }
    // adopt7: --traffic-demo
    let mut traffic = traffic::TrafficRuntime::new(if args.traffic_demo { assets.packs_dir.clone() } else { None }, args.traffic_demo);
    let mut traffic_car: Option<u32> = None; // traffic17: car the demo camera follows (STILWATER_TRAFFIC_SEQ)
    if args.traffic_demo {
        let secs = std::env::var("TRAFFIC_DEMO_SECS").ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(20.0); // traffic17
        traffic_car = traffic::screenshot_demo(&mut traffic, &mut player, &mut cam, &world, &mut renderer, secs);
    }
    // adopt7: --police-demo <stars>
    let mut police = police::Police::new(if args.police_demo.is_some() { assets.packs_dir.clone() } else { None });
    if let Some(stars) = args.police_demo {
        police::screenshot_demo(stars, &mut police, &mut combat, &mut player, &mut ents, &mut peds, &mut cam, &world, &mut renderer);
    }
    if args.drive {
        drive::screenshot_drive(&mut drive, &mut player, &mut ents, &mut cam, &world, &mut renderer); // drive
    }
    if let Some(stage) = &args.wreck_demo {
        drive::screenshot_wreck(stage, &mut drive, &mut player, &mut ents, &mut combat, &mut peds, &mut cam, &world, &mut renderer); // vehdamage
    }
    if args.combat_demo {
        combat::screenshot_demo(&mut combat, &mut player, &mut ents, &mut peds, &mut cam, &world, &mut renderer); // combat
    }
    let mut shops = shops::Shops::new(if args.shop_demo.is_some() || args.save_demo { assets.packs_dir.clone() } else { None }); // play2
    if let Some(kind) = &args.shop_demo {
        shops::screenshot_demo(kind, &mut shops, &mut combat, &mut player, &mut ents, &mut peds, &mut cam, &world, &mut renderer); // play2
    }
    if shops.save_request {
        // play2: a crib save in the demo goes to out\saves
        let g = saves::Saves::with_root("out/saves").snapshot(&player, &combat, &shops, args.time, savefile::SaveSource::Crib);
        match saves::Saves::with_root("out/saves").save_slot(saves::CRIB_SLOT, &g) {
            Ok(p) => log::info!("shop-demo: crib save written to {}", p.display()),
            Err(e) => log::error!("shop-demo: {e:#}"),
        }
    }
    if args.save_demo {
        saves::screenshot_demo(&mut combat, &mut shops, &mut player, &mut ents, &mut peds, &mut cam, &world, &mut renderer); // play2
    }
    if let Some(stage) = &args.mission_shot {
        // lc01
        let mut ctx = mission::shot::Ctx {
            mission: &mut mission,
            combat: &mut combat,
            player: &mut player,
            ents: &mut ents,
            peds: &mut peds,
            cam: &mut cam,
            world: &mut world,
            renderer: &mut renderer,
        };
        mission::shot::run(stage, &mut ctx);
        log::info!("mission-shot {stage}: {}", mission.status());
    }
    // adopt1: --menu-shot / --creator: frontend screen over the city
    let menu_shot = args.menu_shot.or(args.creator.then_some(frontend::Screen::Creator));
    creator::set_startup(args.creator_page.clone(), args.creator_look.clone()); // creator6
    if let Some(h) = menu_shot.and_then(frontend::shot_hour) {
        look::set_time(&mut renderer, &tod, h); // menu7: the menus force their own dusk
    }
    let mut front = menu_shot.map(|s| frontend::shot_prepare(s, &assets, &mut renderer, &mut cam, &mut player, &mut ents, &world));
    let mut cs = cutscene::shot::prepare(args, &assets, &mut renderer, &mut cam); // cutscene9 (scene12: mut for --cs-times)
    world::CS_HIDE107.store(cs.is_some(), std::sync::atomic::Ordering::Relaxed); // tree107: --cutscene shots hide like the live game
    let placeholder = if ents.has_player_body() { None } else { player.mesh() };
    let mut instances = ents.instances();
    if let Some(c) = &cs {
        instances.extend(c.instances(ents.player_body())); // cutscene9
    }
    instances.extend(mission.instances(combat.weapon_model(mission::actors::NPC_GUN_SLOT).map(|(m, _)| m))); // lc01: mission NPCs + guns
    instances.extend(combat.instances()); // combat: weapon in hand
    instances.extend(drive.instances(player.physics())); // drive
    instances.extend(peds.instances()); // peds
    instances.extend(traffic.instances()); // adopt7: traffic
    instances.extend(police.instances(combat.weapon_model(mission::actors::NPC_GUN_SLOT).map(|(m, _)| m))); // adopt7: cops
    // hud: draw the HUD over the screenshot too
    let hud_mode = if drive.driving() { "DRIVE" } else if player.active { "WALK" } else { "FLY" };
    let hud_pos = if player.active { player.position() } else { cam.pos };
    let mut hud_layer = hud::HudLayer::new(&assets, &mut renderer);
    if args.combat_demo || args.shop_demo.is_some() || args.save_demo || args.mission_shot.is_some() || args.police_demo.is_some() { // hud17: + police-demo (stars)
        hud_layer.game = Some(combat.hud()); // combat
        if let Some(g) = hud_layer.game.as_mut() {
            g.shop = shops.view(&combat); // play2
        }
    }
    hud_layer.mission = Some(mission.hud(hud_pos)); // lc01
    // hud18: STILWATER_HUD_POIS=1: radar store / activity / mission icons in shots (loads ~s; the game loads them async).
    if std::env::var("STILWATER_HUD_POIS").as_deref() == Ok("1")
        && let Some(dir) = assets.packs_dir.clone()
    {
        match sr_formats::vpp::PackSet::open_dir(&dir).map_err(anyhow::Error::from).and_then(|p| radar_pois::load(Arc::new(p))) {
            Ok(v) => {
                hud_layer.pois = v.icons;
                hud_layer.mission_starts = v.missions;
            }
            Err(e) => log::error!("hud18: {e:#}"),
        }
    }
    for p in peds.hostile_positions() {
        hud_layer.dots.extend(hud::dot(p, "map_other_blip_human")); // hud18
    }
    for a in police.actors.list.iter().filter(|a| a.alive) {
        hud_layer.dots.extend(hud::dot(a.pos, "map_other_blip_vehicle")); // hud18
    }
    for a in mission.actors.list.iter().filter(|a| a.alive && (a.attack_on_sight || a.aware)) {
        hud_layer.dots.extend(hud::dot(a.pos, "map_other_blip_human")); // hud18
    }
    hud_layer.update(&mut renderer, &world, 0.0, hud_pos, cam.yaw_deg, hud_mode, args.time);
    if let Some(f) = front.as_mut() {
        let (w, h) = renderer.size();
        f.theme_settle189(&mut renderer); // theme189
        let mut quads = f.quads(hud_layer.hud.font_big.as_ref(), w, h); // adopt1
        f.theme_upload189(&mut renderer); // theme189
        if f.wants_menu_movie() {
            menu_movie::Backdrop::default().draw(&mut renderer, &mut quads, true); // menu11: backdrop movie
        }
        renderer.set_overlay(&quads);
    }
    if let Some(c) = &cs {
        let (w, h) = renderer.size();
        renderer.set_overlay(&cutscene::overlay(&hud_layer.hud, &c.cinema(), w, h)); // cutscene9: letterbox / fade
    }
    // render14: STILWATER_BENCH=N times N offscreen frames of this exact view first.
    if let Some(n) = std::env::var("STILWATER_BENCH").ok().and_then(|v| v.parse::<u32>().ok()) {
        let v = cam.view(NEAR, cs.as_ref().and_then(|c| c.far_clip()).map_or(FAR, |f| f.clamp(10.0, FAR)));
        let ms: Vec<_> = world.meshes().chain(placeholder).collect();
        let _ = renderer.bench_frames(&v, &ms, &instances, 5);
        let (e, f) = renderer.bench_frames(&v, &ms, &instances, n);
        log::info!("render14 bench: {n} frames, encode {e:.2} ms, frame {f:.2} ms = {:.0} fps", 1000.0 / f.max(1e-3));
    }
    let shot_far = cs.as_ref().and_then(|c| c.far_clip()).map_or(FAR, |f| f.clamp(10.0, FAR));
    let shot_far = if menu_shot == Some(frontend::Screen::Creator) { creator::backdrop_far(shot_far) } else { shot_far }; // front23
    let (w, h, rgba, stats) = renderer.render_to_image_with(&cam.view(NEAR, shot_far), world.meshes().chain(placeholder), &instances)?; // cutscene10: set_far_clip
    log::info!(
        "frame: {} meshes drawn, {} culled, {} draws culled, {} draw calls, {} triangles",
        stats.meshes_drawn,
        stats.meshes_culled,
        stats.draws_culled,
        stats.draw_calls,
        stats.triangles
    );
    sr_render::save_png(out, w, h, &rgba)?;
    log::info!("wrote {}", out.display());
    // char19: STILWATER_CHAR_CAM="dist,height,fov|yaw,yaw,..|hour,hour,.." -> close-ups of the player
    // from each world yaw (camera at player + (sin yaw, 0, cos yaw) * dist), per hour: <stem>_c<hour>_<yaw>.png.
    if let Ok(v) = std::env::var("STILWATER_CHAR_CAM") {
        let mut parts = v.split('|');
        let a: Vec<f32> = parts.next().unwrap_or("").split(',').filter_map(|x| x.trim().parse().ok()).collect();
        let yaws: Vec<f32> = parts.next().unwrap_or("0,90,180,270").split(',').filter_map(|x| x.trim().parse().ok()).collect();
        let hours: Vec<f32> = parts.next().unwrap_or("").split(',').filter_map(|x| x.trim().parse().ok()).collect();
        let (d, hgt, fov) = (a.first().copied().unwrap_or(1.6), a.get(1).copied().unwrap_or(1.2), a.get(2).copied().unwrap_or(40.0));
        let up = a.get(3).copied().unwrap_or(0.05); // hair22: 4th value = camera elevation (y of the unit offset; 3 = from above)
        let hours = if hours.is_empty() { vec![args.time] } else { hours };
        let target = player.position() + glam::Vec3::new(0.0, hgt, 0.0);
        let stem = out.with_extension("");
        for &hr in &hours {
            look::set_time(&mut renderer, &tod, hr);
            for &yw in &yaws {
                let mut oc = cam.clone();
                let r = yw.to_radians();
                oc.pos = target + glam::Vec3::new(r.sin(), up, r.cos()).normalize() * d; // hair22
                oc.look_at(target);
                oc.fov_y_deg = fov;
                let (w, h, rgba, _) = renderer.render_to_image_with(&oc.view(0.05, FAR), world.meshes().chain(placeholder), &instances)?;
                let o = std::path::PathBuf::from(format!("{}_c{hr}_{yw}.png", stem.display()));
                sr_render::save_png(&o, w, h, &rgba)?;
                log::info!("char19: close-up hour {hr} yaw {yw} -> {}", o.display());
            }
        }
        look::set_time(&mut renderer, &tod, args.time);
    }
    // missions10: SW_MENU_POSES=<file>: more renders of the same loaded scene, one per line
    // "x,y,z,yaw,pitch,fov,hour out.png" (menu backdrop camera fitting; overlay kept).
    if let Ok(list) = std::env::var("SW_MENU_POSES") {
        for line in std::fs::read_to_string(&list).unwrap_or_default().lines() {
            let mut it = line.split_whitespace();
            let (Some(p), Some(o)) = (it.next(), it.next()) else { continue };
            let v: Vec<f32> = p.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            if v.len() < 7 {
                continue;
            }
            cam.pos = glam::Vec3::new(v[0], v[1], v[2]);
            cam.yaw_deg = v[3];
            cam.pitch_deg = v[4];
            cam.fov_y_deg = v[5];
            look::set_time(&mut renderer, &tod, v[6]);
            let (w, h, rgba, _) = renderer.render_to_image_with(&cam.view(NEAR, cs.as_ref().and_then(|c| c.far_clip()).map_or(FAR, |f| f.clamp(10.0, FAR))), world.meshes().chain(placeholder), &instances)?; // cutscene10: set_far_clip
            sr_render::save_png(Path::new(o), w, h, &rgba)?;
            log::info!("missions10: pose {p} -> {o}");
        }
    }
    // hair22: STILWATER_HAIR22_STYLES="style;style;.." (with STILWATER_CHAR_CAM) = the same player close-ups
    // once per creator hair style -> <stem>_h<index>_<yaw>.png (one process for every hair preset).
    if let (Ok(list), Ok(v), Some(dir)) = (std::env::var("STILWATER_HAIR22_STYLES"), std::env::var("STILWATER_CHAR_CAM"), assets.packs_dir.clone()) {
        let mut parts = v.split('|');
        let a: Vec<f32> = parts.next().unwrap_or("").split(',').filter_map(|x| x.trim().parse().ok()).collect();
        let yaws: Vec<f32> = parts.next().unwrap_or("0,90,180,270").split(',').filter_map(|x| x.trim().parse().ok()).collect();
        let (d, hgt, fov) = (a.first().copied().unwrap_or(1.6), a.get(1).copied().unwrap_or(1.2), a.get(2).copied().unwrap_or(40.0));
        let up = a.get(3).copied().unwrap_or(0.05);
        let stem = out.with_extension("");
        for (si, style) in list.split(';').enumerate() {
            let look = match creator::look_from_text_in(&dir, &format!("hair={}", style.replace('&', ";")))  /* look25: "style&eye_colour=eyes_green" */ {
                Ok(l) => l,
                Err(e) => {
                    log::warn!("hair22: style {style}: {e}");
                    continue;
                }
            };
            ents.set_player_look(&look);
            let t0 = std::time::Instant::now();
            // hairfit137 QA: also wait for the imported SR2 hair ('hair=sr2:<item>') to build + upload
            while (ents.look_pending() || ents.wear50.pending()) && t0.elapsed() < Duration::from_secs(60) {
                ents.update(1.0 / 30.0, &player, &mut renderer);
                ents.wear50_frame(&mut renderer);
                std::thread::sleep(Duration::from_millis(20));
            }
            ents.update(1.0 / 30.0, &player, &mut renderer);
            ents.wear50_frame(&mut renderer);
            let inst = ents.instances();
            let target = player.position() + glam::Vec3::new(0.0, hgt, 0.0);
            for &yw in &yaws {
                let mut oc = cam.clone();
                let r = yw.to_radians();
                oc.pos = target + glam::Vec3::new(r.sin(), up, r.cos()).normalize() * d;
                oc.look_at(target);
                oc.fov_y_deg = fov;
                let (w, h, rgba, _) = renderer.render_to_image_with(&oc.view(0.05, FAR), world.meshes(), &inst)?;
                let o = std::path::PathBuf::from(format!("{}_h{si}_{yw}.png", stem.display()));
                sr_render::save_png(&o, w, h, &rgba)?;
                log::info!("hair22: style {si} '{style}' yaw {yw} -> {}", o.display());
            }
        }
    }
    // scene12: --cs-times a,b,c: more cutscene frames from the same loaded scene -> <stem>_<t>.png
    if let Some(c) = cs.as_mut() {
        for &t in &args.cs_times {
            c.seek(t);
            c.pose(ents.player_body());
            c.apply_faces(&renderer, ents.player_body()); // face16
            { let v: Vec<String> = c.actor_positions().iter().map(|(n, p)| format!("{n}({:.2},{:.2},{:.2})", p.x, p.y, p.z)).collect(); log::info!("scene21 csseek: t {t:.3} actors [{}]", v.join(" ")); } // scene21: compare with STILWATER_CS_LIVE
            c.apply_camera(&mut cam);
            cutscene::faces::debug_camera(c, &mut cam, ents.player_body()); // face16: STILWATER_FACE_CAM close-ups

            renderer.lighting.local_lights = c.point_lights();
            c.apply_light_ambient(&mut renderer.lighting); // scene24
            let mut inst = ents.instances();
            inst.extend(c.instances(ents.player_body()));
            let (w, h) = renderer.size();
            renderer.set_overlay(&cutscene::overlay(&hud_layer.hud, &c.cinema(), w, h));
            let far = c.far_clip().map_or(FAR, |f| f.clamp(10.0, FAR));
            let (w, h, rgba, _) = renderer.render_to_image_with(&cam.view(NEAR, far), world.meshes().chain(placeholder), &inst)?;
            let stem = out.with_extension("");
            let o = std::path::PathBuf::from(format!("{}_{t}.png", stem.display()));
            sr_render::save_png(&o, w, h, &rgba)?;
            log::info!("scene12: cs frame t {t:.2} shot {:?} cam {:?} fov {:.1} -> {}", c.def.as_ref().and_then(|d| d.camera.shot_at(t)).map(|s| s + 1), cam.pos, cam.fov_y_deg, o.display());
        }
    }
    // npc16: STILWATER_PED_SEQ="N,dt" -> N more frames, each `dt` game seconds later (peds keep simulating), <stem>_sNN.png.
    // STILWATER_PED_SEQ_WALK=1 makes the player walk forward (W) meanwhile (bump tests).
    if let Some((n, sdt)) = std::env::var("STILWATER_PED_SEQ").ok().and_then(|v| {
        let mut it = v.split(',');
        Some((it.next()?.trim().parse::<usize>().ok()?, it.next().and_then(|x| x.trim().parse::<f32>().ok()).unwrap_or(0.5)))
    }) {
        let mut keys = std::collections::HashSet::new();
        if std::env::var("STILWATER_PED_SEQ_WALK").is_ok() {
            keys.insert(winit::keyboard::KeyCode::KeyW);
        }
        let dt = 1.0 / 30.0;
        for i in 0..n {
            let steps = (sdt / dt).round().max(1.0) as usize;
            for _ in 0..steps {
                player.frame(&keys, dt, &mut cam, &world, &mut renderer);
                ents.update(dt, &player, &mut renderer);
                peds.update(dt, &player, &cam, &world, &mut renderer);
            }
            let mut inst = ents.instances();
            inst.extend(peds.instances());
            let (w, h, rgba, _) = renderer.render_to_image_with(&cam.view(NEAR, FAR), world.meshes(), &inst)?;
            let stem = out.with_extension("");
            let o = std::path::PathBuf::from(format!("{}_s{i:02}.png", stem.display()));
            sr_render::save_png(&o, w, h, &rgba)?;
            log::info!("npc16: seq frame {i} -> {}", o.display());
            {
                // npc18: where the crowd is (vs the player) for the overhead shot.
                let pp = player.position();
                let l: Vec<String> = peds.positions().iter().map(|q| format!("({:.0},{:.0},{:.0})", q.x - pp.x, q.y - pp.y, q.z - pp.z)).collect();
                log::info!("npc18 seq {i}: player ({:.1},{:.1},{:.1}) cam ({:.1},{:.1},{:.1}) yaw {:.0} peds rel {} inst {}", pp.x, pp.y, pp.z, cam.pos.x, cam.pos.y, cam.pos.z, cam.yaw_deg, l.join(" "), inst.len());
            }
            // npc18: STILWATER_PED_OVERHEAD=<h>: also a top-down shot from h m above the player (crowd spread).
            if let Some(hgt) = std::env::var("STILWATER_PED_OVERHEAD").ok().and_then(|v| v.trim().parse::<f32>().ok()) {
                let mut oc = cam.clone();
                oc.pos = player.position() + glam::Vec3::Y * hgt;
                oc.pitch_deg = -89.0;
                let (w, h, rgba, _) = renderer.render_to_image_with(&oc.view(NEAR, FAR), world.meshes(), &inst)?;
                let o = std::path::PathBuf::from(format!("{}_o{i:02}.png", stem.display()));
                sr_render::save_png(&o, w, h, &rgba)?;
            }
        }
    }
    // traffic17: STILWATER_TRAFFIC_SEQ="N,dt" -> N more frames of the --traffic-demo car, `dt` s apart, <stem>_tNN.png.
    if let Some((n, sdt)) = std::env::var("STILWATER_TRAFFIC_SEQ").ok().and_then(|v| {
        let mut it = v.split(',');
        Some((it.next()?.trim().parse::<usize>().ok()?, it.next().and_then(|x| x.trim().parse::<f32>().ok()).unwrap_or(0.5)))
    }) {
        for i in 0..n {
            let focus = traffic_car.and_then(|id| traffic.director.car(id)).map_or(cam.pos, |c| c.sim.position);
            traffic::seq_step(&mut traffic, traffic_car, focus, player.physics(), &mut renderer, &mut cam, sdt);
            let mut inst = ents.instances();
            inst.extend(peds.instances());
            inst.extend(traffic.instances());
            let (w, h, rgba, _) = renderer.render_to_image_with(&cam.view(NEAR, FAR), world.meshes(), &inst)?;
            let stem = out.with_extension("");
            let o = std::path::PathBuf::from(format!("{}_t{i:02}.png", stem.display()));
            sr_render::save_png(&o, w, h, &rgba)?;
        }
    }
    // front23: dropping the world (loader threads) / renderer (wgpu device) could hang after the PNG was
    // written (s22: exe stuck after --creator --screenshot, holding claude_ipc/gpu.lock). Everything is
    // saved -> leave the process right here without running those destructors.
    let _ = (&world, &renderer);
    log::info!("exit (screenshot done)");
    log::logger().flush();
    std::process::exit(0);
}

/// front23: hard cap for a --screenshot process (default 300 s, STILWATER_SHOT_TIMEOUT=s, 0 = off) so a
/// stuck shot never holds the job GPU lock forever.
fn shot_watchdog() {
    let secs = std::env::var("STILWATER_SHOT_TIMEOUT").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(300);
    if secs == 0 {
        return;
    }
    let _ = std::thread::Builder::new().name("shot-watchdog".into()).spawn(move || {
        std::thread::sleep(Duration::from_secs(secs));
        log::error!("front23: screenshot still running after {secs} s - forcing exit");
        log::logger().flush();
        std::process::exit(3);
    });
}

/// lc01: `--mission-headless <name>`: the mission script against a fake world.
fn mission_headless(name: &str, assets: &Assets) -> Result<()> {
    let dir = assets.packs_dir.clone().ok_or_else(|| anyhow!("--mission-headless needs packfiles"))?;
    let packs = Arc::new(sr_formats::vpp::PackSet::open_dir(&dir)?);
    let rep = mission::headless::run(std::rc::Rc::new(move |n: &str| packs.read(n).ok()), name, 900.0)?;
    for l in &rep.trace {
        log::info!("trace {l}");
    }
    for l in &rep.texts {
        log::info!("text {l}");
    }
    log::info!("stubbed natives: {:?}", rep.stubbed);
    log::info!("script errors: {:?}", rep.errors);
    log::info!(
        "mission {name}: outcome {:?} after {:.1}s simulated, {} kills, movers destroyed {:?}",
        rep.outcome,
        rep.seconds,
        rep.kills,
        rep.movers_destroyed
    );
    if rep.outcome != Some(mission::script::Outcome::Success) {
        return Err(anyhow!("mission {name} did not succeed"));
    }
    Ok(())
}

/// `--plan`: streaming without a GPU. Prints the plan at the start position
/// (and each `--waypoint`), loads it on the worker threads and reports times.
fn plan(args: &Args, assets: Arc<Assets>) -> Result<()> {
    let t0 = std::time::Instant::now();
    let mut world = make_world(args, &assets);
    let cam = default_camera(args, world.combined_bounds(), world.start_hint());
    let mut stops = vec![cam.pos];
    stops.extend(args.waypoints.iter().copied());
    for (n, pos) in stops.into_iter().enumerate() {
        let wanted = world.wanted_at(pos);
        log::info!(
            "plan {n}: camera ({:.1}, {:.1}, {:.1}), radius {:.0} m: {} of {} chunks wanted, nearest first:",
            pos.x,
            pos.y,
            pos.z,
            world.radius,
            wanted.len(),
            world.slots.len()
        );
        for (rank, (i, d)) in wanted.iter().enumerate() {
            let s = &world.slots[*i];
            log::info!("  {rank:2}. {:28} {:7.1} m{} rect {:?}", s.name, d, if s.is_resident() { "  (resident)" } else { "" }, s.rect.map(|(a, b)| (a.x as i32, a.z as i32, b.x as i32, b.z as i32))); // perf21: + rect
        }
        let t = std::time::Instant::now();
        world.load_all_near(|_| pos, None, Duration::from_secs(1800));
        log::info!(
            "plan {n}: {} resident after {:.1}s ({} failed), total {:.1}s",
            world.loaded_count(),
            t.elapsed().as_secs_f32(),
            world.failed_count(),
            t0.elapsed().as_secs_f32()
        );
    }
    for s in &world.slots { // perf21: rect vs geometry bounds of every slot
        let f = |b: Option<(Vec3, Vec3)>| b.map(|(a, b)| (a.x as i32, a.z as i32, b.x as i32, b.z as i32));
        log::info!("perf21 slot {:30} rect {:?} bounds {:?} variant {}", s.name, f(s.rect), f(s.bounds), s.variant);
    }
    let repeats: Vec<String> =
        world.slots.iter().filter(|s| s.loads > 1).map(|s| format!("{} x{}", s.name, s.loads)).collect();
    if repeats.is_empty() {
        log::info!("plan: no chunk was loaded twice while resident");
    } else {
        log::info!("plan: reloaded after an unload: {}", repeats.join(", "));
    }
    Ok(())
}

fn run() -> Result<()> {
    let args = parse_args()?;
    mods175::init(); // mods175: mods/ folder read before any game file
    let packfiles = find_packfiles(args.packfiles.as_deref());
    match &packfiles {
        Some(p) => log::info!("packfiles folder: {}", p.display()),
        None => log::warn!("no packfiles folder found (use --packfiles <dir> or set SR1_PACKFILES)"),
    }
    let assets = Arc::new(
        Assets::open(packfiles.as_deref().filter(|p| p.is_dir()), &args.loose, !args.no_bc)
            .context("opening game data")?,
    );
    if args.plan {
        return plan(&args, assets);
    }
    if let Some(name) = &args.mission_headless {
        return mission_headless(name, &assets); // lc01
    }
    if args.cutscene_check {
        return cutscene::shot::check(&assets); // cutscene9
    }
    let args = if args.cutscene.is_some() && args.screenshot.is_some() { cutscene::shot::shot_args(args, &assets) } else { args }; // cutscene9
    if let Some(out) = args.screenshot.clone() && !args.flow_test {
        return screenshot(&args, assets, &out);
    }
    creator::set_startup(args.creator_page.clone(), args.creator_look.clone()); // creator6
    app::run(args, assets)
}

fn main() {
    heap148::init(); // mem148
    let log_path = init_logging();
    mem147::keep176(); // world176
    log::info!(
        "stilwater {} starting; log file: {}",
        env!("CARGO_PKG_VERSION"),
        log_path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "(none)".into())
    );
    // audio12: --audio-sim = headless menu/walk/drive sound walk-through, exit
    if std::env::args().any(|a| a == "--audio-sim") {
        sfx::audio_sim();
        log::logger().flush();
        std::process::exit(0);
    }
    // audio12: --audio-dump <file> = XACT bank inventory, exit
    {
        let a: Vec<String> = std::env::args().collect();
        if let Some(i) = a.iter().position(|x| x == "--audio-dump") {
            let out = a.get(i + 1).cloned().unwrap_or_else(|| "out/audio12_cues.txt".into());
            if let Err(e) = audio::audio_dump(std::path::Path::new(&out)) {
                log::error!("audio-dump: {e:#}");
            }
            log::logger().flush();
            std::process::exit(0);
        }
    }
    // verify9: --audio-test = play a tone + SR1 cues, log device/frames, exit
    if std::env::args().any(|a| a == "--audio-test") {
        if let Err(e) = audio::audio_test(None) {
            log::error!("audio-test: {e:#}");
        }
        log::logger().flush();
        std::process::exit(0);
    }
    // cutscene10: --cs-audio-test <cue> [start s] = play a cutscene soundtrack 6 s, log frames, exit
    {
        let a: Vec<String> = std::env::args().collect();
        if let Some(i) = a.iter().position(|x| x == "--cs-audio-test") {
            let cue = a.get(i + 1).cloned().unwrap_or_else(|| "TSS_INTRO".into());
            let start = a.get(i + 2).and_then(|v| v.parse().ok()).unwrap_or(0.0);
            if let Err(e) = cutscene::audio_cs::play_test(&cue, start) {
                log::error!("cs-audio-test: {e}");
            }
            log::logger().flush();
            std::process::exit(0);
        }
    }
    let code = match run() {
        Ok(()) => 0,
        Err(e) => {
            log::error!("fatal: {e:#}");
            1
        }
    };
    // perf23: let background screenshot saves finish (max 5 s).
    for _ in 0..100 { if app::PNG_PENDING.load(std::sync::atomic::Ordering::SeqCst) == 0 { break; } std::thread::sleep(std::time::Duration::from_millis(50)); }
    if std::env::var("STILWATER_SR2EXIT56").map_or(true, |v| v.trim() != "0") { // sr2exit56
        let n = sr2_assets::drop_gpu56(); log::info!("sr2exit56: released {n} cached SR2 GPU textures before exit"); }
    log::info!("exit");
    log::logger().flush();
    // Exit right away: loader / index threads may still be busy and must not
    // keep the process alive.
    std::process::exit(code);
}
