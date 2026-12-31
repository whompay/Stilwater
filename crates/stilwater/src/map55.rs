// SPDX-License-Identifier: Apache-2.0
//! map55 (session 55, user item 5): retail SR1 pause-map data - neighborhood ("hood") territory overlay,
//! hood / district names, explored state, retail colours. Layout + drawing live in pause_menu.rs (draw_map55).
//!
//! Evidence (VERIFIED, docs/agent_notes/map55.md):
//! - `sr_city.bbcity_xbox2` hood block at 0x2A9580: u32 size, u32 count (36); per record u32 name length (incl. NUL),
//!   name, align 4, u32 E, E raw float3 positions (an ordered RING), E float3 offsets (point INWARD), u32 L, L u32
//!   fill-triangle indices, align 4, u32 V, u32 T, 2 pointer slots, V*16 + T*6 bytes. Last record ends at 0x2C7D68.
//!   Raw X is mirrored vs the engine (engine x = -raw x).
//! - Owner colours guest 0x8281D438..44: Saints 94 00 D3, LC FF 20 20, VK FF FF 20, WR 20 20 FF; unexplored (15,15,15,140).
//! - neighborhoods.xtbl Name/Owner/District/DisplayName/ExploredAtStart; US_Strings HOOD_* / DISTRICT_* / MAP_BLANK_DISTRICT.
//! - Saints-owned hoods by mission (research lua hood_set_owner(.., "Playas")); sr_city_main gives ts_saintsrow01 at start.
//! GUESSED: fill / glow alphas and widths (tuned on the retail captures map55r_*), explored = ExploredAtStart or visited.

use std::sync::{Arc, Mutex, OnceLock};

/// STILWATER_MAP55=0 = the old pause map / radar route look.
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MAP55").map(|v| v != "0").unwrap_or(true))
}

pub const OVERLAY_TEX: &str = "map55_hoods.tga";
const TEX: usize = 2048;

/// Retail owner RGB (0 Saints, 1 LC, 2 VK, 3 WR).
/// Saints: the guest word is 94 00 D3 but retail captures show MAGENTA (R = B, map55r_a_open border 101,20,101) -> (150,10,150).
pub const OWNER_RGB: [[u8; 3]; 4] = [[150, 10, 150], [0xFF, 0x20, 0x20], [0xFF, 0xFF, 0x20], [0x20, 0x20, 0xFF]];
/// Personal waypoint / route (retail 69,243,0) and mission route (0,209,223), sRGB 0..1.
pub const ROUTE_PERSONAL: [f32; 4] = [69.0 / 255.0, 243.0 / 255.0, 0.0, 1.0];
pub const ROUTE_MISSION: [f32; 4] = [0.0, 209.0 / 255.0, 223.0 / 255.0, 1.0];

pub struct Hood {
    pub name: String,
    pub label: String,
    pub district: String,
    pub owner0: u8,
    pub explored0: bool,
    /// engine x/z
    pub ring: Vec<[f32; 2]>,
    pub off: Vec<[f32; 2]>,
    pub tris: Vec<[u32; 3]>,
}

impl Hood {
    pub fn contains(&self, p: [f32; 2]) -> bool {
        self.tris.iter().any(|t| {
            let (a, b, c) = (self.ring[t[0] as usize], self.ring[t[1] as usize], self.ring[t[2] as usize]);
            let s = |p1: [f32; 2], p2: [f32; 2], p3: [f32; 2]| (p1[0] - p3[0]) * (p2[1] - p3[1]) - (p2[0] - p3[0]) * (p1[1] - p3[1]);
            let (d1, d2, d3) = (s(p, a, b), s(p, b, c), s(p, c, a));
            !((d1 < 0.0 || d2 < 0.0 || d3 < 0.0) && (d1 > 0.0 || d2 > 0.0 || d3 > 0.0))
        })
    }
}

fn be32(d: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_be_bytes(d.get(o..o + 4)?.try_into().ok()?))
}
fn bef(d: &[u8], o: usize) -> Option<f32> {
    be32(d, o).map(f32::from_bits)
}

/// Parse the 36 hood records (geometry only).
pub fn parse_hoods(d: &[u8]) -> Option<Vec<(String, Vec<[f32; 2]>, Vec<[f32; 2]>, Vec<[u32; 3]>)>> {
    const AT: usize = 0x2A9580;
    let size = be32(d, AT)? as usize;
    let count = be32(d, AT + 4)? as usize;
    let end = AT + 4 + size;
    if count == 0 || count > 256 || end > d.len() {
        return None;
    }
    let mut p = AT + 8;
    let mut out = Vec::new();
    for _ in 0..count {
        let n = be32(d, p)? as usize;
        p += 4;
        let name = String::from_utf8_lossy(d.get(p..p + n)?).trim_end_matches('\0').to_owned();
        p = (p + n + 3) & !3;
        let e = be32(d, p)? as usize;
        p += 4;
        if e > 100_000 {
            return None;
        }
        let mut ring = Vec::with_capacity(e);
        for k in 0..e {
            let (x, z) = (bef(d, p + 12 * k)?, bef(d, p + 12 * k + 8)?);
            ring.push([-x, z]);
        }
        p += 12 * e;
        let mut off = Vec::with_capacity(e);
        for k in 0..e {
            let (x, z) = (bef(d, p + 12 * k)?, bef(d, p + 12 * k + 8)?);
            off.push([-x, z]);
        }
        p += 12 * e;
        let l = be32(d, p)? as usize;
        p += 4;
        let mut tris = Vec::with_capacity(l / 3);
        for k in 0..l / 3 {
            let t = [be32(d, p + 12 * k)?, be32(d, p + 12 * k + 4)?, be32(d, p + 12 * k + 8)?];
            if t.iter().any(|&i| i as usize >= e) {
                return None;
            }
            tris.push(t);
        }
        p = (p + 4 * l + 3) & !3;
        let (v, t) = (be32(d, p)? as usize, be32(d, p + 4)? as usize);
        p += 16 + 16 * v + 6 * t;
        if ring.iter().flatten().chain(off.iter().flatten()).any(|f| !f.is_finite()) {
            return None;
        }
        out.push((name, ring, off, tris));
    }
    (p == end).then_some(out)
}

fn tag<'a>(b: &'a str, t: &str) -> Option<&'a str> {
    let o = format!("<{t}>");
    let s = b.find(&o)? + o.len();
    let e = b[s..].find('<')? + s;
    Some(b[s..e].trim())
}

fn owner_index(s: &str) -> u8 {
    match s.trim().to_ascii_lowercase().as_str() {
        "playas" | "saints" => 0,
        "los carnales" | "carnales" => 1,
        "vice lords" | "vice kings" => 2,
        "rollerz" | "westside rollerz" => 3,
        _ => 2,
    }
}

static HOODS: OnceLock<Arc<Vec<Hood>>> = OnceLock::new();

pub fn hoods() -> Option<&'static Arc<Vec<Hood>>> {
    HOODS.get()
}

/// Load hood geometry + names (once). Called from Frontend::load_textures.
pub fn load(assets: &crate::assets::Assets) {
    if HOODS.get().is_some() {
        return;
    }
    let Ok(city) = assets.read("sr_city.bbcity_xbox2") else {
        log::warn!("map55: sr_city.bbcity_xbox2 not found");
        return;
    };
    let Some(geo) = parse_hoods(&city) else {
        log::warn!("map55: hood block did not parse");
        return;
    };
    let strings = assets.read("US_Strings.txt").map(|b| crate::frontend::parse_us_strings(&b)).unwrap_or_default();
    let nb = assets.read("neighborhoods.xtbl").map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let ds = assets.read("districts.xtbl").map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let district_label = |name: &str| -> String {
        for blk in ds.split("<District>").skip(1) {
            if tag(blk, "Name").is_some_and(|n| n.eq_ignore_ascii_case(name)) {
                if let Some(s) = tag(blk, "DisplayName").and_then(|k| strings.get(k)) {
                    return s.clone();
                }
            }
        }
        name.to_owned()
    };
    let fmt = strings.get("MAP_BLANK_DISTRICT").cloned().unwrap_or_else(|| "%s District".into());
    let mut out = Vec::new();
    for (name, ring, off, tris) in geo {
        let blk = nb.split("<Neighborhood>").skip(1).find(|b| tag(b, "Name").is_some_and(|n| n.eq_ignore_ascii_case(&name)));
        let (label, district, owner0, explored0) = match blk {
            Some(b) => (
                tag(b, "DisplayName").and_then(|k| strings.get(k)).cloned().or_else(|| tag(b, "BorderName").map(str::to_owned)).unwrap_or_else(|| name.clone()),
                tag(b, "District").map(|d| fmt.replace("%s", &district_label(d))).unwrap_or_default(),
                tag(b, "Owner").map(owner_index).unwrap_or(2),
                b.contains("ExploredAtStart"),
            ),
            None => (name.clone(), String::new(), 2, false),
        };
        out.push(Hood { name, label, district, owner0, explored0, ring, off, tris });
    }
    log::info!("map55: {} hoods ({} explored at start)", out.len(), out.iter().filter(|h| h.explored0).count());
    for h in &out {
        let n = h.ring.len().max(1) as f32;
        log::debug!("map55 hood {} at {:.0},{:.0} explored0 {} owner {}", h.name, h.ring.iter().map(|p| p[0]).sum::<f32>() / n, h.ring.iter().map(|p| p[1]).sum::<f32>() / n, h.explored0, h.owner0);
    }
    let _ = HOODS.set(Arc::new(out));
}

/// Hood that a mission hands to the Saints (research lua hood_set_owner(.., "Playas"), VERIFIED).
fn saints_after(mission: &str) -> &'static [&'static str] {
    match mission {
        "lc01" => &["lc_barrio03", "lc_factory01"],
        "lc04" => &["lc_factory04"],
        "lc05" => &["lc_docks01"],
        "lc08" => &["lc_barrio02"],
        "lc09" => &["lc_barrio01"],
        "lc10" => &["lc_airport01"],
        "tss02" => &["ts_saintsrow02"],
        "vk01" => &["vk_redlight01"],
        "vk02" => &["vk_downtown02"],
        "vk03a" => &["vk_redlight03"],
        "vk05" => &["vk_highend01"],
        "vk06a" => &["vk_highend02"],
        "vk06b" => &["vk_museum01"],
        "vk07" => &["vk_museum02"],
        "vk08" => &["vk_downtown04"],
        "vk09" => &["vk_downtown03"],
        "wr02" => &["wr_chinatown01"],
        "wr03" => &["wr_apartments01"],
        "wr06" => &["wr_arena01"],
        _ => &[],
    }
}

/// Live state: owners + explored (per hood). Key = what the baked overlay shows.
#[derive(Clone, PartialEq, Default)]
pub struct HoodState {
    pub owner: Vec<u8>,
    pub explored: Vec<bool>,
}

struct Live {
    state: HoodState,
    visited: Vec<bool>,
    baked: Option<HoodState>,
    job: Option<std::sync::mpsc::Receiver<(HoodState, sr_render::texture::TextureData)>>,
    up176: Option<(HoodState, sr_render::staged::TextureUpload)>, // world176 #314: upload in pieces
    t: f32,
}

static LIVE: Mutex<Option<Live>> = Mutex::new(None);

/// Current hood state (for labels / hidden icons). Empty when hoods did not load.
pub fn state() -> HoodState {
    LIVE.lock().ok().and_then(|l| l.as_ref().map(|l| l.state.clone())).unwrap_or_default()
}

fn ovlstage176_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_OVLSTAGE176").map_or(true, |v| v.trim() != "0"))
}

/// Per frame (app.rs): track visited hoods, recompute owners from the done list, (re)bake the overlay on a worker
/// and upload it when ready.
pub fn frame(renderer: &mut sr_render::Renderer, dt: f32, player: [f32; 2], done: &[String]) {
    if !on() {
        return;
    }
    let Some(hoods) = hoods() else { return };
    let Ok(mut g) = LIVE.lock() else { return };
    let live = g.get_or_insert_with(|| Live { state: HoodState::default(), visited: vec![false; hoods.len()], baked: None, job: None, up176: None, t: 1.0 });
    // map55 MAPSAVE55: explored hoods from a loaded save replace the visited set
    if let Some(names) = PENDING.lock().ok().and_then(|mut p| p.take()) {
        live.visited = hoods.iter().map(|h| names.iter().any(|n| n.eq_ignore_ascii_case(&h.name))).collect();
        live.t = 1.0;
        log::info!("map55: save restored {} visited hoods {:?}", names.len(), names);
    }
    live.t += dt;
    if live.t >= 0.5 {
        live.t = 0.0;
        if let Some(i) = hoods.iter().position(|h| h.contains(player)) {
            if !live.visited[i] {
                live.visited[i] = true;
            }
        }
        let mut owner: Vec<u8> = hoods.iter().map(|h| if h.name == "ts_saintsrow01" { 0 } else { h.owner0 }).collect();
        for m in done {
            for n in saints_after(m.as_str()).iter().chain(crate::sr1fix57::stronghold_hoods(m.as_str())) { // sr1fix57 SAVEPT57: + stronghold hoods
                if let Some(i) = hoods.iter().position(|h| h.name == *n) {
                    owner[i] = 0;
                }
            }
        }
        let explored = hoods.iter().zip(&live.visited).zip(&owner).map(|((h, v), o)| h.explored0 || *v || *o == 0).collect();
        live.state = HoodState { owner, explored };
    }
    // world176 #314 OVLSTAGE176 (default ON, =0 old): the whole overlay in one frame = 40-76 ms each time a new hood is entered (18053).
    if let Some((_, up)) = &mut live.up176 {
        if renderer.step_overlay_upload176(up, 1 << 20) {
            log::info!("map55: hood overlay baked + uploaded in pieces");
            live.baked = live.up176.take().map(|x| x.0);
        }
    } else if let Some(rx) = &live.job {
        if let Ok((st, tex)) = rx.try_recv() {
            if ovlstage176_on() { live.up176 = Some((st, renderer.begin_overlay_upload176(tex))); live.job = None; return; }
            renderer.upload_overlay_texture(&tex);
            log::info!("map55: hood overlay baked + uploaded");
            live.baked = Some(st);
            live.job = None;
        }
    } else if live.baked.as_ref() != Some(&live.state) && !live.state.owner.is_empty() {
        let (tx, rx) = std::sync::mpsc::channel();
        let st = live.state.clone();
        let hoods = Arc::clone(hoods);
        std::thread::spawn(move || {
            let tex = bake(&hoods, &st);
            let _ = tx.send((st, tex));
        });
        live.job = Some(rx);
    }
}

pub fn overlay_ready() -> bool {
    LIVE.lock().ok().is_some_and(|l| l.as_ref().is_some_and(|l| l.baked.is_some()))
}

/// Hood under an engine x/z point.
pub fn hood_at(p: [f32; 2]) -> Option<usize> {
    hoods()?.iter().position(|h| h.contains(p))
}

/// CPU raster of the territory overlay in map UV space (TEX x TEX RGBA8).
pub fn bake(hoods: &[Hood], st: &HoodState) -> sr_render::texture::TextureData {
    let proj = sr_ui::MapProjection::default();
    let n = TEX;
    let to_px = |p: [f32; 2]| {
        let [u, v] = proj.uv(p[0], p[1]);
        [u * n as f32, v * n as f32]
    };
    // metres per texel (x, z)
    let (mx, mz) = (1.0 / (proj.u_per_x * n as f32), 1.0 / (proj.v_per_z * n as f32));
    let mut id = vec![0u8; n * n];
    for (hi, h) in hoods.iter().enumerate() {
        let pts: Vec<[f32; 2]> = h.ring.iter().map(|&p| to_px(p)).collect();
        for t in &h.tris {
            let (a, b, c) = (pts[t[0] as usize], pts[t[1] as usize], pts[t[2] as usize]);
            let x0 = a[0].min(b[0]).min(c[0]).floor().max(0.0) as usize;
            let x1 = (a[0].max(b[0]).max(c[0]).ceil() as usize).min(n - 1);
            let y0 = a[1].min(b[1]).min(c[1]).floor().max(0.0) as usize;
            let y1 = (a[1].max(b[1]).max(c[1]).ceil() as usize).min(n - 1);
            let s = |p1: [f32; 2], p2: [f32; 2], p3: [f32; 2]| (p1[0] - p3[0]) * (p2[1] - p3[1]) - (p2[0] - p3[0]) * (p1[1] - p3[1]);
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let p = [x as f32 + 0.5, y as f32 + 0.5];
                    let (d1, d2, d3) = (s(p, a, b), s(p, b, c), s(p, c, a));
                    if !((d1 < 0.0 || d2 < 0.0 || d3 < 0.0) && (d1 > 0.0 || d2 > 0.0 || d3 > 0.0)) {
                        id[y * n + x] = hi as u8 + 1;
                    }
                }
            }
        }
    }
    // border glow strength per texel (0..1), from the distance (metres) to the hood's own ring.
    const LINE: f32 = 2.5; // GUESSED: bright core half-width (m)
    const GLOW: f32 = 15.0; // GUESSED: inner glow band (m)
    let mut glow = vec![0f32; n * n];
    for (hi, h) in hoods.iter().enumerate() {
        let m = h.ring.len();
        for i in 0..m {
            let (a, b) = (h.ring[i], h.ring[(i + 1) % m]);
            let (pa, pb) = (to_px(a), to_px(b));
            let r = GLOW / mx.min(mz) + 2.0;
            let x0 = (pa[0].min(pb[0]) - r).floor().max(0.0) as usize;
            let x1 = ((pa[0].max(pb[0]) + r).ceil() as usize).min(n - 1);
            let y0 = (pa[1].min(pb[1]) - r).floor().max(0.0) as usize;
            let y1 = ((pa[1].max(pb[1]) + r).ceil() as usize).min(n - 1);
            let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
            let len2 = (dx * dx + dz * dz).max(1e-6);
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let k = y * n + x;
                    if id[k] != hi as u8 + 1 && id[k] != 0 {
                        continue;
                    }
                    // texel centre in metres relative to a
                    let px = (x as f32 + 0.5 - pa[0]) * mx;
                    let pz = (y as f32 + 0.5 - pa[1]) * mz;
                    let t = ((px * dx + pz * dz) / len2).clamp(0.0, 1.0);
                    let d = ((px - dx * t).powi(2) + (pz - dz * t).powi(2)).sqrt();
                    let inside = id[k] == hi as u8 + 1;
                    let g = if d <= LINE { 1.0 } else if inside { 0.5 * (1.0 - (d - LINE) / (GLOW - LINE)).max(0.0).powf(1.5) } else { 0.0 };
                    if g > glow[k] {
                        glow[k] = g;
                    }
                }
            }
        }
    }
    let mut rgba = vec![0u8; n * n * 4];
    for k in 0..n * n {
        let h = id[k];
        let (rgb, fill, gscale) = if h == 0 {
            // outside every hood: only the outer edge line of a neighbour
            ([0u8; 3], 0.0, 0.0)
        } else {
            let i = h as usize - 1;
            if st.explored.get(i).copied().unwrap_or(true) {
                (OWNER_RGB[st.owner.get(i).copied().unwrap_or(2) as usize & 3], 0.15, 1.0)
            } else {
                ([15, 15, 15], 140.0 / 255.0, 0.25)
            }
        };
        let g = glow[k] * gscale;
        let (r, gg, b, a) = if h != 0 && g > 0.0 && gscale < 1.0 {
            // unexplored: grey edge on the dark fill
            let a = fill + (1.0 - fill) * g * 0.6;
            (60u8, 60u8, 60u8, a)
        } else {
            (rgb[0], rgb[1], rgb[2], fill + (1.0 - fill) * g * 0.9)
        };
        rgba[k * 4..k * 4 + 4].copy_from_slice(&[r, gg, b, (a.clamp(0.0, 1.0) * 255.0) as u8]);
    }
    sr_render::texture::TextureData {
        name: OVERLAY_TEX.into(),
        width: n as u32,
        height: n as u32,
        format: sr_render::texture::TexFormat::Rgba8,
        levels: vec![rgba],
        alpha: sr_render::texture::AlphaMode::Blend,
        border_clear: false,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn owner_names() {
        assert_eq!(super::owner_index("Vice Lords"), 2);
        assert_eq!(super::owner_index("Playas"), 0);
    }
}

static CASH: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
pub fn set_cash(c: i64) {
    CASH.store(c, std::sync::atomic::Ordering::Relaxed);
}
/// Retail "$1,234.00".
pub fn cash_text() -> String {
    let c = CASH.load(std::sync::atomic::Ordering::Relaxed);
    let s = c.unsigned_abs().to_string();
    let mut g = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            g.push(',');
        }
        g.push(ch);
    }
    format!("{}${g}.00", if c < 0 { "-" } else { "" })
}

/// El train stations (bbcity block right after the hoods, VERIFIED: 8 records EL_SUBURBS..EL_MUSEUM; EL_SAINTS_ROW
/// = engine 580,136 = the retail train icon in map55r_a_open). Returns (name, engine x/z = mean of the 8 points).
pub fn parse_stations(d: &[u8]) -> Vec<(String, [f32; 2])> {
    const END: usize = 0x2C7D68;
    let mut out = Vec::new();
    let Some(n) = be32(d, END + 0x18) else { return out };
    if n == 0 || n > 64 {
        return out;
    }
    for k in 0..n as usize {
        let r = END + 0x1C + k * 0x1D8;
        let Some(nb) = d.get(r..r + 32) else { break };
        let name = String::from_utf8_lossy(nb.split(|&b| b == 0).next().unwrap_or(&[])).into_owned();
        if !name.starts_with("EL_") {
            break;
        }
        let (mut x, mut z) = (0.0, 0.0);
        for j in 0..8 {
            x += bef(d, r + 72 + 48 * j).unwrap_or(0.0);
            z += bef(d, r + 80 + 48 * j).unwrap_or(0.0);
        }
        out.push((name, [-x / 8.0, z / 8.0]));
    }
    out
}

/// True when the hood at this point is Saints-owned now (strongholds there are done).
pub fn saints_hood(p: [f32; 2]) -> bool {
    let st = state();
    hood_at(p).is_some_and(|i| st.owner.get(i) == Some(&0))
}

// ---------------------------------------------------------------- map55 MAPSAVE55: explored hoods in the save
// Retail keeps the explored state in the save (an unexplored hood stays dark after a load). Stored as
// SaveGame.unlocked_items entries "map55_hood:<name>" (no save format change). STILWATER_MAPSAVE55=0 = old (per session).
pub const SAVE_PREFIX: &str = "map55_hood:";
static PENDING: Mutex<Option<Vec<String>>> = Mutex::new(None);

pub fn save_on() -> bool {
    on() && std::env::var("STILWATER_MAPSAVE55").map(|v| v != "0").unwrap_or(true)
}

/// Hoods the player has visited this game (names), for the save.
pub fn visited_names() -> Vec<String> {
    let Some(hoods) = hoods() else { return Vec::new() };
    let Ok(g) = LIVE.lock() else { return Vec::new() };
    let Some(live) = g.as_ref() else { return Vec::new() };
    hoods.iter().zip(&live.visited).filter(|(_, v)| **v).map(|(h, _)| h.name.clone()).collect()
}

/// A save was loaded: its visited hoods replace the current set (applied on the next frame).
pub fn set_visited(names: Vec<String>) {
    if let Ok(mut p) = PENDING.lock() {
        *p = Some(names);
    }
}

/// QA (STILWATER_MAP55_QASAVE=secs / STILWATER_MAP55_QALOAD=secs): 1 = quick-save now, 2 = read the quick save's
/// explored hoods now (only those, no teleport). Fires once.
pub fn qa_save_step(dt: f32) -> u8 {
    static T: Mutex<f32> = Mutex::new(0.0);
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.load(std::sync::atomic::Ordering::Relaxed) {
        return 0;
    }
    let env = |k: &str| std::env::var(k).ok().and_then(|v| v.trim().parse::<f32>().ok());
    let (save, load) = (env("STILWATER_MAP55_QASAVE"), env("STILWATER_MAP55_QALOAD"));
    let Some(at) = save.or(load) else {
        DONE.store(true, std::sync::atomic::Ordering::Relaxed);
        return 0;
    };
    let Ok(mut t) = T.lock() else { return 0 };
    *t += dt;
    if *t < at {
        return 0;
    }
    DONE.store(true, std::sync::atomic::Ordering::Relaxed);
    if save.is_some() { 1 } else { 2 }
}
