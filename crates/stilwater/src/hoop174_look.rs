// SPDX-License-Identifier: Apache-2.0
//! look174 (USER s174 #310: "make it a bit more sexy ... I want this to feel like it's supposed to be a native basketball
//! videogame"): presentation of the basketball mode, child module of hoop171.rs. STILWATER_LOOK174 (default ON, =0 = s173 look).
//!  - court art: a resurfaced acrylic court painted over the retail asphalt (fence-to-fence overlay mesh, 2048x1024 texture
//!    generated once on a worker thread): purple out-of-bounds band, slate-blue field, lighter 3-pt zone, Saints-purple keys and
//!    centre circle with a gold fleur-de-lis, crisp 5 cm lines (sidelines, baselines, half line, 3-pt arcs at R3, keys, FT
//!    circles, restricted arcs, hash marks), subtle wear (value noise, worn line paint). Visible whenever the court is near.
//!  - floodlights: 4 corner poles (our mesh) with lamp heads; at dusk / night real spot lights (renderer local light slots)
//!    + self-lit lamp faces + soft additive halo cards.
//!  - grade: while a game runs, a broadcast colour grade on top of the user's post settings (contrast, vibrance, warmth,
//!    vignette), restored at the end.
//!  - camera: elevated broadcast sideline cam (7 m up, 2.9 m outside the south fence so the fence top never crosses the frame,
//!    slides with the play, eases tighter on shots / drives, widens for 3v3 spread); a 3.6 s pre-tip intro (low crane shot
//!    from behind the far key rising to the broadcast angle) with the matchup card.
//!  - HUD (mission/hud.rs child hoop174_look_hud.rs): broadcast scorebug, arc meter, toasts, pass icons, box score.
//!  - user ring: team-colour ring under the controlled player (self-lit floor mesh), thin rings under teammates.
//! All art / numbers GUESSED (SR1 has no basketball); the court is the retail Projects court (positions VERIFIED in hoop171).
use super::*;
use crate::mission::hud::{EvHud174, LookHud174, PlayerHud174, TeamHud174};
use sr_render::texture::{AlphaMode, TexFormat, TextureData};
use super::hoop175_load::{START_M, on175}; // world175

pub(in crate::app) fn on174() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    on() && *ON.get_or_init(|| std::env::var("STILWATER_LOOK174").map_or(true, |v| v.trim() != "0"))
}

/// court overlay bounds (fence box inset 0.15 m), world x / z
const OX: [f32; 2] = [FX[0] + 0.15, FX[1] - 0.15];
const OZ: [f32; 2] = [FZ[0] + 0.15, FZ[1] - 0.15];
const TEX_W: usize = 2048;
const TEX_H: usize = 1024;
/// intro length (s): the game sim holds while it runs
pub(in crate::app) const INTRO: f32 = 3.6;
const COURT_TEX: &str = "look174_court.tga";
const FLARE_TEX: &str = "look174_flare.tga";

static HOLD: AtomicBool = AtomicBool::new(false);
/// slow motion for the big moments (f32 bits; 1.0 = off): app.rs scales the frame dt with it
static SLOW: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3f80_0000);
pub(in crate::app) fn look174_timescale() -> f32 {
    if !on174() {
        return 1.0;
    }
    f32::from_bits(SLOW.load(Ordering::Relaxed)).clamp(0.2, 1.0)
}
/// The intro runs: no player keys, no game sim.
pub(in crate::app) fn holding() -> bool {
    HOLD.load(Ordering::Relaxed)
}
/// hoop171_play: hold the game while the intro runs (s since start).
pub(in crate::app) fn hold(started: f32) -> bool {
    on174() && started < INTRO && !qa_nointro()
}
fn qa_nointro() -> bool {
    std::env::var("STILWATER_LOOK174_NOINTRO").is_ok_and(|v| v.trim() == "1")
}

// ------------------------------------------------------------------ court texture (worker thread)
fn h2(x: i32, z: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343) ^ (z as u32).wrapping_mul(0xd816_3841) ^ seed.wrapping_mul(0xcb1a_b31f);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    (h & 0xffff) as f32 / 65535.0
}
fn vnoise(x: f32, z: f32, scale: f32, seed: u32) -> f32 {
    let (fx, fz) = (x / scale, z / scale);
    let (ix, iz) = (fx.floor(), fz.floor());
    let (mut tx, mut tz) = (fx - ix, fz - iz);
    tx = tx * tx * (3.0 - 2.0 * tx);
    tz = tz * tz * (3.0 - 2.0 * tz);
    let (ix, iz) = (ix as i32, iz as i32);
    let a = h2(ix, iz, seed) * (1.0 - tx) + h2(ix + 1, iz, seed) * tx;
    let b = h2(ix, iz + 1, seed) * (1.0 - tx) + h2(ix + 1, iz + 1, seed) * tx;
    a * (1.0 - tz) + b * tz
}

/// The fleur-de-lis (local units, y up, ~1.0 tall): < 0 inside.
fn fleur(lx: f32, ly: f32) -> f32 {
    let circ = |cx: f32, cy: f32, r: f32| ((lx - cx).powi(2) + (ly - cy).powi(2)).sqrt() - r;
    let yy = (ly - 0.15) / 1.9;
    let mut f = (((lx - 0.36).powi(2) + yy * yy).sqrt() - 0.56).max(((lx + 0.36).powi(2) + yy * yy).sqrt() - 0.56).max(-ly);
    for s in [1.0f32, -1.0] {
        let horn = circ(s * 0.42, 0.30, 0.40).max(-circ(s * 0.56, 0.20, 0.32)).max(-(ly + 0.03));
        f = f.min(horn);
        let lob = circ(s * 0.26, -0.30, 0.22).max(-circ(s * 0.36, -0.24, 0.17)).max(ly + 0.12);
        f = f.min(lob);
    }
    let band = (lx.abs() - 0.50).max((ly + 0.10).abs() - 0.075);
    f = f.min(band);
    let tail = (((lx / 0.55).powi(2) + (ly + 0.36).powi(2)).sqrt() - 0.20).max(ly + 0.17);
    f.min(tail)
}

/// Paint the court (sRGB rgba, row 0 = OZ[0] (south), column 0 = OX[0] (west)).
fn court_rgba(w: usize, h: usize) -> Vec<u8> {
    let rims = [RIMS[0], RIMS[1]];
    let px = (OX[1] - OX[0]) / w as f32;
    let cov = |d: f32, hw: f32| ((hw - d.abs()) / px + 0.5).clamp(0.0, 1.0);
    let fill = |d: f32| (-d / px + 0.5).clamp(0.0, 1.0);
    let zc = (rims[0][1] + rims[1][1]) * 0.5;
    let hw = 6.4;
    let be = rims[0][0] + 1.2;
    let bw = rims[1][0] - 1.2;
    let xc = (rims[0][0] + rims[1][0]) * 0.5;
    const BAND: [f32; 3] = [0.26, 0.19, 0.32];
    const FIELD: [f32; 3] = [0.37, 0.46, 0.54];
    const ARC: [f32; 3] = [0.42, 0.51, 0.59];
    const KEY: [f32; 3] = [0.42, 0.23, 0.58];
    const LINE: [f32; 3] = [0.93, 0.92, 0.88];
    const GOLD: [f32; 3] = [0.92, 0.72, 0.25];
    let mixc = |c: &mut [f32; 3], a: f32, col: [f32; 3]| {
        for i in 0..3 {
            c[i] = c[i] * (1.0 - a) + col[i] * a;
        }
    };
    let r3v = r3();
    let mut out = vec![0u8; w * h * 4];
    for j in 0..h {
        let z = OZ[0] + (OZ[1] - OZ[0]) * (j as f32 + 0.5) / h as f32;
        for i in 0..w {
            let x = OX[0] + (OX[1] - OX[0]) * (i as f32 + 0.5) / w as f32;
            let mut c = BAND;
            let inb = (bw - x).max(x - be).max((z - zc).abs() - hw);
            mixc(&mut c, fill(inb), FIELD);
            let mut lines = 0f32;
            for (k, r) in rims.iter().enumerate() {
                let (rx, rz) = (r[0], r[1]);
                let o = if k == 0 { 1.0 } else { -1.0 };
                let al = (x - rx) * -o;
                let lat = z - rz;
                let d = ((x - rx).powi(2) + lat * lat).sqrt();
                mixc(&mut c, fill((d - r3v).max(inb)), ARC);
                let key = (-1.2 - al).max(al - 4.225).max(lat.abs() - 2.45);
                mixc(&mut c, fill(key), KEY);
                if al >= -1.2 {
                    lines = lines.max(cov(d - r3v, 0.03));
                }
                let keyo = ((lat.abs() - 2.45).abs() + (-1.2 - al).max(al - 4.225).max(0.0)).min((al - 4.225).abs() + (lat.abs() - 2.45).max(0.0));
                lines = lines.max(cov(keyo, 0.03));
                let ft = ((al - 4.225).powi(2) + lat * lat).sqrt();
                if al >= 4.225 {
                    lines = lines.max(cov(ft - 1.8, 0.03));
                } else if lat.abs() < 2.45 && ((lat.atan2(al - 4.225) + std::f32::consts::PI) / (std::f32::consts::PI / 8.0)).floor() as i32 % 2 == 0 {
                    lines = lines.max(cov(ft - 1.8, 0.03));
                }
                if al >= 0.0 {
                    lines = lines.max(cov(d - 1.25, 0.025));
                }
                for hm in [1.75f32, 2.6, 3.45] {
                    lines = lines.max(fill((al - hm).abs() - 0.025).min(fill((lat.abs() - 2.6).abs() - 0.15)));
                }
            }
            let dc = ((x - xc).powi(2) + (z - zc).powi(2)).sqrt();
            mixc(&mut c, fill(dc - 1.8), KEY);
            lines = lines.max(cov(dc - 1.8, 0.03));
            let bnd = (bw - x).max(x - be).max((z - zc).abs() - hw);
            if bnd < 0.05 {
                lines = lines.max(cov(bnd + 0.025, 0.05));
            }
            if (z - zc).abs() < hw {
                lines = lines.max(cov(x - xc, 0.025));
            }
            // logo: upright for the south broadcast camera (looking north = +z is up on screen)
            let (lx, ly) = ((x - xc) / 1.2, (z - zc) / 1.2);
            mixc(&mut c, fill(fleur(lx, ly) * 1.2), GOLD);
            mixc(&mut c, fill((dc - 1.55).abs() - 0.03), GOLD);
            let n1 = vnoise(x, z, 2.3, 1);
            let n2 = vnoise(x, z, 0.45, 2);
            let n3 = vnoise(x, z, 0.08, 3);
            let lw = ((n2 - 0.18) * 3.0).clamp(0.55, 1.0);
            mixc(&mut c, lines * lw, LINE);
            let k = 1.0 + (n1 - 0.5) * 0.10 + (n2 - 0.5) * 0.05 + (n3 - 0.5) * 0.05;
            let o = (j * w + i) * 4;
            for q in 0..3 {
                out[o + q] = ((c[q] * k).clamp(0.0, 1.0) * 255.0) as u8;
            }
            out[o + 3] = 255;
        }
    }
    out
}

// ------------------------------------------------------------------ GPU side
struct Gfx {
    court: sr_render::GpuModel,
    pole: Option<sr_render::GpuModel>,
    lamp: Option<sr_render::GpuModel>,
    board: Option<sr_render::GpuModel>,
    _t: Vec<std::sync::Arc<sr_render::GpuTexture>>,
}

/// The 4 floodlight poles (base x, z) and the court point each aims at.
fn poles() -> [(Vec3, Vec3); 4] {
    let c = centre();
    let y = FLOOR;
    let s = FZ[0] - 0.9;
    let n = FZ[1] + 0.9;
    let (w, e) = (FX[0] - 0.9, FX[1] + 0.9);
    [
        (Vec3::new(w, y, s), Vec3::new(c.x - 6.0, y, c.z - 1.0)),
        (Vec3::new(e, y, s), Vec3::new(c.x + 6.0, y, c.z - 1.0)),
        (Vec3::new(w, y, n), Vec3::new(c.x - 6.0, y, c.z + 1.0)),
        (Vec3::new(e, y, n), Vec3::new(c.x + 6.0, y, c.z + 1.0)),
    ]
}
const POLE_H: f32 = 6.4;

/// lamp head centre + the unit direction it shines (to its aim point)
fn lamp_head(base: Vec3, aim: Vec3) -> (Vec3, Vec3) {
    let toward = flat(aim - base).normalize_or(Vec3::X);
    let head = base + Vec3::Y * POLE_H + toward * 0.75;
    (head, (aim - head).normalize_or(-Vec3::Y))
}

fn tex(renderer: &mut sr_render::Renderer, name: &str, rgb: [u8; 3]) -> std::sync::Arc<sr_render::GpuTexture> {
    renderer.upload_texture(&TextureData { name: name.to_string(), width: 4, height: 4, format: TexFormat::Rgba8, levels: vec![[rgb[0], rgb[1], rgb[2], 255].repeat(16)], alpha: AlphaMode::Opaque, border_clear: false })
}

/// Axis box (min, max) -> 24 verts / 36 idx appended.
fn push_box(v: &mut Vec<sr_render::ModelVertex>, ix: &mut Vec<u32>, m: Mat4, lo: Vec3, hi: Vec3) {
    let faces: [(Vec3, [Vec3; 4]); 6] = [
        (Vec3::X, [Vec3::new(hi.x, lo.y, lo.z), Vec3::new(hi.x, hi.y, lo.z), Vec3::new(hi.x, hi.y, hi.z), Vec3::new(hi.x, lo.y, hi.z)]),
        (-Vec3::X, [Vec3::new(lo.x, lo.y, hi.z), Vec3::new(lo.x, hi.y, hi.z), Vec3::new(lo.x, hi.y, lo.z), Vec3::new(lo.x, lo.y, lo.z)]),
        (Vec3::Y, [Vec3::new(lo.x, hi.y, lo.z), Vec3::new(lo.x, hi.y, hi.z), Vec3::new(hi.x, hi.y, hi.z), Vec3::new(hi.x, hi.y, lo.z)]),
        (-Vec3::Y, [Vec3::new(lo.x, lo.y, hi.z), Vec3::new(lo.x, lo.y, lo.z), Vec3::new(hi.x, lo.y, lo.z), Vec3::new(hi.x, lo.y, hi.z)]),
        (Vec3::Z, [Vec3::new(hi.x, lo.y, hi.z), Vec3::new(hi.x, hi.y, hi.z), Vec3::new(lo.x, hi.y, hi.z), Vec3::new(lo.x, lo.y, hi.z)]),
        (-Vec3::Z, [Vec3::new(lo.x, lo.y, lo.z), Vec3::new(lo.x, hi.y, lo.z), Vec3::new(hi.x, hi.y, lo.z), Vec3::new(hi.x, lo.y, lo.z)]),
    ];
    for (n, q) in faces {
        let b = v.len() as u32;
        let nw = m.transform_vector3(n).normalize_or(n);
        for (k, p) in q.iter().enumerate() {
            let uv = [(k == 2 || k == 3) as u8 as f32, (k == 1 || k == 2) as u8 as f32];
            v.push(sr_render::ModelVertex { pos: m.transform_point3(*p).to_array(), normal: nw.to_array(), uv, uv1: uv, uv2: [0.0, 0.0] });
        }
        // one winding = the face normal (the entity shader flips the normal on back faces)
        ix.extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
    }
}

/// Frame of a lamp head: origin at the head, -Z = shine direction.
fn lamp_frame(head: Vec3, dir: Vec3) -> Mat4 {
    let f = dir.normalize_or(-Vec3::Y);
    let right = f.cross(Vec3::Y).normalize_or(Vec3::X);
    let up = right.cross(f);
    Mat4::from_cols(right.extend(0.0), up.extend(0.0), (-f).extend(0.0), head.extend(1.0))
}

/// Fresh backboards: a white acrylic face 3 cm in front of each retail board (black border, orange shooter's square). world175: own fn
fn board_paint() -> TextureData {
    let (bw_px, bh_px) = (256usize, 148usize);
    let mut bp = vec![0u8; bw_px * bh_px * 4];
    let (bwm, bhm) = (2.0 * BOARD_W, BOARD_HI - BOARD_LO);
    for j in 0..bh_px {
        for i in 0..bw_px {
            let (x, y) = ((i as f32 + 0.5) / bw_px as f32 * bwm - BOARD_W, BOARD_HI - (j as f32 + 0.5) / bh_px as f32 * bhm);
            let edge = (BOARD_W - x.abs()).min(BOARD_HI - y).min(y - BOARD_LO);
            // shooter's square: 0.59 x 0.45 outer, 5 cm lines, bottom at the ring top (+0.15 above the ring centre line, GUESSED)
            let sq = ((x.abs() - 0.295).abs() < 0.025 && y > 0.12 && y < 0.57) || ((y - 0.57).abs() < 0.025 && x.abs() < 0.32) || ((y - 0.145).abs() < 0.025 && x.abs() < 0.32);
            let n = vnoise(x * 3.0, y * 3.0, 0.3, 9);
            let c: [f32; 3] = if edge < 0.05 { [0.08, 0.08, 0.09] } else if sq { [0.86, 0.32, 0.12] } else { [0.90 + n * 0.05, 0.91 + n * 0.05, 0.92 + n * 0.05] };
            let o = (j * bw_px + i) * 4;
            for q in 0..3 {
                bp[o + q] = (c[q].clamp(0.0, 1.0) * 255.0) as u8;
            }
            bp[o + 3] = 255;
        }
    }
    TextureData::from_rgba("look174_board.tga", bw_px as u32, bh_px as u32, bp)
}

fn build_gfx(renderer: &mut sr_render::Renderer, court: Option<&TextureData>, board_td: Option<TextureData>, up: Option<&std::sync::Arc<sr_render::GpuTexture>>) -> Option<Gfx> {
    let t_court = match (up, court) { (Some(t), _) => t.clone(), (None, Some(c)) => renderer.upload_texture(c), _ => return None }; // world175: already resident when staged
    // court overlay: 16 x 8 grid at FLOOR + 1.8 cm
    let (nx, nz) = (16u32, 8u32);
    let y = FLOOR + 0.018;
    let mut v = Vec::new();
    let mut ix = Vec::new();
    for j in 0..=nz {
        for i in 0..=nx {
            let (u, t) = (i as f32 / nx as f32, j as f32 / nz as f32);
            let p = Vec3::new(OX[0] + (OX[1] - OX[0]) * u, y, OZ[0] + (OZ[1] - OZ[0]) * t);
            v.push(sr_render::ModelVertex { pos: p.to_array(), normal: [0.0, 1.0, 0.0], uv: [u, t], uv1: [u, t], uv2: [0.0, 0.0] });
        }
    }
    for j in 0..nz {
        for i in 0..nx {
            let a = j * (nx + 1) + i;
            let b = a + nx + 1;
            ix.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]); // ONE winding, normal up (back faces get a flipped normal)
        }
    }
    let draws = [sr_render::EntityDraw { first: 0, count: ix.len() as u32, texture: Some(COURT_TEX.to_string()), ..Default::default() }];
    let court_m = renderer.upload_model("look174 court", &v, &ix, &draws)?;
    // poles: galvanised grey column + arm + housing (world space)
    let t_pole = tex(renderer, "look174_pole.tga", [118, 122, 128]);
    let t_lamp = tex(renderer, "look174_lamp.tga", [255, 250, 236]);
    let t_flare = renderer.upload_texture(&TextureData::from_rgba(FLARE_TEX, 8, 8, vec![255u8; 8 * 8 * 4]));
    let mut pv = Vec::new();
    let mut pi = Vec::new();
    let mut lv = Vec::new();
    let mut li = Vec::new();
    for (base, aim) in poles() {
        push_box(&mut pv, &mut pi, Mat4::from_translation(base), Vec3::new(-0.09, 0.0, -0.09), Vec3::new(0.09, POLE_H + 0.1, 0.09));
        push_box(&mut pv, &mut pi, Mat4::from_translation(base), Vec3::new(-0.2, 0.0, -0.2), Vec3::new(0.2, 0.35, 0.2));
        let (head, dir) = lamp_head(base, aim);
        // arm from the pole top to the head
        let toward = flat(aim - base).normalize_or(Vec3::X);
        let arm_m = Mat4::from_cols(toward.extend(0.0), Vec3::Y.extend(0.0), toward.cross(Vec3::Y).extend(0.0), (base + Vec3::Y * POLE_H).extend(1.0));
        push_box(&mut pv, &mut pi, arm_m, Vec3::new(0.0, -0.05, -0.05), Vec3::new(0.75, 0.05, 0.05));
        // two lamp housings side by side, the face (-Z of the frame) self-lit
        let fr = lamp_frame(head, dir);
        for sx in [-0.32f32, 0.32] {
            push_box(&mut pv, &mut pi, fr, Vec3::new(sx - 0.28, -0.2, 0.02), Vec3::new(sx + 0.28, 0.2, 0.22));
            push_box(&mut lv, &mut li, fr, Vec3::new(sx - 0.25, -0.17, -0.01), Vec3::new(sx + 0.25, 0.17, 0.02));
        }
    }
    let t_board = renderer.upload_texture(&board_td.unwrap_or_else(board_paint)); // world175: painted on the worker when staged
    let bwm = 2.0 * BOARD_W;
    let bhm = BOARD_HI - BOARD_LO;
    let mut bv = Vec::new();
    let mut bi = Vec::new();
    for h in 0..2 {
        let c = rim(h);
        let o = out_dir(h);
        let sd = Vec3::new(-o.z, 0.0, o.x); // u = 0 on the left seen from the court
        let face = c - o * (BOARD_D - 0.03); // out_dir points to the court centre: the board is behind the ring
        let b = bv.len() as u32;
        // u runs along -sd seen from the court (left -> right), v top -> bottom
        for (u, t) in [(0.0f32, 0.0f32), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
            let x = (u - 0.5) * bwm;
            let y = BOARD_HI - t * bhm;
            let p = face - sd * x + Vec3::Y * y;
            bv.push(sr_render::ModelVertex { pos: p.to_array(), normal: o.to_array(), uv: [u, t], uv1: [u, t], uv2: [0.0, 0.0] });
        }
        bi.extend_from_slice(&[b, b + 2, b + 1, b, b + 3, b + 2]); // one winding, facing the court (+o)
    }
    let board = renderer.upload_model("look174 boards", &bv, &bi, &[sr_render::EntityDraw { first: 0, count: bi.len() as u32, texture: Some("look174_board.tga".into()), ..Default::default() }]);
    let pole = renderer.upload_model("look174 poles", &pv, &pi, &[sr_render::EntityDraw { first: 0, count: pi.len() as u32, texture: Some("look174_pole.tga".into()), ..Default::default() }]);
    let lamp = renderer.upload_model("look174 lamps", &lv, &li, &[sr_render::EntityDraw { first: 0, count: li.len() as u32, texture: Some("look174_lamp.tga".into()), ..Default::default() }]);
    Some(Gfx { court: court_m, pole, lamp, board, _t: vec![t_court, t_pole, t_lamp, t_flare, t_board] })
}

/// Ring under a player (annulus r 0.40..0.47 + a small facing notch), coloured by its own 4x4 texture; self-lit.
fn ring_model(renderer: &mut sr_render::Renderer, rgb: [u8; 3], thin: bool) -> Option<&'static sr_render::GpuModel> {
    let name = format!("look174_ring_{:02x}{:02x}{:02x}{}.tga", rgb[0], rgb[1], rgb[2], thin as u8);
    let t = tex(renderer, &name, rgb);
    let (ri, ro) = if thin { (0.40, 0.43) } else { (0.39, 0.47) };
    let n = 40;
    let mut v = Vec::new();
    let mut ix = Vec::new();
    for k in 0..=n {
        let a = k as f32 / n as f32 * std::f32::consts::TAU;
        let d = Vec3::new(a.sin(), 0.0, -a.cos());
        for r in [ri, ro] {
            v.push(sr_render::ModelVertex { pos: (d * r).to_array(), normal: [0.0, 1.0, 0.0], uv: [0.5, 0.5], uv1: [0.0, 0.0], uv2: [0.0, 0.0] });
        }
        if k < n {
            let b = (v.len() - 2) as u32;
            ix.extend_from_slice(&[b, b + 2, b + 1, b + 1, b + 2, b + 3]); // one winding, up
        }
    }
    if !thin {
        // facing notch: small triangle ahead (-Z = forward of facing 0)
        let b = v.len() as u32;
        for p in [Vec3::new(-0.08, 0.0, -0.47), Vec3::new(0.08, 0.0, -0.47), Vec3::new(0.0, 0.0, -0.60)] {
            v.push(sr_render::ModelVertex { pos: p.to_array(), normal: [0.0, 1.0, 0.0], uv: [0.5, 0.5], uv1: [0.0, 0.0], uv2: [0.0, 0.0] });
        }
        ix.extend_from_slice(&[b, b + 1, b + 2]);
    }
    let m = renderer.upload_model("look174 ring", &v, &ix, &[sr_render::EntityDraw { first: 0, count: ix.len() as u32, texture: Some(name), ..Default::default() }])?;
    std::mem::forget(t);
    Some(&*Box::leak(Box::new(m)))
}

// ------------------------------------------------------------------ sneaker squeaks (synth: no basketball foley in SR1)
/// world175: build the squeak samples on the caller's (worker) thread.
pub(super) fn prewarm_squeaks() {
    let _ = squeaks();
}
/// world175: the court is up (staged) and the player is close -> hoop171 also uploads the ball ahead of the game.
pub(super) fn ready175() -> bool {
    on174() && on175() && LK.with(|l| l.try_borrow().is_ok_and(|l| l.near && l.gfx.is_some()))
}
fn squeaks() -> &'static Vec<Vec<i16>> {
    static S: std::sync::OnceLock<Vec<Vec<i16>>> = std::sync::OnceLock::new();
    S.get_or_init(|| {
        let sr = 22050.0f32;
        (0..4u32)
            .map(|k| {
                let r = h2(k as i32, 7, 11);
                let dur = 0.10 + 0.07 * r;
                let f0 = 1750.0 + 700.0 * h2(k as i32, 3, 5);
                let f1 = f0 * (1.25 + 0.2 * r);
                let n = (dur * sr) as usize;
                let mut ph = 0f32;
                let v: Vec<f32> = (0..n)
                    .map(|i| {
                        let t = i as f32 / sr;
                        let f = f0 + (f1 - f0) * (t / dur);
                        ph += std::f32::consts::TAU * f / sr;
                        let env = (1.0 - (-t / 0.006).exp()) * (-((t - dur * 0.45) / (dur * 0.38)).powi(2)).exp();
                        let slip = 0.6 + 0.4 * (std::f32::consts::TAU * (85.0 + 30.0 * r) * t).sin();
                        let nz = (h2(i as i32, k as i32, 3) - 0.5) * 0.12;
                        env * slip * (ph.sin() + 0.35 * (2.0 * ph).sin() + 0.12 * (3.0 * ph).sin()) + nz * env
                    })
                    .collect();
                let m = v.iter().fold(1e-6f32, |a, b| a.max(b.abs()));
                v.iter().map(|x| (x / m * 0.55 * 32767.0) as i16).collect()
            })
            .collect()
    })
}

/// Per-player squeak detector: a hard cut / stop (horizontal acceleration) at speed -> a squeak (cooldown, 60 %).
fn squeak_step(l: &mut Look, feet: &[Vec3], dt: f32) {
    if dt <= 0.0 {
        return;
    }
    l.sq.resize(feet.len(), (Vec3::ZERO, Vec3::ZERO, 0.0, false));
    for (i, p) in feet.iter().enumerate() {
        let (pp, pv, cd, ok) = l.sq[i];
        let v = if ok { flat(*p - pp) / dt } else { Vec3::ZERO };
        let a = (v - pv).length() / dt;
        let mut cd = (cd - dt).max(0.0);
        if ok && cd <= 0.0 && a > 18.0 && a < 160.0 && v.length() < 9.0 && pv.length() < 9.0 && pv.length().max(v.length()) > 2.8 && (p.y - FLOOR).abs() < 0.3 {
            l.sq_n = l.sq_n.wrapping_add(1);
            if h2(l.sq_n as i32, i as i32, 21) < 0.6 {
                let pcm = squeaks()[(l.sq_n as usize) % 4].clone();
                let vol = (0.22 + (a - 18.0) * 0.008).min(0.42);
                let _ = crate::sfx::bike124_once(pcm, 22050, *p + Vec3::Y * 0.05, vol);
                if l.sq_log < 12 {
                    l.sq_log += 1;
                    log::info!("look174: squeak player {i} accel {a:.1} m/s2 speed {:.1} vol {vol:.2}", v.length());
                }
            }
            cd = 0.45;
        }
        // light smoothing of the velocity (frame noise)
        let vs = if ok { pv + (v - pv) * 0.5 } else { Vec3::ZERO };
        l.sq[i] = (*p, vs, cd, true);
    }
}

// ------------------------------------------------------------------ state
#[derive(Default)]
struct Look {
    gen_started: bool,
    genrx: Option<std::sync::mpsc::Receiver<TextureData>>,
    rx175: Option<std::sync::mpsc::Receiver<(TextureData, TextureData)>>, // world175
    up175: Option<(super::hoop175_load::Staged, TextureData)>, // world175
    gfx: Option<&'static Gfx>,
    rings: Vec<([u8; 3], bool, &'static sr_render::GpuModel)>,
    /// instances this frame: (ring model, transform)
    ring_xf: Vec<(&'static sr_render::GpuModel, Mat4)>,
    night: f32,
    near: bool,
    saved_post: Option<sr_render::post53::PostSettings>,
    // camera
    cam_pos: Vec3,
    cam_look: Vec3,
    fov: f32,
    cam_init: bool,
    intro_from: Option<(Vec3, Vec3)>,
    // 1v1 bookkeeping (stats / events from hoop171 / hoop172 state)
    game_id: u32,
    in_game: bool,
    last_note: String,
    stats: [[u32; 5]; 2],
    ev: Option<EvHud174>,
    ev_frame: u32,
    score: [u32; 2],
    grade: Option<(String, f32)>,
    info: Option<(String, f32)>,
    over_t: f32,
    hud: Option<LookHud174>,
    logged: bool,
    /// 3v3: last user meter value + time since release (flash)
    meter3: Option<(f32, f32)>,
    ev3_frame: u64,
    /// squeaks: per player (last feet, smoothed velocity, cooldown, valid)
    sq: Vec<(Vec3, Vec3, f32, bool)>,
    sq_n: u32,
    sq_log: u32,
    /// slow-mo: (real-time end, scale)
    slow: Option<(std::time::Instant, f32)>,
    slow_ev: u32,
    over_seen: bool,
    /// game-winner hero cam: orbit angle start
    hero_a: f32,
}
thread_local! { static LK: RefCell<Look> = RefCell::new(Look::default()); }

fn ring_for(l: &mut Look, renderer: &mut sr_render::Renderer, c: [f32; 3], thin: bool) -> Option<&'static sr_render::GpuModel> {
    let rgb = c.map(|x| (x.clamp(0.0, 1.0) * 255.0) as u8);
    if let Some((_, _, m)) = l.rings.iter().find(|(k, t, _)| *k == rgb && *t == thin) {
        return Some(*m);
    }
    let m = ring_model(renderer, rgb, thin)?;
    l.rings.push((rgb, thin, m));
    Some(m)
}

/// Control chips for ~6 s after the tip (GUESSED broadcast-style help instead of the long prompt line).
fn controls(started: f32, v1: bool, team: bool) -> Option<(Vec<(String, String)>, f32)> {
    let t = started - INTRO;
    if !(0.2..5.0).contains(&t) {
        return None;
    }
    let a = ((t - 0.2) / 0.3).min(1.0).min((5.0 - t) / 0.6);
    let c: Vec<(&str, &str)> = if team {
        vec![("WASD", "MOVE"), ("SPACE", "SHOOT"), ("R", "PASS"), ("X", "SCREEN")]
    } else if v1 {
        vec![("WASD", "MOVE"), ("SPACE", "SHOOT"), ("Q", "CROSSOVER"), ("E", "STEAL")]
    } else {
        vec![("WASD", "MOVE"), ("SPACE", "SHOOT"), ("Q", "CROSSOVER")]
    };
    Some((c.into_iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(), a))
}

fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn smooth_k(rate: f32, dt: f32) -> f32 {
    1.0 - (-rate * dt).exp()
}

fn saints() -> TeamHud174 {
    TeamHud174 { name: "3RD STREET SAINTS".into(), tag: "SAINTS".into(), gang: 0, prim: [0.40, 0.17, 0.58], sec: [0.98, 0.78, 0.22] }
}
fn locals() -> TeamHud174 {
    TeamHud174 { name: "PROJECTS LOCALS".into(), tag: "LOCALS".into(), gang: 4, prim: [0.17, 0.21, 0.25], sec: [0.80, 0.84, 0.88] }
}

/// Night weight from the hour (lamps on from dusk to dawn).
fn night_w(hour: f32) -> f32 {
    let h = hour.rem_euclid(24.0);
    if (19.0..=24.0).contains(&h) || h < 5.5 {
        1.0
    } else if (18.0..19.0).contains(&h) {
        h - 18.0
    } else if (5.5..6.5).contains(&h) {
        6.5 - h
    } else {
        0.0
    }
}

impl crate::app::Running {
    /// Every frame at the end of hoop171_inner (court near / game running): uploads, rings, camera, grade, HUD view.
    pub(super) fn look174_frame(&mut self, st: &mut State, dt: f32) {
        if !on174() {
            return;
        }
        let ppos = self.player.position();
        let near = flat(ppos - centre()).length() < 140.0 || flat(self.camera.pos - centre()).length() < 140.0;
        let hour = self.look.hour;
        LK.with(|lk| {
            let mut l = lk.borrow_mut();
            let l = &mut *l;
            l.near = near;
            l.night = night_w(hour);
            // ---- court texture on a worker thread, upload when ready
            if near && !l.gen_started && !on175() {
                l.gen_started = true;
                let (tx, rx) = std::sync::mpsc::channel();
                let _ = std::thread::Builder::new().name("look174 court".into()).spawn(move || {
                    let t0 = std::time::Instant::now();
                    let px = court_rgba(TEX_W, TEX_H);
                    let td = TextureData::from_rgba(COURT_TEX, TEX_W as u32, TEX_H as u32, px);
                    log::info!("look174: court texture painted {}x{} in {:.0} ms", TEX_W, TEX_H, t0.elapsed().as_secs_f64() * 1000.0);
                    let _ = tx.send(td);
                });
                l.genrx = Some(rx);
            }
            if l.gfx.is_none() && !on175() {
                if let Some(td) = l.genrx.as_ref().and_then(|r| r.try_recv().ok()) {
                    l.genrx = None;
                    l.gfx = build_gfx(&mut self.renderer, Some(&td), None, None).map(|g| &*Box::leak(Box::new(g)));
                    log::info!("look174: court + floodlights uploaded: {}", l.gfx.is_some());
                }
            }
            if on175() && l.gfx.is_none() { // world175: start earlier, paint + mips + sounds on the worker, GPU part in small steps
                if !l.gen_started && (flat(ppos - centre()).length() < START_M || flat(self.camera.pos - centre()).length() < START_M) {
                    l.gen_started = true;
                    let (tx, rx) = std::sync::mpsc::channel();
                    let _ = std::thread::Builder::new().name("hoopload175".into()).spawn(move || {
                        let t0 = std::time::Instant::now();
                        let td = TextureData::from_rgba(COURT_TEX, TEX_W as u32, TEX_H as u32, court_rgba(TEX_W, TEX_H));
                        let bd = board_paint();
                        log::info!("hoopload175: court + boards painted on the worker in {:.0} ms", t0.elapsed().as_secs_f64() * 1000.0);
                        let _ = tx.send((td, bd));
                        super::hoop175_load::prewarm_cpu();
                    });
                    l.rx175 = Some(rx);
                }
                if let Some((td, bd)) = l.rx175.as_ref().and_then(|r| r.try_recv().ok()) {
                    l.rx175 = None;
                    l.up175 = Some((super::hoop175_load::Staged::new(vec![td]), bd));
                }
                if let Some((up, _)) = l.up175.as_mut()
                    && up.step(&mut self.renderer)
                    && let Some((up, bd)) = l.up175.take()
                {
                    let t0 = std::time::Instant::now();
                    l.gfx = build_gfx(&mut self.renderer, None, Some(bd), up.held.first()).map(|g| &*Box::leak(Box::new(g)));
                    log::info!("hoopload175: court paint up over {} frames (worst {:.1} ms), models {:.1} ms, player {:.0} m away: {}", up.frames, up.max_ms, t0.elapsed().as_secs_f64() * 1000.0, flat(ppos - centre()).length(), l.gfx.is_some());
                }
            }
            // ---- game bookkeeping
            let playing = st.game.is_some();
            if playing && !l.in_game {
                l.in_game = true;
                l.game_id += 1;
                l.stats = [[0; 5]; 2];
                l.ev = None;
                l.score = [0; 2];
                l.grade = None;
                l.info = None;
                l.over_t = 0.0;
                l.cam_init = false;
                l.intro_from = None;
                l.last_note.clear();
                l.over_seen = false;
                l.slow = None;
                // broadcast grade on top of the user's settings
                if self.renderer.post_available() && l.saved_post.is_none() {
                    let p0 = self.renderer.post();
                    let mut p = p0;
                    p.contrast = (p.contrast * 1.08).clamp(0.5, 1.5);
                    p.vibrance = (p.vibrance + 0.18).clamp(-1.0, 1.0);
                    p.saturation = (p.saturation * 1.04).clamp(0.0, 2.0);
                    p.temperature = (p.temperature + 0.07).clamp(-1.0, 1.0);
                    p.vignette = p.vignette.max(0.32);
                    p.sharpen = p.sharpen.max(0.25);
                    self.renderer.set_post(p);
                    l.saved_post = Some(p0);
                    log::info!("look174: broadcast grade on (contrast {:.2} vibrance {:.2} temp {:.2} vignette {:.2})", p.contrast, p.vibrance, p.temperature, p.vignette);
                }
            } else if !playing && l.in_game {
                l.in_game = false;
                if let Some(p) = l.saved_post.take() {
                    self.renderer.set_post(p);
                    log::info!("look174: grade restored");
                }
                HOLD.store(false, Ordering::Relaxed);
                SLOW.store(1f32.to_bits(), Ordering::Relaxed);
            }
            l.ring_xf.clear();
            let Some(g) = st.game.as_mut() else {
                l.hud = None;
                return;
            };
            HOLD.store(hold(g.started), Ordering::Relaxed);
            // ---- 1v1 / shootaround view from hoop171 / hoop172 state
            let cpu = g.v1.as_ref();
            let score = [g.points, cpu.map_or(0, |v| v.cpu)];
            let note = st.note.as_ref().map(|(t, _)| t.clone()).unwrap_or_default();
            if note != l.last_note && !note.is_empty() {
                let n = note.as_str();
                let mut evk: Option<(u8, u8)> = None;
                if n.starts_with("STEAL!") {
                    l.stats[0][3] += 1;
                    evk = Some((6, 0));
                } else if n.starts_with("STOLEN!") {
                    l.stats[1][3] += 1;
                    evk = Some((6, 1));
                } else if n.starts_with("YOU BLOCKED") {
                    l.stats[0][4] += 1;
                    evk = Some((5, 0));
                } else if n.starts_with("BLOCKED BY CPU") {
                    l.stats[1][4] += 1;
                    evk = Some((5, 1));
                } else if n.starts_with("REBOUND") || n.starts_with("OFFENSIVE REBOUND") {
                    l.stats[0][1] += 1;
                } else if n.starts_with("CPU REBOUND") {
                    l.stats[1][1] += 1;
                } else if n == "DUNK!" {
                    evk = Some((3, 0));
                } else if n == "CPU DUNK!" {
                    evk = Some((3, 1));
                }
                if let Some((kind, team)) = evk {
                    l.ev_frame += 1;
                    l.ev = Some(EvHud174 { kind, team, player: team, frame: l.ev_frame });
                }
                let release = ["PERFECT", "VERY EARLY", "SLIGHTLY EARLY", "VERY LATE", "SLIGHTLY LATE"].iter().any(|p| n.starts_with(p));
                if release {
                    let word = if n.starts_with("PERFECT") { "PERFECT RELEASE".to_string() } else { n.split(" - ").next().unwrap_or(n).to_string() };
                    l.grade = Some((word, 1.4));
                }
                let quiet = ["CHECK", "CLEAR", "CLEARED", "NO CLEAR", "ANKLES", "CPU CLEARS", "CPU BALL", "OFFENSIVE REBOUND", "REBOUND", "LOOSE BALL", "CPU REBOUND", "STEAL!", "STOLEN!", "CPU PULL-UP"];
                if quiet.iter().any(|q| n.contains(q)) && !release {
                    let t = match n {
                        x if x.contains("YOUR BALL") => "YOUR BALL  -  CHECK IT UP".to_string(),
                        x if x.contains("CPU'S BALL") => "THEIR BALL  -  CHECK IT UP".to_string(),
                        x if x.contains("CLEAR IT") => "TAKE IT BACK PAST THE ARC".to_string(),
                        x if x.starts_with("NO CLEAR") => "NO CLEAR  -  NO POINTS".to_string(),
                        "CLEARED" => "CLEARED".to_string(),
                        x if x.starts_with("ANKLES") => "ANKLE BREAKER".to_string(),
                        _ => String::new(),
                    };
                    if !t.is_empty() {
                        l.info = Some((t, 1.6));
                    }
                }
                l.last_note = note.clone();
            } else if note.is_empty() {
                l.last_note.clear();
            }
            for i in 0..2 {
                if score[i] > l.score[i] {
                    let d = score[i] - l.score[i];
                    l.stats[i][0] += d;
                    let dunk = l.ev.as_ref().is_some_and(|e| e.kind == 3 && e.frame == l.ev_frame && e.team == i as u8);
                    if !dunk {
                        l.ev_frame += 1;
                        l.ev = Some(EvHud174 { kind: if d >= 3 { 2 } else { 1 }, team: i as u8, player: i as u8, frame: l.ev_frame });
                    }
                }
                l.score[i] = score[i];
            }
            if let Some((_, a)) = l.grade.as_mut() {
                *a -= dt;
            }
            if l.grade.as_ref().is_some_and(|(_, a)| *a <= 0.0) {
                l.grade = None;
            }
            if let Some((_, a)) = l.info.as_mut() {
                *a -= dt;
            }
            if l.info.as_ref().is_some_and(|(_, a)| *a <= 0.0) {
                l.info = None;
            }
            let tv = crate::app::hoop174_view().filter(|v| v.mode == 3);
            let over_any = g.over.is_some() || tv.as_ref().is_some_and(|v| v.over);
            if over_any {
                l.over_t += dt;
            }
            // ---- projections
            let cam = self.camera;
            let tanh = (cam.fov_y_deg.to_radians() * 0.5).tan().max(1e-3);
            let (f, r) = (cam.forward(), cam.right());
            let u = r.cross(f);
            let proj = |p: Vec3| -> Option<[f32; 2]> {
                let d = p - cam.pos;
                let zf = d.dot(f);
                (zf > 0.3).then(|| [d.dot(r) / zf / tanh, d.dot(u) / zf / tanh])
            };
            let facing = self.player.body_pose().1;
            let mut players = vec![PlayerHud174 { team: 0, name: "PLAYA".into(), feet: ppos, facing, has_ball: g.has_ball, user: true, pass_slot: None, stats: l.stats[0], head: proj(ppos + Vec3::Y * 2.1) }];
            if let Some(v) = cpu {
                players.push(PlayerHud174 { team: 1, name: "LOCAL".into(), feet: v.feet, facing: v.facing, has_ball: v.cpu_ball, user: false, pass_slot: None, stats: l.stats[1], head: proj(v.feet + Vec3::Y * 2.1) });
            }
            let meter = match (g.act, g.meter) {
                (Some(a), Some(m)) if !a.released => Some((m, GREEN.0, GREEN.1, None)),
                _ => g.flash.map(|(c, m, _)| (m, GREEN.0, GREEN.1, Some(c))),
            };
            let poss = if g.has_ball { 0 } else if cpu.is_some_and(|v| v.cpu_ball) { 1 } else { 2 };
            let over = g.over.is_some();
            let winner = if score[0] >= score[1] { 0 } else { 1 };
            let intro = hold(g.started);
            l.hud = Some(LookHud174 {
                train176: false, // fix176
                mode: 1,
                teams: [saints(), if cpu.is_some() { locals() } else { TeamHud174 { tag: "TIME".into(), ..locals() } }],
                score,
                target: TARGET,
                clock: g.clock,
                shot_clock: None,
                poss,
                players,
                event: l.ev.clone(),
                over,
                winner,
                meter,
                intro,
                intro_t: g.started,
                anchor: proj(ppos + Vec3::Y * 1.15),
                grade: l.grade.clone(),
                venue: "PROJECTS COURT  -  STILWATER".into(),
                over_t: l.over_t,
                info: l.info.clone(),
                menu: None,
                controls: controls(g.started, cpu.is_some(), false),
            });
            // ---- 3v3 (team174's view): HUD, rings and camera focus from it
            let mut spread = 0f32;
            let mut focus3: Option<Vec3> = None;
            if let Some(v) = tv.as_ref() {
                let tm = |t: &TeamView174| TeamHud174 { name: t.name.clone(), tag: t.tag.clone(), gang: if t.gang > 3 { 4 } else { t.gang }, prim: t.prim, sec: t.sec };
                let user_meter = v.players.get(v.user).and_then(|p| p.meter);
                if let Some(m) = user_meter {
                    l.meter3 = Some((m, 0.0));
                } else if let Some((m, t)) = l.meter3.as_mut() {
                    let _ = m;
                    *t += dt;
                }
                if l.meter3.is_some_and(|(_, t)| t > 1.1) {
                    l.meter3 = None;
                }
                let meter = l.meter3.map(|(m, t)| (m, GREEN.0, GREEN.1, (t > 0.0).then(|| grade_colour(m))));
                if let Some(e) = v.event.as_ref() {
                    if e.frame != l.ev3_frame {
                        l.ev3_frame = e.frame;
                        let kind = match e.kind { 1 => 1, 2 => 2, 3 => 3, 4 => 5, 5 => 6, 6 => 7, 7 => 8, 8 => 11, 9 => 10, 10 => 4, _ => 0 };
                        if kind > 0 {
                            l.ev_frame += 1;
                            l.ev = Some(EvHud174 { kind, team: e.team, player: e.player.min(255) as u8, frame: l.ev_frame });
                        }
                    }
                }
                let players: Vec<PlayerHud174> = v
                    .players
                    .iter()
                    .enumerate()
                    .map(|(i, p)| PlayerHud174 {
                        team: p.team,
                        name: p.name.clone(),
                        feet: p.feet,
                        facing: p.facing,
                        has_ball: p.has_ball,
                        user: p.user,
                        pass_slot: (v.pass_to == Some(i)).then_some(1),
                        stats: p.stats,
                        head: proj(p.feet + Vec3::Y * 2.15),
                    })
                    .collect();
                let up = v.players.get(v.user).map_or(ppos, |p| p.feet);
                let info = if v.check && v.over == false { Some(("CHECK BALL AT THE TOP".to_string(), 1.0)) } else { l.info.clone() };
                l.hud = Some(LookHud174 {
                train176: false, // fix176
                    mode: 3,
                    teams: [tm(&v.teams[0]), tm(&v.teams[1])],
                    score: [v.teams[0].score, v.teams[1].score],
                    target: v.target,
                    clock: v.clock,
                    shot_clock: v.shot_clock,
                    poss: v.poss,
                    players,
                    event: l.ev.clone(),
                    over: v.over,
                    winner: if v.teams[0].score >= v.teams[1].score { 0 } else { 1 },
                    meter,
                    intro: hold(g.started),
                    intro_t: g.started,
                    anchor: proj(up + Vec3::Y * 1.15),
                    grade: None,
                    venue: "PROJECTS COURT  -  STILWATER".into(),
                    over_t: l.over_t,
                    info,
                    menu: None,
                    controls: controls(g.started, true, true),
                });
                // rings: user = gold, teammates = thin team colour
                if !hold(g.started) {
                    for p in v.players.iter() {
                        if p.team != 0 {
                            continue;
                        }
                        let (c, thin) = if p.user { ([1.0, 0.80, 0.22], false) } else { (mix3(v.teams[0].prim, [1.0; 3], 0.35), true) };
                        if let Some(m) = ring_for(l, &mut self.renderer, c, thin) {
                            l.ring_xf.push((m, Mat4::from_translation(Vec3::new(p.feet.x, FLOOR + 0.03, p.feet.z)) * Mat4::from_rotation_y(p.facing)));
                        }
                    }
                }
                let handler = v.players.iter().find(|p| p.has_ball).map(|p| flat(p.feet));
                let hoop = flat(rim(v.hoop.min(1)));
                let n = v.players.len().max(1) as f32;
                let centroid = v.players.iter().fold(Vec3::ZERO, |acc, p| acc + flat(p.feet)) / n;
                // team174's framing weights (holder / ball / rim / centroid), + my FOV widening by the spread
                let f = match handler { Some(hp) => hp * 0.38 + flat(v.ball) * 0.12 + hoop * 0.28 + centroid * 0.22, None => flat(v.ball) * 0.45 + hoop * 0.3 + centroid * 0.25 };
                for p in v.players.iter() {
                    spread = spread.max((p.feet.x - f.x).abs());
                }
                focus3 = Some(f);
            } else if !intro && let Some(m) = ring_for(l, &mut self.renderer, [1.0, 0.80, 0.22], false) {
                // ---- user ring (1v1)
                let p = Vec3::new(ppos.x, FLOOR + 0.03, ppos.z);
                l.ring_xf.push((m, Mat4::from_translation(p) * Mat4::from_rotation_y(facing)));
            }
            // ---- big moments: dunk = short slow-mo; final basket = slow-mo + hero orbit cam, then the box score
            if let Some(e) = l.ev.as_ref() {
                if e.frame != l.slow_ev {
                    l.slow_ev = e.frame;
                    if e.kind == 3 {
                        l.slow = Some((std::time::Instant::now() + std::time::Duration::from_millis(900), 0.45));
                        log::info!("look174: dunk slow-mo");
                    }
                }
            }
            if over_any && !l.over_seen {
                l.over_seen = true;
                l.slow = Some((std::time::Instant::now() + std::time::Duration::from_millis(1300), 0.35));
                l.hero_a = self.camera.forward().x.atan2(-self.camera.forward().z) + std::f32::consts::PI;
                log::info!("look174: final - slow-mo + hero cam");
            }
            let sk = match l.slow {
                Some((end, k)) if std::time::Instant::now() < end => k,
                _ => {
                    l.slow = None;
                    1.0
                }
            };
            SLOW.store(sk.to_bits(), Ordering::Relaxed);
            // ---- sneaker squeaks on hard cuts / stops
            if !hold(g.started) {
                let feet: Vec<Vec3> = l.hud.as_ref().map(|h| h.players.iter().map(|p| p.feet).collect()).unwrap_or_default();
                squeak_step(l, &feet, dt);
            }
            // ---- camera (not over QA close-ups / the dunk cut)
            if g.qa_cam.is_none() && g.cut.is_none() {
                let focus = focus3.unwrap_or_else(|| {
                    let ball = flat(g.ball.p);
                    let handler = if poss == 1 { cpu.map_or(flat(ppos), |v| flat(v.feet)) } else { flat(ppos) };
                    let hoop = flat(rim(hoop172::HOOP));
                    if poss == 2 { ball * 0.55 + flat(ppos) * 0.2 + hoop * 0.25 } else { handler * 0.55 + ball * 0.15 + hoop * 0.30 }
                });
                let act = g.act.is_some() || cpu.is_some_and(|v| v.act.is_some()) || tv.as_ref().is_some_and(|v| v.players.iter().any(|p| (1..=3).contains(&p.act)));
                // elevated sideline: 5.5 m up, 2.9 m outside the south fence (rays steeper than ~47 deg would hit the fence top:
                // pitch ~ -24 + half FOV 17 keeps it out of frame); tighter on shots, wider for a spread 3v3
                let base = if act { 31.0 } else { 34.0 };
                let want_fov = (base + (spread - 4.5).max(0.0) * 1.6).min(42.0);
                let cx = focus.x.clamp(FX[0] + 4.0, FX[1] - 3.0);
                let want = Vec3::new(cx + 0.6, FLOOR + 5.5, FZ[0] - 2.9);
                let look = Vec3::new(focus.x, FLOOR + 1.1, focus.z.clamp(3.2, FZ[1] - 2.5));
                if !l.cam_init {
                    l.cam_init = true;
                    l.cam_pos = want;
                    l.cam_look = look;
                    l.fov = want_fov;
                }
                l.cam_pos += (want - l.cam_pos) * smooth_k(2.6, dt);
                l.cam_look += (look - l.cam_look) * smooth_k(4.0, dt);
                l.fov += (want_fov - l.fov) * smooth_k(1.8, dt);
                let mut c = g.cam;
                if intro {
                    // crane: low behind the far (west) key looking down the court -> rises + swings to the broadcast angle
                    let t = (g.started / INTRO).clamp(0.0, 1.0);
                    let e = t * t * (3.0 - 2.0 * t);
                    let a_pos = Vec3::new(rim(1).x - 0.5, FLOOR + 1.3, rim(1).z - 2.2);
                    let a_look = Vec3::new(rim(0).x, FLOOR + 2.2, rim(0).z);
                    let b_pos = l.cam_pos;
                    let b_look = l.cam_look;
                    // arc through a high mid point so it never cuts through the fence
                    let mid = Vec3::new(centre().x, FLOOR + 5.5, FZ[0] + 1.5);
                    let p = a_pos * (1.0 - e) * (1.0 - e) + mid * 2.0 * e * (1.0 - e) + b_pos * e * e;
                    c.pos = p;
                    c.fov_y_deg = 44.0 - 5.0 * e;
                    c.look_at(a_look.lerp(b_look, e));
                } else if over_any && l.over_t < 2.6 {
                    // hero shot: slow orbit round the user player at chest height, low angle (GUESSED broadcast 'final' shot)
                    let hp = l.hud.as_ref().and_then(|h| h.players.iter().find(|p| p.user).map(|p| p.feet)).unwrap_or(ppos);
                    let a = l.hero_a + l.over_t * 0.35;
                    let mut p = hp + Vec3::new(a.sin(), 0.0, -a.cos()) * 3.4 + Vec3::Y * 1.35;
                    p.x = p.x.clamp(FX[0] + 0.4, FX[1] - 0.4);
                    p.z = p.z.clamp(FZ[0] + 0.4, FZ[1] - 0.4);
                    c.pos = p;
                    c.fov_y_deg = 32.0;
                    c.look_at(hp + Vec3::Y * 1.25);
                } else {
                    c.pos = l.cam_pos;
                    c.fov_y_deg = l.fov;
                    c.look_at(l.cam_look);
                }
                g.cam = c;
                self.camera = c;
            }
            if !l.logged {
                l.logged = true;
                log::info!("look174: game view on (mode 1, intro {INTRO} s, night {:.2})", l.night);
            }
        });
    }

    /// Floodlight spot lights at dusk / night (app.rs night38 block, after the other light sets).
    pub(in crate::app) fn look174_lights(&mut self) {
        if !on174() {
            return;
        }
        let (near, night) = LK.with(|l| {
            let l = l.borrow();
            (l.near && l.gfx.is_some(), l.night)
        });
        if !near || night <= 0.0 {
            return;
        }
        let lt = &mut self.renderer.lighting;
        let mut used = 0;
        for (base, aim) in poles() {
            let Some(slot) = (0..sr_render::PointLight::MAX).rev().find(|&i| lt.local_lights[i].intensity <= 0.0 || lt.local_lights[i].radius <= 0.0) else { break };
            let (head, dir) = lamp_head(base, aim);
            lt.local_lights[slot] = sr_render::PointLight { position: head, color: Vec3::new(1.0, 0.95, 0.86) * 0.42, radius: 30.0, intensity: night };
            lt.local_spots[slot] = sr_render::SpotCone { direction: dir, cos_inner: 30f32.to_radians().cos(), cos_outer: 70f32.to_radians().cos(), start: 6.0 };
            used += 1;
        }
        let _ = used;
        // halo cards on the lamp faces
        self.combat.extra_cards.retain(|c| c.texture.as_deref() != Some(FLARE_TEX));
        for (base, aim) in poles() {
            let (head, dir) = lamp_head(base, aim);
            let fr = lamp_frame(head, dir);
            for sx in [-0.32f32, 0.32] {
                let p = fr.transform_point3(Vec3::new(sx, 0.0, -0.08));
                self.combat.extra_cards.push(sr_render::ParticleCard { pos: p, size: 0.9, colour: [1.0, 0.93, 0.80, 0.55 * night], texture: Some(FLARE_TEX.into()), additive: true, soft: true, ..Default::default() });
            }
        }
    }
}

/// World instances: court overlay + poles (+ self-lit lamp faces at night) + player rings.
pub(in crate::app) fn look174_instances() -> Vec<sr_render::EntityInstance<'static>> {
    if !on() { return Vec::new(); } // mods175: no court dressing while basketball is off
    if !on174() {
        return Vec::new();
    }
    LK.with(|l| {
        let l = l.borrow();
        let Some(g) = l.gfx.filter(|_| l.near) else { return Vec::new() };
        let mut v = vec![sr_render::EntityInstance { model: &g.court, transform: Mat4::IDENTITY, palette: None, paint: [1.0; 3] }];
        if let Some(p) = g.pole.as_ref() {
            v.push(sr_render::EntityInstance { model: p, transform: Mat4::IDENTITY, palette: None, paint: [1.0; 3] });
        }
        if let Some(b) = g.board.as_ref() {
            v.push(sr_render::EntityInstance { model: b, transform: Mat4::IDENTITY, palette: None, paint: [1.0; 3] });
        }
        if let Some(m) = g.lamp.as_ref() {
            let paint = if l.night > 0.05 { sr_render::selflit_paint160(0.6 + 1.4 * l.night) } else { [0.55, 0.56, 0.58] };
            v.push(sr_render::EntityInstance { model: m, transform: Mat4::IDENTITY, palette: None, paint });
        }
        for (m, x) in l.ring_xf.iter() {
            v.push(sr_render::EntityInstance { model: *m, transform: *x, palette: None, paint: sr_render::selflit_paint160(1.0) });
        }
        v
    })
}

/// HUD: team174's mode menu in the broadcast style (None = no menu / LOOK174 off).
pub(in crate::app) fn look174_menu() -> Option<LookHud174> {
    if !on174() {
        return None;
    }
    let m = crate::app::hoop174_view()?.menu?;
    Some(LookHud174 { teams: [saints(), locals()], menu: Some((m.title, m.items, m.sel)), ..Default::default() })
}

/// HUD: the look174 view (None = old HUD path).
pub(in crate::app) fn look174_hud() -> Option<LookHud174> {
    if !on174() {
        return None;
    }
    LK.with(|l| l.borrow().hud.clone())
}

#[cfg(test)]
mod tests174 {
    use super::*;
    #[test]
    fn look174_court_paint_small() {
        let px = court_rgba(256, 128);
        assert_eq!(px.len(), 256 * 128 * 4);
        // centre pixel = gold logo or purple circle, a corner = the band
        let at = |i: usize, j: usize| { let o = (j * 256 + i) * 4; [px[o], px[o + 1], px[o + 2]] };
        let corner = at(1, 1);
        assert!(corner[2] > corner[1], "band is purple-ish: {corner:?}");
        assert!(fleur(0.0, 0.5) < 0.0 && fleur(0.0, -0.9) > 0.0);
    }
}
