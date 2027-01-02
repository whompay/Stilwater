// SPDX-License-Identifier: Apache-2.0
//! Characters and cars in the world.
//!
//! - The player body: the assembled default player (`sr-character`) drawn at the
//!   walk-mode capsule, GPU-skinned with locomotion clips picked by speed
//!   (idle / walk / run / sprint), cross-faded over [`BLEND_TIME`].
//! - `--demo-entities` (on by default; `--no-demo-entities` turns it off): once the
//!   player stands on the ground, a few gang members / civilians stand around
//!   and some parked cars are placed on the street next to the player.
//!
//! Everything is assembled and decoded on one background thread (the window
//! keeps running); textures and buffers are uploaded on the main thread as
//! each item arrives.

use crate::player::Player;
use glam::{Mat4, Quat, Vec3};
use sr_character::{Character, Locomotion};
use sr_formats::peg;
use sr_formats::vpp::PackSet;
use sr_render::{EntityDraw, EntityInstance, EntityShade, GpuModel, ModelVertex, Renderer, TextureData};
use sr_vehicle::Car;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

/// Cross-fade between locomotion clips (seconds).
const BLEND_TIME: f32 = 0.2;
/// NPC presets placed by the demo (missing ones are skipped).
const DEMO_NPCS: [&str; 5] =
    ["VK_X_M_Thug1-01", "PD_X_M_GenericYoung-01", "LC_X_M_Thug1-01", "WR_X_M_Thug1-01", "TS_X_M_Thug1-01"];
/// Cars parked by the demo.
pub(crate) const DEMO_CARS: [&str; 3] = ["car_4dr_standard08", "car_2dr_compact01", "car_2dr_exoticsports02"];

/// A decoded RGBA8 texture ready for upload.
pub(crate) struct Rgba {
    pub(crate) name: String,
    pub(crate) w: u32,
    pub(crate) h: u32,
    pub(crate) rgba: Vec<u8>,
}

pub(crate) struct LoadedChar {
    preset: String,
    pub(crate) ch: Character, // cutscene9: read by cutscene texture log
    pub(crate) textures: Vec<Rgba>,
    clips: Vec<(Locomotion, sr_anim::Anim)>,
    // s11-creator_idlepose: authored player-creator pose, separate from locomotion idle.
    creator_idle: Option<sr_anim::Anim>,
    /// people14: retail "walk variant N" clips of the anim set (peds pick one each).
    walk_variants: Vec<sr_anim::Anim>,
    /// people14: retail "stand b/c/d" idle clips.
    idle_variants: Vec<sr_anim::Anim>,
    /// perf23: textures already mip-mapped on the loader thread (see `prebuild_textures`).
    pre: Vec<TextureData>,
    /// sr2clothes188: SR2 clothes of the SR1 male player.
    sr2: Option<crate::sr2clothes188::Extra>,
}

impl LoadedChar {
    /// perf23: build mips/alpha class off the main thread (was 20-40 ms on the first ped frames).
    /// perf24: hand the prebuilt textures to a staged (multi-frame) uploader.
    pub(crate) fn take_pre(&mut self) -> Vec<TextureData> {
        std::mem::take(&mut self.pre)
    }

    pub(crate) fn prebuild_textures(&mut self) {
        let textures = std::mem::take(&mut self.textures);
        self.pre = textures
            .into_iter()
            .filter(|t| t.w > 0 && t.h > 0 && t.rgba.len() == (t.w * t.h * 4) as usize)
            .map(|t| TextureData::from_rgba(&t.name, t.w, t.h, t.rgba))
            .collect();
    }
}

pub(crate) struct LoadedCar {
    pub(crate) car: Car, // drive: shared with drive.rs
    pub(crate) textures: Vec<Rgba>,
}

enum Loaded {
    Char(Box<LoadedChar>),
    Car(Box<LoadedCar>),
}

/// A character uploaded to the GPU, with its clips.
pub(crate) struct GpuChar {
    pub(crate) preset: String,
    pub(crate) ch: Character,
    pub(crate) models: Vec<GpuModel>,
    scalp_hair: Vec<usize>,
    pub(crate) clips: HashMap<Locomotion, (sr_anim::Anim, f32)>,
    // s11-creator_idlepose: authored player-creator pose, separate from locomotion idle.
    pub(crate) creator_idle: Option<sr_anim::Anim>,
    /// people14: walk variant clips + root speed (m/s); [`Anim::variant`] `n > 0` uses `walk_variants[n - 1]`.
    pub(crate) walk_variants: Vec<(sr_anim::Anim, f32)>,
    /// people14: idle variants; [`Anim::idle_variant`] `n > 0` uses `idle_variants[n - 1]`.
    pub(crate) idle_variants: Vec<(sr_anim::Anim, f32)>,
}

impl GpuChar {
    pub(crate) fn push_instances<'a>(&'a self, hair: Option<&'a crate::sr2_wear::Wear50>, transform: Mat4, palette: &'a [Mat4], out: &mut Vec<EntityInstance<'a>>) {
        let attached = hair.is_some_and(|hair| hair.push(transform, &self.ch.rig, palette, out));
        for (i, model) in self.models.iter().enumerate() {
            if attached && self.scalp_hair.contains(&i) { continue; }
            out.push(EntityInstance { model, transform, palette: Some(palette), paint: [1.0; 3] });
        }
    }
}

pub(crate) struct GpuCar {
    pub(crate) name: String,
    pub(crate) model: GpuModel,
    /// Car origin to the lowest point (wheel bottoms), metres.
    pub(crate) ground_offset: f32,
    pub(crate) half_length: f32,
}

/// Animation state of one character instance.
#[derive(Clone, Copy)]
pub(crate) struct Anim {
    state: Locomotion,
    t: f32,
    prev: Option<(Locomotion, f32)>,
    blend: f32,
    /// people14: 0 = the set's main walk clip, n = `GpuChar::walk_variants[n - 1]`.
    pub(crate) variant: u8,
    /// people14: 0 = main stand clip, n = `GpuChar::idle_variants[n - 1]`.
    pub(crate) idle_variant: u8,
}

impl Anim {
    /// ally131 QA (#53): current locomotion state and clip time (logs only).
    /// npc152 CHASE152: walk <-> run of a chaser keeps the cycle position (feet stay in step) instead of restarting the new clip at 0.
    pub(crate) fn keep_phase152(&mut self, c: &GpuChar, state: Locomotion) {
        let loco = |s: Locomotion| matches!(s, Locomotion::Walk | Locomotion::Run | Locomotion::Sprint);
        if state == self.state || !loco(state) || !loco(self.state) { return; }
        let (Some(a), Some(b)) = (c.clips.get(&self.state), c.clips.get(&state)) else { return };
        let ph = (self.t / a.0.duration().max(1e-3)).rem_euclid(1.0);
        self.prev = Some((self.state, self.t));
        self.state = state;
        self.t = ph * b.0.duration();
        self.blend = 0.0;
    }
    pub(crate) fn qa131(&self) -> (Locomotion, f32) { (self.state, self.t) }
    pub(crate) fn new(state: Locomotion, t: f32) -> Self {
        Self { state, t, prev: None, blend: 1.0, variant: 0, idle_variant: 0 }
    }
}

struct Placed {
    char_index: usize,
    feet: Vec3,
    yaw: f32,
    anim: Anim,
    palette: Vec<Mat4>,
}

struct PlacedCar {
    car_index: usize,
    transform: Mat4,
}

pub struct Entities {
    rx: Option<Receiver<Loaded>>,
    player: Option<GpuChar>,
    npcs: Vec<GpuChar>,
    cars: Vec<GpuCar>,
    player_anim: Anim,
    player_palette: Vec<Mat4>,
    player_global: Vec<Mat4>, // combat: model-space pose (weapon in hand)
    player_transform: Mat4,
    player_visible: bool,
    pub(crate) wear50: crate::sr2_wear::Wear50,
    fem157: crate::fem157::Fem157, // fem157: SR2 female body over the SR1 player
    demo: bool,
    demo_placed: bool,
    placed: Vec<Placed>,
    placed_cars: Vec<PlacedCar>,
    logged_ready: bool,
    move_clips: crate::movement::MoveClips, // adopt1
    // adopt1: creator look (rebuilt on a worker) and the creator showcase spot
    packs_dir: Option<PathBuf>,
    look_rx: Option<Receiver<anyhow::Result<LoadedChar>>>,
    showcase: Option<(Vec3, f32)>,
    // cam143: customize pose (clip, state, time, weight, pose blended from) and the last shown pose.
    pose143: Option<(&'static sr_anim::Anim, String, f32, f32, Vec<Mat4>)>,
    player_global143: Option<Vec<Mat4>>,
    // s11-creator_idlepose: elapsed seconds in the creator pose clip.
    showcase_time: f32,
}

impl Entities {
    /// Starts the background loader. `packs_dir` is the packfiles folder.
    pub fn new(packs_dir: Option<PathBuf>, demo: bool) -> Self {
        let move_clips = crate::movement::MoveClips::new(packs_dir.clone()); // adopt1
        let look_dir = packs_dir.clone(); // adopt1
        let rx = packs_dir.map(|dir| {
            let (tx, rx) = channel();
            std::thread::Builder::new()
                .name("entities".into())
                .spawn(move || load_all(dir, demo, |l| tx.send(l).is_ok()))
                .ok();
            rx
        });
        if rx.is_none() {
            log::warn!("entities: no packfiles folder, player body and demo entities disabled");
        }
        Self {
            rx,
            player: None,
            npcs: Vec::new(),
            cars: Vec::new(),
            player_anim: Anim::new(Locomotion::Idle, 0.0),
            player_palette: Vec::new(),
            player_global: Vec::new(), // combat
            player_transform: Mat4::IDENTITY,
            player_visible: false,
            wear50: Default::default(), // wear51
            fem157: Default::default(), // fem157
            demo,
            demo_placed: false,
            placed: Vec::new(),
            placed_cars: Vec::new(),
            logged_ready: false,
            move_clips, // adopt1
            packs_dir: look_dir,
            look_rx: None,
            showcase: None,
            showcase_time: 0.0,
            pose143: None, // cam143
            player_global143: None,
        }
    }

    /// Whether the real player body is ready (the placeholder box can go).
    pub fn has_player_body(&self) -> bool {
        self.player.is_some()
    }

    /// Take everything the loader finished and upload it.
    fn receive(&mut self, renderer: &mut Renderer) {
        // adopt1: a body rebuilt for a creator look replaces the player's
        if let Some(rx) = &self.look_rx {
            match rx.try_recv() {
                Ok(Ok(c)) => {
                    if let Some(g) = upload_char(renderer, c) {
                        log::info!("entities: player look applied ({} parts)", g.models.len());
                        self.player = Some(g);
                    }
                    self.look_rx = None;
                }
                Ok(Err(e)) => {
                    log::warn!("entities: player look: {e:#}");
                    self.look_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.look_rx = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        let Some(rx) = &self.rx else { return };
        let mut done = false;
        loop {
            match rx.try_recv() {
                Ok(Loaded::Char(c)) => {
                    let c = *c;
                    if let Some(g) = upload_char(renderer, c) {
                        if g.preset == "player" {
                            log::info!("entities: player body ready ({} parts)", g.models.len());
                            self.player = Some(g);
                        } else {
                            log::info!("entities: NPC {} ready", g.preset);
                            self.npcs.push(g);
                        }
                    }
                }
                Ok(Loaded::Car(c)) => {
                    if let Some(g) = upload_car(renderer, *c) {
                        log::info!("entities: car {} ready", g.name);
                        self.cars.push(g);
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    done = true;
                    break;
                }
            }
        }
        if done {
            self.rx = None;
            if !self.logged_ready {
                self.logged_ready = true;
                log::info!("entities: loading finished ({} NPC presets, {} cars)", self.npcs.len(), self.cars.len());
            }
        }
    }

    /// The demo characters/cars have been placed (or the demo is off).
    pub fn demo_done(&self) -> bool {
        !self.demo || self.demo_placed
    }

    /// Whether the background loader is still running.
    pub fn loading(&self) -> bool {
        self.rx.is_some()
    }

    /// One frame: uploads, player body pose, demo placement and NPC poses.
    pub fn update(&mut self, dt: f32, player: &Player, renderer: &mut Renderer) {
        self.receive(renderer);
        self.fem157.receive(renderer); // fem157
        self.player_visible = (player.active && (!player.in_vehicle() || player.entering_vehicle()) || self.showcase.is_some()) && self.player.is_some(); // drive: hidden in a car (adopt1: after the entry clip)
        if let (true, Some(body)) = (self.player_visible, &self.player) {
            let speed = player.horizontal_speed();
            let state = if !player.grounded() {
                Locomotion::JumpAir
            } else if speed < 0.3 {
                Locomotion::Idle
            } else if speed < 2.6 {
                Locomotion::Walk
            } else if speed < 5.5 {
                Locomotion::Run
            } else {
                Locomotion::Sprint
            };
            self.player_global = advance_global(body, &mut self.player_anim, state, speed, dt); // combat
            // adopt1: the SR1 move state machine's clip replaces the speed pick
            // pers159: the look's SR2 walk style replaces the stock walk clip (stock clip if the style is not loaded)
            if let Some(g) = player.move_animation().and_then(|a| { let s = crate::pers159::swap(a); let r = s.as_ref().and_then(|s| self.move_clips.pose(body, s, speed, dt)); r.or_else(|| self.move_clips.pose(body, a, speed, dt)) }) {
                self.player_global = g;
            }
            // play141b STEER141 (#205): seated driver arms follow the steering
            if crate::movement::steer141_on() && player.move_animation().is_some_and(|a| a.name == "gml1_dr_dr") {
                let g = std::mem::take(&mut self.player_global);
                self.player_global = self.move_clips.steer141(body, g, player.steer141());
            }
            // s11-creator_idlepose: the creator's body uses the verified retail
            // pose clip, not the generic locomotion idle. The showcase flag is
            // only set by the creator frontend, so normal walk/drive animation
            // remains unchanged.
            if self.showcase.is_some() {
                if let Some(anim) = &body.creator_idle {
                    self.showcase_time = (self.showcase_time + dt).rem_euclid(anim.duration().max(1e-3));
                    self.player_global = anim.sample(&body.ch.rig, self.showcase_time);
                }
                // pers159: PERSONALITY tab open = the preview body walks the chosen style in place
                if let Some(c) = crate::pers159::preview_clip() && let Some(g) = self.move_clips.sample159(body, &c, crate::pers159::preview_time(dt)) {
                    self.player_global = g;
                } else if let Some(g) = crate::pers159::preview_action(&body.ch.rig, dt) {
                    self.player_global = g; // pers159: taunt / compliment preview (SR2 clip on the SR1 rig)
                }
            }
            // cam143: the retail customize pose while a store shows the player (blended in / out over 0.35 s)
            {
                let want = crate::shops::store_cam143::pose().filter(|_| self.showcase.is_none() && speed < 0.3 && player.grounded() && !player.in_vehicle());
                let on = want.is_some();
                if let Some((clip, name)) = want {
                    if self.pose143.as_ref().is_none_or(|p| p.1 != name) {
                        let from = self.player_global143.clone().unwrap_or_else(|| self.player_global.clone());
                        self.pose143 = Some((clip, name, 0.0, 0.0, from));
                    }
                }
                let mut gone = false;
                if let Some((clip, _, t, w, from)) = self.pose143.as_mut() {
                    *t = (*t + dt).rem_euclid(clip.duration().max(1e-3));
                    *w = if on { (*w + dt / 0.35).min(1.0) } else { *w - dt / 0.35 };
                    gone = *w <= 0.0;
                    if !gone {
                        let p = clip.sample(&body.ch.rig, *t);
                        let other = if on && from.len() == p.len() { &*from } else { &self.player_global };
                        if other.len() == p.len() { self.player_global = blend_global(other, &p, *w); }
                    }
                }
                if gone { self.pose143 = None; }
                self.player_global143 = self.pose143.is_some().then(|| self.player_global.clone());
            }
            // pers159: B / N taunt / compliment (SR2 clip retargeted onto the SR1 rig), fades out when moving / airborne / in a car
            if self.showcase.is_none() && let Some(g) = crate::pers159::game_pose(&body.ch.rig, &self.player_global, (speed > 0.6 && !crate::pers159::emote188_on()) || !player.grounded() || player.in_vehicle(), speed > 0.6, dt) {
                self.player_global = g;
            }
            self.player_palette = palette_of(body, &self.player_global);
            // body159: female stand idle (standing still unarmed / creator preview) + feet-on-ground (not seated in a vehicle)
            self.fem157.ctx159(((self.showcase.is_some() && crate::pers159::preview_clip().is_none()) || (self.showcase.is_none() && speed < 0.1 && player.grounded() && !player.in_vehicle() && self.pose143.is_none())) && !crate::pers159::acting(),
                self.showcase.is_some() || !player.in_vehicle() || player.entering_vehicle(), dt);
            knee_log(body, &self.player_global, player, speed, dt); // rag24: idle bent-knee diagnostic
            // Facing angle: 0 = -Z; the character model faces +Z at yaw 0.
            let (feet, facing) = self.showcase.unwrap_or_else(|| player.body_pose()); // adopt1: car door / creator spot
            let yaw = facing + std::f32::consts::PI;
            self.player_transform = Mat4::from_rotation_translation(Quat::from_rotation_y(yaw), feet);
            if let (None, Some(m)) = (self.showcase, player.body_transform()) {
                self.player_transform = m; // veh27: getting in / out / seated in a car
            }
        }
        if let Some(b) = self.player.as_ref() { self.fem157.pose(&b.ch.rig, &self.player_palette); } // fem157
        if self.demo && !self.demo_placed && player.active && player.on_ground() && !self.loading() {
            self.place_demo(player);
        }
        if !player.active {
            return;
        }
        for p in &mut self.placed {
            if let Some(c) = self.npcs.get(p.char_index) {
                p.palette = advance(c, &mut p.anim, Locomotion::Idle, 0.0, dt);
            }
        }
    }

    /// Put the demo NPCs in a half circle in front of the player and park the
    /// cars beside them, each on the ground found by a ray cast.
    fn place_demo(&mut self, player: &Player) {
        self.demo_placed = true;
        let origin = player.position();
        let face = player.facing();
        let fwd = Vec3::new(-face.sin(), 0.0, -face.cos());
        let right = Vec3::new(-fwd.z, 0.0, fwd.x);
        for (i, _) in self.npcs.iter().enumerate() {
            let a = (i as f32 - (self.npcs.len() as f32 - 1.0) * 0.5) * 0.45;
            let dir = fwd * a.cos() + right * a.sin();
            let spot = origin + dir * 4.0;
            let Some(y) = player.ground_at(spot) else { continue };
            let feet = Vec3::new(spot.x, y, spot.z);
            // Look at the player.
            let to = origin - feet;
            let yaw = to.x.atan2(to.z);
            self.placed.push(Placed {
                char_index: i,
                feet,
                yaw,
                anim: Anim::new(Locomotion::Idle, i as f32 * 0.37),
                palette: Vec::new(),
            });
        }
        let mut along = -6.0f32;
        // world121 (#88, STILWATER_DEMO121, default ON; =0 old): the 3rd demo car was parked overlapping a house front
        // (--drive QA shot ab85: hung nose-down on the facade). Each car's 4 corners (+-half length, +-1 m) must find
        // ground within 0.5 m of the centre, else the slot moves 2 m further along (up to 8 tries, then skipped). GUESSED.
        let demo121 = !std::env::var("STILWATER_DEMO121").is_ok_and(|v| v.trim() == "0");
        for (i, c) in self.cars.iter().enumerate() {
            let mut found = None;
            for _try in 0..if demo121 { 8 } else { 1 } {
                along += c.half_length + 1.2;
                let spot = origin + fwd * 9.0 + right * along;
                along += c.half_length + 1.2;
                let Some(y) = player.ground_at(spot) else { continue };
                // + nothing overhead (cast from 15 m above must land on the same ground: no roof / ceiling / facade;
                // the s119 QA shot ff_14 had demo cars inside the Friendly Fire gun shop, one at ceiling height).
                let clear = !demo121
                    || ([(1.0f32, 1.0f32), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0), (0.0, 0.0)].iter().all(|(a, b)| {
                        player.ground_at(spot + right * (a * c.half_length) + fwd * *b).is_some_and(|g| (g - y).abs() < 0.5)
                    }) && [(0.0f32, 0.0f32), (1.0, 0.0), (-1.0, 0.0)].iter().all(|(a, _)| {
                        player.ground_at(Vec3::new(spot.x, y + 12.0, spot.z) + right * (a * c.half_length)).is_some_and(|g| (g - y).abs() < 0.5)
                    }));
                if clear {
                    found = Some((spot, y));
                    break;
                }
                log::info!("demo121: demo car {i} slot at {spot:.1?} not clear (corner ground off by > 0.5 m or roof overhead), moving on");
                along -= c.half_length + 1.2 - 2.0; // next try 2 m further along
                along -= c.half_length + 1.2;
            }
            let Some((spot, y)) = found else { continue };
            // Parked across the player's view, nose to the right.
            let yaw = right.x.atan2(right.z);
            let t = Mat4::from_rotation_translation(Quat::from_rotation_y(yaw), Vec3::new(spot.x, y + c.ground_offset, spot.z));
            self.placed_cars.push(PlacedCar { car_index: i, transform: t });
        }
        log::info!("entities: demo placed {} characters and {} cars near {origin:?}", self.placed.len(), self.placed_cars.len());
    }

    /// adopt1: rebuild the player body for a creator look (worker thread;
    /// the old body stays until the new one is uploaded).
    pub(crate) fn set_player_look(&mut self, look: &crate::creator::PlayerLook) {
        self.load_player_look(look, true);
    }

    pub(crate) fn restore_player_look(&mut self, look: &crate::creator::PlayerLook, save: &str) {
        self.load_player_look(look, !crate::sr2_wear::has_saved_outfit(save));
    }

    fn load_player_look(&mut self, look: &crate::creator::PlayerLook, apply_head: bool) {
        crate::sr2_wear::set_creator_look(look, apply_head);
        self.dress143(look);
        self.fem157.set(crate::fem157::sr2_look_of(look)); // fem157
        crate::pers159::set_look(look); // pers159: walk style of this look
    }

    /// app143: rebuild the body for clothes / tattoos (store try-on, purchase); the SR2 hair attachment follows by itself.
    pub(crate) fn dress143(&mut self, look: &crate::creator::PlayerLook) {
        if crate::wear158::on() { self.fem157.set(crate::fem157::sr2_look_of(look)); } // wear158: store try-on / purchase / wardrobe dress her too
        let Some(dir) = self.packs_dir.clone() else { return };
        let look = look.clone();
        let (tx, rx) = channel();
        std::thread::Builder::new()
            .name("player-look".into())
            .spawn(move || {
                tx.send(load_look(dir, &look)).ok();
            })
            .ok();
        self.look_rx = Some(rx);
    }

    /// adopt1: a creator look is still being built.
    pub(crate) fn look_pending(&self) -> bool {
        self.look_rx.is_some() || self.fem157.pending() // fem157: also the SR2 female body
    }

    /// adopt1: draw the player body standing at `at` (feet, facing) while
    /// walk mode is off (the creator); None = normal.
    pub(crate) fn set_showcase(&mut self, at: Option<(Vec3, f32)>) {
        self.showcase = at;
        self.showcase_time = 0.0;
    }

    /// combat: the player's assembled body (rig, clips).
    pub(crate) fn player_body(&self) -> Option<&GpuChar> {
        self.player.as_ref()
    }

    /// combat: this frame's locomotion pose (model space, rig convention).
    pub(crate) fn player_global(&self) -> Option<&[Mat4]> {
        (self.player_visible && !self.player_global.is_empty()).then_some(self.player_global.as_slice())
    }

    /// combat: the body's model matrix.
    pub(crate) fn player_model(&self) -> Mat4 {
        self.player_transform
    }

    /// gun165 (#294): phase of the locomotion clip the body plays (RELAX151 / GUN165 lowered-gun layer phase lock).
    pub(crate) fn move_phase165(&self) -> Option<f32> {
        self.move_clips.phase165()
    }

    /// combat: replace this frame's body pose (weapon ready/fire/reload clips)
    /// and model matrix.
    pub(crate) fn override_player_pose(&mut self, global: &[Mat4], transform: Mat4) {
        self.fem157.busy159(); // body159: no female stand blend under a pose override
        if let Some(body) = &self.player {
            self.player_palette = palette_of(body, global);
            self.player_global = global.to_vec();
            self.player_transform = transform;
        }
    }

    /// drive: hand the parked demo cars (name, transform) over to drive.rs,
    /// which turns them into drivable vehicles; they are no longer drawn here.
    pub(crate) fn take_parked_cars(&mut self) -> Vec<(String, Mat4)> {
        let cars = &self.cars;
        self.placed_cars.drain(..).filter_map(|pc| cars.get(pc.car_index).map(|c| (c.name.clone(), pc.transform))).collect()
    }

    /// Upload the latest imported hairstyle and prepare appearance-shop stock.
    pub(crate) fn wear50_frame(&mut self, renderer: &mut sr_render::Renderer) {
        if self.player.is_some() { self.wear50.frame(renderer, self.player.as_ref().map(|p| &p.ch)); } // hairfit137: SR1 head for the fit
        self.fem157.receive(renderer); // fem157: after every pose override of this frame
        if let Some(b) = self.player.as_ref() { self.fem157.pose(&b.ch.rig, &self.player_palette); }
        if self.player_visible && let Some(b) = self.player.as_ref() { crate::fem157::qa_cam158(&b.ch.rig, &self.player_global, self.player_transform); } // arm158 QA cam (env only)
    }

    /// arm158: world offset from the SR1 hand to her drawn hand for an item held in that hand (zero for the male body).
    pub(crate) fn grip158(&self, left: bool) -> Vec3 {
        self.fem157.grip158(left, self.player_transform)
    }

    /// arm158: pose her body from the cutscene player actor's palette; true = draw it (push_fem157_cs158) instead of the SR1 body.
    pub(crate) fn fem157_cs158(&mut self, pal: &[Mat4]) -> bool {
        let Some(b) = self.player.as_ref() else { return false };
        if pal.len() != b.ch.rig.bones.len() { return false; }
        self.fem157.pose_cs(&b.ch.rig, pal)
    }

    /// arm158: her cutscene hand offsets (left, right; rig space) for held items.
    pub(crate) fn fem157_cs_grip158(&self) -> [Vec3; 2] {
        [self.fem157.grip_cs158(true), self.fem157.grip_cs158(false)]
    }

    /// arm158: her cutscene body instances.
    pub(crate) fn push_fem157_cs158<'a>(&'a self, transform: Mat4, out: &mut Vec<EntityInstance<'a>>) {
        self.fem157.push_cs(transform, out);
    }

    /// Everything to draw this frame.
    pub fn instances(&self) -> Vec<EntityInstance<'_>> {
        let mut out = Vec::new();
        if self.player_visible
            && let Some(body) = &self.player
        {
            if !self.fem157.push(self.player_transform, &mut out) { // fem157: SR2 female body instead
                body.push_instances(Some(&self.wear50), self.player_transform, &self.player_palette, &mut out);
            }
        }
        for p in &self.placed {
            let Some(c) = self.npcs.get(p.char_index) else { continue };
            if p.palette.is_empty() {
                continue;
            }
            let t = Mat4::from_rotation_translation(Quat::from_rotation_y(p.yaw), p.feet);
            for m in &c.models {
                out.push(EntityInstance { model: m, transform: t, palette: Some(&p.palette), paint: [1.0; 3] });
            }
        }
        const PAINT: [[f32; 3]; 4] = [[0.55, 0.08, 0.06], [0.08, 0.2, 0.5], [0.85, 0.85, 0.82], [0.1, 0.1, 0.1]];
        for (i, pc) in self.placed_cars.iter().enumerate() {
            let Some(c) = self.cars.get(pc.car_index) else { continue };
            out.push(EntityInstance { model: &c.model, transform: pc.transform, palette: None, paint: PAINT[i % PAINT.len()] });
        }
        out
    }

    /// s10-menu_life: borrow one already-loaded demo car for the frontend
    /// backdrop. No physics body is created; menu traffic is visual only.
    pub(crate) fn menu_car_instances<'a>(&'a self, transform: Mat4) -> Vec<EntityInstance<'a>> {
        let Some(car) = self.cars.iter().find(|c| DEMO_CARS.contains(&c.name.as_str())) else {
            return Vec::new();
        };
        vec![EntityInstance {
            model: &car.model,
            transform: transform * Mat4::from_translation(Vec3::Y * car.ground_offset),
            palette: None,
            paint: [0.55, 0.08, 0.06],
        }]
    }
}

/// Advance a character's clip by `dt` (scaled to its speed) and return the palette.
impl Anim {
    /// npc20: current locomotion state (walk/idle hysteresis in peds.rs).
    pub(crate) fn state(&self) -> Locomotion {
        self.state
    }
}

pub(crate) fn advance(c: &GpuChar, a: &mut Anim, state: Locomotion, speed: f32, dt: f32) -> Vec<Mat4> {
    let g = advance_global(c, a, state, speed, dt); // combat: split so the pose is available
    palette_of(c, &g)
}

/// combat: skinning palette of a model-space pose (bind pose when empty).
pub(crate) fn palette_of(c: &GpuChar, global: &[Mat4]) -> Vec<Mat4> {
    if global.is_empty() { c.ch.bind_palette() } else { c.ch.palette_from_global(global) }
}

/// [`advance`] returning the model-space pose (empty = no clip, bind pose).
pub(crate) fn advance_global(c: &GpuChar, a: &mut Anim, state: Locomotion, speed: f32, dt: f32) -> Vec<Mat4> {
    // people12 (s12-npc_anim): a missing state falls back to any loaded locomotion clip, never the bind pose.
    let state = [state, Locomotion::Idle, Locomotion::Walk, Locomotion::Run, Locomotion::Sprint, Locomotion::JumpAir]
        .into_iter()
        .find(|candidate| c.clips.contains_key(candidate))
        .unwrap_or(Locomotion::Idle);
    if state != a.state {
        a.prev = Some((a.state, a.t));
        a.state = state;
        a.t = 0.0;
        a.blend = 0.0;
    }
    let rate = |s: Locomotion, clip_speed: f32| match s {
        Locomotion::Walk | Locomotion::Run | Locomotion::Sprint if clip_speed > 0.1 && speed > 0.1 => {
            (speed / clip_speed).clamp(0.5, 2.0)
        }
        _ => 1.0,
    };
    // people14: per-instance walk variant.
    let variant = a.variant;
    let idle_variant = a.idle_variant;
    let clip = |s: Locomotion| -> Option<&(sr_anim::Anim, f32)> {
        if s == Locomotion::Walk && variant > 0 && let Some(v) = c.walk_variants.get(variant as usize - 1) {
            return Some(v);
        }
        if s == Locomotion::Idle && idle_variant > 0 && let Some(v) = c.idle_variants.get(idle_variant as usize - 1) {
            return Some(v);
        }
        c.clips.get(&s)
    };
    let step = |s: Locomotion, t: &mut f32| {
        if let Some((anim, cs)) = clip(s) {
            *t += dt * rate(s, *cs);
            let d = anim.duration().max(1e-3);
            *t = if s.loops() { t.rem_euclid(d) } else { t.min(d) };
        }
    };
    step(a.state, &mut a.t);
    if let Some((ps, pt)) = &mut a.prev {
        step(*ps, pt);
    }
    a.blend = (a.blend + dt / BLEND_TIME).min(1.0);
    let Some((anim, _)) = clip(a.state) else { return Vec::new() };
    let cur = anim.sample(&c.ch.rig, a.t);
    let global = match a.prev {
        Some((ps, pt)) if a.blend < 1.0 => match clip(ps) {
            Some((pa, _)) => {
                let prev = pa.sample(&c.ch.rig, pt);
                blend_global(&prev, &cur, a.blend)
            }
            None => cur,
        },
        _ => {
            a.prev = None;
            cur
        }
    };
    global
}

/// Blend two sets of model-space bone matrices (decomposed TRS, slerped rotations).
pub(crate) fn blend_global(a: &[Mat4], b: &[Mat4], w: f32) -> Vec<Mat4> {
    a.iter()
        .zip(b)
        .map(|(ma, mb)| {
            let (sa, ra, ta) = ma.to_scale_rotation_translation();
            let (sb, rb, tb) = mb.to_scale_rotation_translation();
            Mat4::from_scale_rotation_translation(sa.lerp(sb, w), ra.slerp(rb, w), ta.lerp(tb, w))
        })
        .collect()
}

// ---------------------------------------------------------------- loading

fn load_all(dir: PathBuf, demo: bool, mut send: impl FnMut(Loaded) -> bool) {
    let t = std::time::Instant::now();
    let packs = match PackSet::open_dir(&dir) {
        Ok(p) => Arc::new(p),
        Err(e) => {
            log::error!("entities: cannot open {}: {e}", dir.display());
            return;
        }
    };
    let assets = sr_character::Assets::from_packset(packs.clone());
    let mut presets = vec!["player"];
    // npc19 (coord19/qa19): the 5 demo gang NPCs stood in a half circle 4 m in front of the player,
    // staring at him, and popped in ~20 s after start in the normal game - retail has nobody there.
    // Off by default (STILWATER_DEMO_NPCS=1 restores); the parked demo cars stay (drive.rs uses
    // them as the player's cars) and now load right after the player body, so they appear sooner.
    if demo && std::env::var("STILWATER_DEMO_NPCS").is_ok_and(|v| v != "0") {
        presets.extend(DEMO_NPCS);
    }
    for preset in presets {
        // look24: the default player body is built like the creator builds it (build_look:
        // skin Diffuse_Color fix, hair colour, skin tone) - the raw player spec kept the orange
        // skin tint (1, 0.64, 0.5) sRGB-decoded to (1, 0.37, 0.21) = the user's ORANGE player in
        // the normal game. STILWATER_LOOK24=0 = old raw spec.
        if preset == "player" && std::env::var("STILWATER_LOOK24").as_deref() != Ok("0") {
            match crate::creator::look_from_text_in(&dir, "").map_err(|e| anyhow::anyhow!("{e}")).and_then(|l| load_look(dir.clone(), &l)) {
                Ok(c) => {
                    log::info!("look24: default player built from the creator default look");
                    if !send(Loaded::Char(Box::new(c))) {
                        return;
                    }
                    continue;
                }
                Err(e) => log::warn!("look24: default player look failed ({e}), raw player spec"),
            }
        }
        match load_char(&assets, preset) {
            Ok(c) => {
                if !send(Loaded::Char(Box::new(c))) {
                    return;
                }
            }
            Err(e) => log::warn!("entities: {preset}: {e}"),
        }
    }
    if demo {
        for name in DEMO_CARS {
            match load_car(&packs, name) {
                Ok(c) => {
                    if !send(Loaded::Car(Box::new(c))) {
                        return;
                    }
                }
                Err(e) => log::warn!("entities: {name}: {e}"),
            }
        }
    }
    log::info!("entities: background load took {:.1}s", t.elapsed().as_secs_f32());
}

/// adopt1: the player body for a creator look.
fn load_look(dir: PathBuf, look: &crate::creator::PlayerLook) -> anyhow::Result<LoadedChar> {
    // creator6: shared assets (loaded once), morphs + head items + hair/eye colour + skin tone
    let t0 = std::time::Instant::now();
    let (assets, mut ch, tex) = crate::creator::build_look_in(&dir, look).map_err(|e| anyhow::anyhow!("{e}"))?;
    let sr2 = crate::sr2clothes188::dress_male(&dir, &mut ch, look);
    let textures = tex.into_iter().map(|t| Rgba { name: t.name, w: t.width, h: t.height, rgba: t.rgba }).collect();
    log::info!("entities: look built in {:.2}s ({})", t0.elapsed().as_secs_f32(), look);
    let mut clips = Vec::new();
    for s in [Locomotion::Idle, Locomotion::Walk, Locomotion::Run, Locomotion::Sprint, Locomotion::JumpAir] {
        if let Ok((_, anim)) = assets.locomotion_clip(&ch.anim_set, s) {
            clips.push((s, anim));
        }
    }
    let creator_idle = assets.anim(crate::creator::CREATOR_IDLE_CLIP).ok();
    Ok(LoadedChar { preset: "player".to_string(), ch, textures, clips, creator_idle, walk_variants: Vec::new(), idle_variants: Vec::new(), pre: Vec::new(), sr2 })
}

pub(crate) fn load_char(assets: &sr_character::Assets, preset: &str) -> anyhow::Result<LoadedChar> {
    let ch = Character::assemble(assets, preset).map_err(|e| anyhow::anyhow!("assemble: {e}"))?;
    let textures = ch
        .load_textures(assets)
        .into_iter()
        .map(|(name, t)| Rgba { name, w: t.width as u32, h: t.height as u32, rgba: t.rgba.clone() })
        .collect();
    let mut clips = Vec::new();
    for s in [Locomotion::Idle, Locomotion::Walk, Locomotion::Run, Locomotion::Sprint, Locomotion::JumpAir] {
        match assets.locomotion_clip(&ch.anim_set, s) {
            Ok((_, anim)) => clips.push((s, anim)),
            Err(e) => log::warn!("entities: {preset}: {e}"),
        }
    }
    let creator_idle = (preset == "player")
        .then(|| assets.anim(crate::creator::CREATOR_IDLE_CLIP).ok())
        .flatten();
    // people14: ambient peds get the retail walk variants (the player keeps its one walk).
    let variants = |s: Locomotion| -> Vec<sr_anim::Anim> {
        if preset == "player" {
            return Vec::new();
        }
        let names = assets.locomotion_variants(&ch.anim_set, s);
        names.iter().skip(1).take(8).filter_map(|n| assets.anim(n).ok()).collect()
    };
    let walk_variants = variants(Locomotion::Walk);
    let idle_variants = variants(Locomotion::Idle);
    Ok(LoadedChar { preset: preset.to_string(), ch, textures, clips, creator_idle, walk_variants, idle_variants, pre: Vec::new(), sr2: None })
}

pub(crate) fn load_car(packs: &PackSet, name: &str) -> anyhow::Result<LoadedCar> {
    let (name, _variant178) = crate::gang178::variant178(name); // gang178: 'car@variant'
    let data = packs.read(&format!("{name}.car_xbox2")).map_err(|e| anyhow::anyhow!("read: {e}"))?;
    let car = crate::carvar150::build(packs.read(&format!("{name}.xtbl")).ok(), name, &data).map_err(|e| anyhow::anyhow!("parse: {e}"))?; // rend150 CARVAR150
    let mut wanted: Vec<String> = (0..car.materials.len())
        .flat_map(|m| {
            use sr_vehicle::material::{DIRT_MASK, DIRT_PATTERN, NORMAL, SPECULAR};
            // cars25: + normal / spec / dirt layers
            [car.diffuse_texture(m), car.decal_texture(m), car.slot_texture(m, NORMAL), car.slot_texture(m, SPECULAR), car.slot_texture(m, DIRT_MASK), car.slot_texture(m, DIRT_PATTERN), car.slot_texture(m, 0x5c9f_f0a8).filter(|_| crate::drive::dcl2_131_on())] // car131c DCL2131: + Decal_Map_2
        })
        .flatten()
        .map(|s| s.to_ascii_lowercase())
        .collect();
    wanted.sort();
    wanted.dedup();
    let mut out: HashMap<String, Rgba> = HashMap::new();
    let take = |data: &[u8], out: &mut HashMap<String, Rgba>| {
        let Ok(entries) = peg::entries(data) else { return };
        for e in entries {
            let key = e.name.to_ascii_lowercase();
            if !wanted.contains(&key) || out.contains_key(&key) {
                continue;
            }
            // Decodes mostly black with the current PEG reader; white by name.
            if key.starts_with("misc-white") {
                out.insert(key.clone(), Rgba { name: key, w: 1, h: 1, rgba: vec![255; 4] });
                continue;
            }
            if let Ok(t) = peg::decode(data, &e) {
                out.insert(key.clone(), Rgba { name: key, w: t.width as u32, h: t.height as u32, rgba: t.rgba });
            }
        }
    };
    let t0 = std::time::Instant::now(); // cars53
    if let Ok(d) = packs.read(&format!("{name}.peg_xbox2")) {
        take(&d, &mut out);
    }
    // cars53: the stock SR1 cars miss their shared textures in their own PEG and the scan below reads +
    // inflates ~1,900 PEGs (783 MB) before it reaches always_loaded.peg_xbox2 where all of them are
    // (Codex cx5_cars53_sr1_car_load53) = the ~11 s SR1 car load. Look there first (bytes shared by
    // every car load); the full scan stays for names still missing. STILWATER_CARLOAD53=0 = old.
    let mut scanned = false;
    if carload53_on() && wanted.iter().any(|w| !out.contains_key(w)) {
        static SHARED: std::sync::OnceLock<Option<Vec<u8>>> = std::sync::OnceLock::new();
        if let Some(d) = SHARED.get_or_init(|| packs.read("always_loaded.peg_xbox2").ok()) {
            take(d, &mut out);
        }
    }
    if wanted.iter().any(|w| !out.contains_key(w)) {
        scanned = true;
        for (a, e) in packs.by_extension("peg_xbox2") {
            if wanted.iter().all(|w| out.contains_key(w)) {
                break;
            }
            let Ok(data) = a.read(e) else { continue };
            let Ok(entries) = peg::entries(&data) else { continue };
            if entries.iter().any(|x| {
                let k = x.name.to_ascii_lowercase();
                wanted.contains(&k) && !out.contains_key(&k)
            }) {
                take(&data, &mut out);
            }
        }
    }
    let missing = wanted.iter().filter(|w| !out.contains_key(*w)).count();
    log::info!("cars53 load_car {name}: {} textures, {missing} missing, full PEG scan {scanned}, {} ms", out.len(), t0.elapsed().as_millis());
    Ok(LoadedCar { car, textures: out.into_values().collect() })
}

/// cars53: STILWATER_CARLOAD53=0 = old SR1 car texture lookup (own PEG, then every PEG in pack order).
fn carload53_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_CARLOAD53").is_ok_and(|v| v.trim() == "0"))
}

// ---------------------------------------------------------------- upload

pub(crate) fn upload_textures(renderer: &mut Renderer, textures: Vec<Rgba>) -> Vec<Arc<sr_render::GpuTexture>> {
    textures
        .into_iter()
        .filter(|t| t.w > 0 && t.h > 0 && t.rgba.len() == (t.w * t.h * 4) as usize)
        .map(|t| renderer.upload_texture(&TextureData::from_rgba_auto(&t.name, t.w, t.h, t.rgba))) // cars25: tgn -> Rg8
        .collect()
}

/// face117: (spec power, spec alpha, wrap) for SR1 skin, all GUESSED; env STILWATER_FACE117_SPEC=power,alpha and
/// STILWATER_FACE117_WRAP for tuning.
fn face117_params() -> (f32, f32, f32) {
    static P: std::sync::OnceLock<(f32, f32, f32)> = std::sync::OnceLock::new();
    *P.get_or_init(|| {
        let sp: Vec<f32> = std::env::var("STILWATER_FACE117_SPEC").ok().map(|v| v.split(',').filter_map(|x| x.trim().parse().ok()).collect()).unwrap_or_default();
        let wr = std::env::var("STILWATER_FACE117_WRAP").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0.5);
        (sp.first().copied().unwrap_or(24.0), sp.get(1).copied().unwrap_or(0.35), wr)
    })
}

/// rend151 LENS151 switch (#277): STILWATER_LENS151=0 = old (sunglass lenses on the generic car-glass branch).
fn lens151_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_LENS151").map_or(true, |v| v.trim() != "0"))
}

/// vis153 GLASS153 switch (#282): STILWATER_GLASS153=0 = old (untextured glass-colour materials under other shaders drawn opaque white).
fn glass153_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_GLASS153").map_or(true, |v| v.trim() != "0"))
}

pub(crate) fn upload_char(renderer: &mut Renderer, c: LoadedChar) -> Option<GpuChar> {
    // Keep the textures alive until the models hold them.
    let t147 = std::time::Instant::now(); // perf147: split timing (log only, > 20 ms)
    let mut _tex = upload_textures(renderer, c.textures);
    _tex.extend(c.pre.iter().map(|t| renderer.upload_texture(t))); // perf23
    let tex_ms = t147.elapsed().as_secs_f32() * 1000.0;
    let mut models = Vec::new();
    let mut scalp_hair = Vec::new();
    for part in &c.ch.parts {
        let draws: Vec<EntityDraw> = part
            .draws
            .iter()
            .filter_map(|d| {
                let m = part.materials.get(d.material)?;
                let tint = [m.tint[0], m.tint[1], m.tint[2]];
                let (shade, texture, second, cutoff) = match m.kind {
                    sr_character::MaterialKind::Hidden => return None,
                    // scene25 (user s25 item 4): untextured shader 0xfcae7df7 = vehicle window glass on cmesh props
                    // (cs_lc_gangcar windshield drew as an opaque white slab hiding the passenger). STILWATER_CS_GLASS=0 = old.
                    sr_character::MaterialKind::Opaque if m.diffuse.is_none() && m.shader == 0xfcae_7df7 && std::env::var("STILWATER_CS_GLASS").as_deref() != Ok("0") => (EntityShade::Glass, None, None, 0.0),
                    // vis153 GLASS153 (#282 USER s152 'windows COMPLETELY WHITE in cutscenes'): vk01_kidnapper car cs4drstd_vk windows =
                    // material 7e8b5ae5 under shader 0xee1bd219 (no diffuse, glass colour const) -> glass too. STILWATER_GLASS153=0 = old.
                    sr_character::MaterialKind::Opaque if m.glass153 && glass153_on() => (EntityShade::Glass, None, None, 0.0), // vis153
                    sr_character::MaterialKind::Opaque => (EntityShade::Lit, m.diffuse.clone(), None, 0.0),
                    sr_character::MaterialKind::AlphaTest => (EntityShade::PackedHair, m.diffuse.clone(), None, 0.5),
                    sr_character::MaterialKind::Hair => {
                        (EntityShade::OpacityHair, m.diffuse.clone(), m.opacity.clone(), 0.5)
                    }
                };
                let mut ed = EntityDraw {
                    first: d.first,
                    count: d.count,
                    shade,
                    texture,
                    second,
                    tint,
                    paint: false,
                    alpha_cutoff: cutoff,
                    ..Default::default() // cars25
                };
                // rend151 LENS151 (#277 Gat's sunglasses 'flat lavender sticker'): env-glass lenses get their own glass branch
                // (entity.wgsl fs_entity_glass kind 4 / flag 4): retail glass colour + reflection amount. =0 = old generic glass.
                if shade == EntityShade::Glass && lens151_on() && let Some(g) = m.glass151 {
                    ed.car = 4.0;
                    ed.car_refl = [g[3], 0.0, 0.0, 0.0];
                    ed.car_spec = [g[0], g[1], g[2], 4.0];
                }
                // face117: SR1 skin = retail specular map (Blinn spec) + subsurface map (soft wrap light), entity.wgsl kind 4.
                // Map names VERIFIED (pc_body.cmesh); spec power/alpha/colour and wrap GUESSED (SR1 skin PS constants not decoded).
                if shade == EntityShade::Lit && (m.spec.is_some() || m.subsurf.is_some()) && sr_character::assemble::face117() {
                    let (pw, al, wr) = face117_params();
                    ed.spec = m.spec.clone();
                    ed.dirt = m.subsurf.clone(); // etex_d slot (dirt amount stays 0 on characters)
                    ed.light60 = [pw, if m.spec.is_some() { al } else { 0.0 }, wr, 4.0];
                    ed.light60c = [1.0, 0.95, 0.9, if m.subsurf.is_some() { 1.0 } else { 0.0 }];
                }
                Some(ed)
            })
            .collect();
        let bytes: &[u8] = bytemuck::cast_slice(&part.vertices);
        if let Some(m) = renderer.upload_skinned(&part.mesh, bytes, &part.indices, &draws) {
            if c.preset == "player" && part.mesh.to_ascii_lowercase().starts_with("htop") {
                scalp_hair.push(models.len());
            }
            models.push(m);
        }
    }
    if let Some(x) = c.sr2 { models.extend(crate::sr2clothes188::upload(renderer, x)); } // sr2clothes188
    let all_ms = t147.elapsed().as_secs_f32() * 1000.0;
    if all_ms > 20.0 {
        log::warn!("perf147: upload_char {} took {all_ms:.1} ms (textures {tex_ms:.1}, skinned parts {:.1}, {} parts)", c.preset, all_ms - tex_ms, models.len());
    }
    if models.is_empty() {
        log::warn!("entities: {}: nothing to draw", c.preset);
        return None;
    }
    let clips = c
        .clips
        .into_iter()
        .map(|(s, a)| {
            let speed = a.root_motion_translation.length() / a.duration().max(1e-3);
            (s, (a, speed))
        })
        .collect();
    let speed_of = |a: &sr_anim::Anim| a.root_motion_translation.length() / a.duration().max(1e-3);
    // people14: keep only variants that really move (a walk clip with no root motion would slide).
    let walk_variants = c.walk_variants.into_iter().map(|a| { let s = speed_of(&a); (a, s) }).filter(|(_, s)| *s > 0.3 && *s < 3.0).collect();
    let idle_variants = c.idle_variants.into_iter().map(|a| (a, 0.0)).collect();
    Some(GpuChar { preset: c.preset, ch: c.ch, models, scalp_hair, clips, creator_idle: c.creator_idle, walk_variants, idle_variants })
}

/// corpse188: a body without GPU models (tests: poses only).
#[cfg(test)]
pub(crate) fn bare_char188(c: LoadedChar) -> GpuChar {
    let clips = c.clips.into_iter().map(|(s, a)| { let v = a.root_motion_translation.length() / a.duration().max(1e-3); (s, (a, v)) }).collect();
    GpuChar { preset: c.preset, ch: c.ch, models: Vec::new(), scalp_hair: Vec::new(), clips, creator_idle: None, walk_variants: Vec::new(), idle_variants: Vec::new() }
}

pub(crate) fn upload_car(renderer: &mut Renderer, c: LoadedCar) -> Option<GpuCar> {
    let _tex = upload_textures(renderer, c.textures);
    let car = &c.car;
    let mut geo = car.body.clone();
    for p in car.parts.iter().filter(|p| p.visible) {
        let mut g = p.geometry.clone();
        g.transform(&p.world);
        geo.append(&g);
    }
    let n = geo.positions.len();
    let vertices: Vec<ModelVertex> = (0..n)
        .map(|i| ModelVertex {
            pos: geo.positions[i],
            normal: geo.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]),
            uv: geo.uvs.get(i).copied().unwrap_or_default(),
            uv1: geo.uvs1.get(i).copied().unwrap_or_default(),
            uv2: geo.uvs2.get(i).copied().unwrap_or_default(), // car131c DCL2131
        })
        .collect();
    let draws: Vec<EntityDraw> = geo
        .draws
        .iter()
        .map(|&(first, count, mat)| {
            let m = mat as usize;
            let diffuse = car.diffuse_texture(m).map(str::to_ascii_lowercase);
            let shader = car.materials.get(m).map(|x| x.shader).unwrap_or(0);
            let glass = diffuse.is_none()
                && (shader == sr_vehicle::material::WINDOW_SHADER
                    || shader == sr_vehicle::material::MIRROR_SHADER
                    || car.materials.get(m).is_some_and(|x| x.texture(sr_vehicle::material::DIFFUSE).is_none()));
            EntityDraw {
                first,
                count,
                shade: if glass { EntityShade::Glass } else { EntityShade::Lit },
                texture: diffuse.clone(),
                second: crate::drive::decal130(car.decal_texture(m).map(str::to_ascii_lowercase)), // car130
                tint: crate::drive::car_tint(&car, m, diffuse.is_none(), glass), // look26
                paint: crate::drive::car_paint(&car, m), // look26
                alpha_cutoff: if diffuse.is_some() { 0.3 } else { 0.0 },
                ..crate::drive::car_layers(&car, m, glass) // cars25
            }
        })
        .collect();
    let model = renderer.upload_model(&car.name, &vertices, &geo.indices, &draws)?;
    let lowest = geo.positions.iter().map(|p| p[1]).fold(f32::MAX, f32::min);
    let ground_offset = if lowest.is_finite() { -lowest } else { 0.0 };
    let half_length = ((car.bbox_max.z - car.bbox_min.z).abs() * 0.5).max(1.5);
    Some(GpuCar { name: car.name.clone(), model, ground_offset, half_length })
}

/// rag24: STILWATER_KNEELOG=1 logs the player's knee flexion / pelvis height every 2 s
/// (TASK idle bent legs): angle between thigh->calf and calf->foot in degrees.
fn knee_log(body: &GpuChar, g: &[Mat4], player: &Player, speed: f32, dt: f32) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("STILWATER_KNEELOG").is_ok_and(|v| v == "1")) {
        return;
    }
    thread_local!(static T: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) });
    let t = T.with(|c| { let v = c.get() + dt; c.set(if v > 2.0 { 0.0 } else { v }); v });
    if t <= 2.0 {
        return;
    }
    let rig = &body.ch.rig;
    let p = |n: &str| rig.find(n).and_then(|i| g.get(i)).map(|m| m.w_axis.truncate());
    let mut out = String::new();
    for side in ["L", "R"] {
        if let (Some(th), Some(ca), Some(fo)) = (p(&format!("{side}-Thigh")), p(&format!("{side}-Calf")), p(&format!("{side}-Foot"))) {
            let a = (ca - th).normalize_or_zero().angle_between((fo - ca).normalize_or_zero()).to_degrees();
            out.push_str(&format!(" {side} knee {a:.1} deg thigh {th:.2?} foot {fo:.2?};"));
        }
    }
    let pel = p("Pelvis").map_or(0.0, |v| v.y);
    let clip = player.move_animation().map(|a| a.name.clone()).unwrap_or_default();
    let head = p("Head").map_or(0.0, |v| v.y); // qa35: swim float check
    log::info!("rag24 KNEE speed {speed:.2} clip '{clip}' pelvis_y {pel:.3} head_y {head:.3}{out}");
}
