// SPDX-License-Identifier: Apache-2.0
//! hoop171 (USER s171 #310 basketball): the streetball HUD, child module of mission/hud.rs (uses its font / text helpers).
//! 2K-style scorebug top-centre (court name, points / 21, game clock, FG), a call-out line under it (SWISH / 3 POINTER / BRICK ...)
//! and the SHOT METER: a vertical bar beside the player (projected from the world each frame by hoop171.rs) with the green window.
//! Layout / colours = ours (GUESSED, 2K-like); no retail basketball HUD exists in SR1.
use super::{objective_font, width};
use sr_ui::{Align, FontAtlas, Hud, UiQuad};

/// What the basketball HUD shows this frame (filled by app.rs hoop171).
#[derive(Clone, Debug, Default)]
pub struct Hoop171View {
    pub title: String,
    pub points: u32,
    pub target: u32,
    /// game clock left (s)
    pub clock: f32,
    pub makes: u32,
    pub shots: u32,
    pub threes: u32,
    /// call-out text + colour + alpha
    pub call: Option<(String, [f32; 4], f32)>,
    /// shot meter: (fill 0..1, green lo, green hi, flash = released grade colour alpha)
    pub meter: Option<(f32, f32, f32, Option<[f32; 4]>)>,
    /// meter anchor: camera-space x / tan(fov/2), y / tan(fov/2) of the point beside the player (aspect applied here)
    pub anchor: Option<[f32; 2]>,
    /// '3PT' / '2PT' tag at the player's spot (shown while he has the ball)
    pub zone: Option<u32>,
    /// hoop172: 1v1 CPU score (None = shootaround), ball: 0 loose, 1 you, 2 CPU
    pub cpu: Option<u32>,
    pub poss: u8,
}

fn shadow(out: &mut Vec<UiQuad>, f: &FontAtlas, t: &str, x: f32, cy: f32, px: f32, c: [f32; 4]) {
    let top = cy - px * 0.5;
    let o = (px * 0.07).max(1.0);
    sr_ui::text(out, f, t, x + o, top + o, px, [0.0, 0.0, 0.0, 0.65 * c[3]], Align::Left);
    sr_ui::text(out, f, t, x, top, px, c, Align::Left);
}

fn centred(out: &mut Vec<UiQuad>, f: &FontAtlas, t: &str, cx: f32, cy: f32, px: f32, c: [f32; 4]) {
    shadow(out, f, t, cx - width(f, t, px) * 0.5, cy, px, c);
}

/// Draw the basketball HUD (`s` = height / 720).
pub(super) fn draw(out: &mut Vec<UiQuad>, hud: &Hud, v: &Hoop171View, w: f32, h: f32, s: f32, margin: f32) {
    let Some(f) = objective_font(hud) else { return };
    let white = [1.0; 4];
    let gold = [1.0, 0.78, 0.15, 1.0];
    // ---- scorebug (top centre): [ STILWATER PROJECTS ][ PTS 12 / 21 ][ 2:31 ][ FG 5/9  3PT 2 ]
    let mut cells: Vec<(String, f32, [f32; 4], [f32; 4])> = vec![(v.title.clone(), 15.0, [0.10, 0.10, 0.14, 0.88], white)];
    if let Some(c) = v.cpu {
        // hoop172: YOU - CPU (the side with the ball gets the bright cell + a gold tick)
        cells.push((format!("YOU {}", v.points), 22.0, if v.poss == 1 { [0.42, 0.18, 0.64, 0.95] } else { [0.20, 0.10, 0.28, 0.92] }, gold));
        cells.push((format!("CPU {}", c), 22.0, if v.poss == 2 { [0.62, 0.14, 0.12, 0.95] } else { [0.28, 0.08, 0.08, 0.92] }, white));
    } else {
        cells.push((format!("{}", v.points), 26.0, [0.36, 0.16, 0.55, 0.92], gold));
    }
    cells.extend([
        ({
            let c = v.clock.max(0.0).ceil() as u32;
            format!("{}:{:02}", c / 60, c % 60)
        }, 22.0, [0.05, 0.05, 0.07, 0.92], if v.clock < 10.0 { [1.0, 0.35, 0.3, 1.0] } else { white }),
        (format!("FG {}/{}   3PT {}", v.makes, v.shots, v.threes), 15.0, [0.10, 0.10, 0.14, 0.88], [0.85, 0.85, 0.9, 1.0]),
    ]);
    let one = v.cpu.is_none(); // hoop172: the '/ 21' tag only on the shootaround points cell
    let bh = 38.0 * s;
    let pad = 14.0 * s;
    let ws: Vec<f32> = cells.iter().map(|(t, px, _, _)| width(f, t, px * s) + 2.0 * pad).collect();
    let extra = if one { 2.0 * pad + width(f, "/ 21", 13.0 * s) } else { 0.0 };
    let total: f32 = ws.iter().sum::<f32>() + extra;
    let mut x = w * 0.5 - total * 0.5;
    let y = margin + 4.0 * s;
    out.push(UiQuad::solid(x - 2.0 * s, y - 2.0 * s, total + 4.0 * s, bh + 4.0 * s, [0.0, 0.0, 0.0, 0.55]));
    for (i, ((t, px, bg, fg), cw)) in cells.iter().zip(&ws).enumerate() {
        let cw = if i == 1 { cw + extra } else { *cw };
        out.push(UiQuad::solid(x, y, cw, bh, *bg));
        if !one && ((i == 1 && v.poss == 1) || (i == 2 && v.poss == 2)) {
            out.push(UiQuad::solid(x + 4.0 * s, y + bh - 6.0 * s, cw - 8.0 * s, 3.0 * s, gold));
        }
        if i == 1 && one {
            let tw = width(f, t, px * s);
            shadow(out, f, t, x + pad, y + bh * 0.5, px * s, *fg);
            shadow(out, f, &format!("/ {}", v.target), x + pad + tw + 6.0 * s, y + bh * 0.58, 13.0 * s, [0.85, 0.8, 0.95, 1.0]);
        } else {
            centred(out, f, t, x + cw * 0.5, y + bh * 0.5, px * s, *fg);
        }
        x += cw;
    }
    out.push(UiQuad::solid(w * 0.5 - total * 0.5, y + bh, total, 3.0 * s, [1.0, 0.78, 0.15, 0.9]));
    // ---- call-out under the bug
    if let Some((t, c, a)) = &v.call {
        let px = 30.0 * s;
        let mut c = *c;
        c[3] *= a.clamp(0.0, 1.0);
        centred(out, f, t, w * 0.5, y + bh + 34.0 * s, px, c);
    }
    // ---- shot meter beside the player
    if let (Some((fill, lo, hi, flash)), Some([ax, ay])) = (v.meter, v.anchor) {
        let aspect = w / h.max(1.0);
        let sx = w * 0.5 * (1.0 + ax / aspect);
        let sy = h * 0.5 * (1.0 - ay);
        let (mw, mh) = (12.0 * s, 96.0 * s);
        let (mx, my) = ((sx + 34.0 * s).clamp(8.0, w - mw - 8.0), (sy - mh * 0.5).clamp(8.0, h - mh - 8.0));
        out.push(UiQuad::solid(mx - 3.0 * s, my - 3.0 * s, mw + 6.0 * s, mh + 6.0 * s, [0.0, 0.0, 0.0, 0.75]));
        out.push(UiQuad::solid(mx, my, mw, mh, [0.18, 0.18, 0.2, 0.9]));
        // green window (from the bottom)
        let (gl, gh) = (lo.clamp(0.0, 1.0), hi.clamp(0.0, 1.0));
        out.push(UiQuad::solid(mx, my + mh * (1.0 - gh), mw, mh * (gh - gl), [0.15, 0.85, 0.3, 0.95]));
        let fl = fill.clamp(0.0, 1.0);
        let col = match flash {
            Some(c) => c,
            None if fl > gh => [1.0, 0.35, 0.25, 1.0],
            None => [1.0, 1.0, 1.0, 0.95],
        };
        out.push(UiQuad::solid(mx + 2.0 * s, my + mh * (1.0 - fl), mw - 4.0 * s, mh * fl, [col[0], col[1], col[2], 0.55]));
        out.push(UiQuad::solid(mx - 5.0 * s, my + mh * (1.0 - fl) - 1.5 * s, mw + 10.0 * s, 3.0 * s, col));
    }
    if let (Some(z), Some([ax, ay])) = (v.zone, v.anchor) {
        let aspect = w / h.max(1.0);
        let sx = w * 0.5 * (1.0 + ax / aspect);
        let sy = h * 0.5 * (1.0 - ay);
        let t = if z == 3 { "3PT" } else { "2PT" };
        let c = if z == 3 { gold } else { [0.85, 0.85, 0.9, 0.85] };
        shadow(out, f, t, (sx + 30.0 * s).min(w - 60.0 * s), sy + 62.0 * s, 13.0 * s, c);
    }
}
