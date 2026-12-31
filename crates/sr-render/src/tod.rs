// SPDX-License-Identifier: Apache-2.0
//! Time of day: keyframes from `time_of_day.xtbl` (misc.vpp_xbox2) and the
//! interpolated lighting the renderer uses.
//!
//! The table has 19 `Time_Segment`s, each with a `<Time>` in hhmm (600 =
//! 06:00, 2159 = 21:59, 0 = midnight). Fields read here (all colours 0..255
//! sRGB in the file, stored here as 0..1):
//! - `Colors/Skybox_Colors/Pos1..Pos4`: vertical sky gradient. Pos1/Pos2 are
//!   the light horizon colours, Pos4 the deep zenith blue (midday: (164,182,241)
//!   .. (86,123,243)), so Pos1 = horizon, Pos4 = zenith (inferred from values).
//! - `Colors/Level_Ambient_Light_Color`, `Colors/Tod_Light_Color` (sun/moon
//!   light), `Colors/Fill_Light_Color` + `Fill_Pos_Override/Heading,Elevation`.
//! - `Colors/Haze_Color`, `Colors/Haze_Height` (8..20; treated as degrees of the
//!   horizon haze band: a guess).
//! - `Fog/Fog_Strength`, `Fog/Fog_Color` (`Fog_Start/End_Distance` are 0..200 and
//!   clearly not metres in the engine's sense; not used).
//! - `Sun/Sun_Rotation_Angle` (0 at dawn, 180 at dusk: the visible sun's arc),
//!   `Sun/Light_Rotation_Angle` (the directional light's arc, kept off the
//!   horizon), `Sun/Sun_Color1`, `Sun/Sun_Glow_Color/Strength/Power`.
//! - `Clouds/Cloud_Color`, `Cloud_Sun_Color`; `Colors/Stars_Amount`.
//! Verified: field names and values (read from the file). Guessed: how the
//! game maps the arc angles to a direction (we use an east-west arc tilted 25
//! degrees towards +Z) and the haze height unit.

use glam::Vec3;
use sr_tables::xml::{Element, parse_bytes};

/// One keyframe (or an interpolated state).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TodKey {
    /// Hours, 0..24.
    pub hour: f32,
    /// Horizon .. zenith (sRGB 0..1).
    pub sky: [Vec3; 4],
    // s10-menu_clouds: retail secondary dusk ramp and noise fields.
    /// Retail `Skybox_Colors_Blend/Pos2_2..Pos4_2`; Pos1 is not present in
    /// the source table and remains the primary horizon colour.
    pub sky_blend: [Vec3; 4],
    pub sky_noise: [f32; 2],
    pub haze: Vec3,
    pub haze_height: f32,
    pub ambient: Vec3,
    pub light: Vec3,
    pub fill: Vec3,
    pub fill_heading: f32,
    pub fill_elevation: f32,
    pub fog_strength: f32,
    pub fog_color: Vec3,
    /// look54: Fog/Fog_Start_Distance, Fog_End_Distance (metres; retail linear fog, FOG54).
    pub fog_start_d: f32,
    pub fog_end_d: f32,
    /// sky84: retail SR2 Fog/Fog_Mid_Distance, Fog_Strength_Mid, Fog_Color_Mid (3-point fog: start -> mid -> end).
    pub fog_mid_d: f32,
    pub fog_strength_mid: f32,
    pub fog_color_mid: Vec3,
    pub sun_angle: f32,
    pub light_angle: f32,
    pub sun_color: Vec3,
    pub sun_glow: Vec3,
    pub sun_glow_strength: f32,
    pub sun_glow_power: f32,
    pub cloud: Vec3,
    pub cloud_sun: Vec3,
    pub cloud_new: Vec3,
    pub cloud2: Vec3,
    pub cloud_new2: Vec3,
    pub stars: f32,
    /// sr1look64: key comes from the SR1 table (FOG64 etc. are SR1-only; SR2 keys = false).
    pub sr1: bool,
    /// sr1look64: SR1 Colors/Tree_Ambient_Light_Color (retail tree ambient; night = dark blue-grey).
    pub tree_ambient: Vec3,
    /// world86e: retail SR2 Lighting/Shadow_Hardness (1 = SR1 / default; SR2 0.37 night .. 0.75 day).
    pub shadow_hardness: f32,
    /// light118: SR1 Colors/Char_Ambient/Char_Ambient_Light, _Mid, _Dark (retail per-TOD character ambient, VERIFIED
    /// table fields; parsed by retail sub_8214D6C0 into segment +148/+160/+172). How retail spreads them over the body: GUESSED (lib.rs).
    pub char_light: Vec3,
    pub char_mid: Vec3,
    pub char_dark: Vec3,
}

impl Default for TodKey {
    /// `Midday1` from the retail table (10:00) moved to 14:00 lighting.
    fn default() -> Self {
        let c = |r: f32, g: f32, b: f32| Vec3::new(r, g, b) / 255.0;
        Self {
            hour: 14.0,
            sky: [c(164., 182., 241.), c(164., 182., 241.), c(110., 126., 246.), c(86., 123., 243.)],
            sky_blend: [c(164., 182., 241.), c(164., 182., 241.), c(110., 126., 246.), c(86., 123., 243.)],
            sky_noise: [0.1, 0.2],
            haze: c(182., 182., 204.),
            haze_height: 13.0,
            ambient: c(103., 113., 129.),
            light: c(200., 173., 157.),
            fill: c(57., 68., 72.),
            fill_heading: 132.0,
            fill_elevation: 10.0,
            fog_strength: 0.5,
            fog_color: c(200., 169., 166.),
            fog_start_d: 0.0, // look54
            fog_end_d: 150.0, // look54
            fog_mid_d: 75.0, fog_strength_mid: 0.25, fog_color_mid: c(200., 169., 166.), // sky84
            sun_angle: 96.0,
            light_angle: 95.0,
            sun_color: c(253., 253., 253.),
            sun_glow: c(36., 36., 36.),
            sun_glow_strength: 1.3,
            sun_glow_power: 25.0,
            cloud: c(201., 201., 201.),
            cloud_sun: c(255., 255., 255.),
            cloud_new: c(255., 255., 255.),
            cloud2: c(201., 201., 201.),
            cloud_new2: c(255., 255., 255.),
            stars: 0.0,
            sr1: false, // sr1look64
            tree_ambient: c(77., 84., 96.), // sr1look64
            shadow_hardness: 1.0, // world86e
            char_light: c(77., 105., 108.), char_mid: c(80., 80., 80.), char_dark: c(213., 224., 225.), // light118: retail Midday1
        }
    }
}

fn colour(e: &Element, path: &str) -> Option<Vec3> {
    let c = e.path(path)?;
    Some(Vec3::new(c.f32_at("R")?, c.f32_at("G")?, c.f32_at("B")?) / 255.0)
}

impl TodKey {
    // SR2 keeps sky, directional lighting and fog directly under Time_Segment.
    fn from_sr2_segment(seg: &Element) -> Option<Self> {
        let hhmm = seg.f32_at("Time")?;
        let skybox = seg.child("Skybox")?;
        let palette = skybox.child("Skybox_Colors")?;
        let sky = [colour(palette,"Pos1")?, colour(palette,"Pos2")?,
                   colour(palette,"Pos3")?, colour(palette,"Pos4")?];
        let lighting = seg.child("Lighting")?;
        let sun = skybox.child("Sun")?;
        let fog = seg.child("Fog")?;
        let fill = colour(lighting,"Tod_Back_Color")?;
        let light = colour(lighting,"Tod_Light_Color")? * lighting.f32_at("Tod_Light_Color_Multiplier").unwrap_or(1.);
        let hardness = lighting.f32_at("Shadow_Hardness").unwrap_or(1.).clamp(0.,1.);
        let angle = sun.f32_at("Sun_Rotation_Angle")?;
        Some(Self {
            hour: (hhmm/100.).floor() + (hhmm%100.)/60.,
            sky, sky_blend: sky, sky_noise: [0.;2],
            haze: colour(fog,"Fog_Color_End")?, fog_color: colour(fog,"Fog_Color_End")?,
            fog_start_d: fog.f32_at("Fog_Start_Distance")?,
            fog_end_d: fog.f32_at("Fog_End_Distance")?,
            fog_mid_d: fog.f32_at("Fog_Mid_Distance").unwrap_or(150.0), // sky84
            fog_strength_mid: fog.f32_at("Fog_Strength_Mid").unwrap_or(0.55), // sky84
            fog_color_mid: colour(fog,"Fog_Color_Mid").or_else(|| colour(fog,"Fog_Color_End"))?, // sky84
            fog_strength: fog.f32_at("Fog_Strength_End")?,
            // The forward renderer approximates SR2's indirect light with its ambient term.
            ambient: colour(lighting,"Level_Ambient_Light_Color")? + light * (1.-hardness),
            light, fill, sun_angle: angle,
            light_angle: lighting.f32_at("Sun_Light_Rotation_Angle").unwrap_or(angle),
            sun_color: colour(sun,"Sun_Colors/Sun_Color1")?,
            sun_glow: colour(sun,"Sun_Glow_Color")?,
            sun_glow_strength: sun.f32_at("Sun_Glow_Strength")?,
            sun_glow_power: sun.f32_at("Sun_Glow_Power")?,
            cloud: colour(skybox,"Clouds/Back_Lighting_Color")?,
            cloud_sun: colour(skybox,"Clouds/Front_Lighting_Color")?,
            stars: skybox.f32_at("Stars/Max_Star_Brightness/Star_Brightness").unwrap_or(0.),
            shadow_hardness: hardness, // world86e
            ..Default::default()
        })
    }

    fn from_element(seg: &Element) -> Option<Self> {
        let d = Self::default();
        let Some(p) = seg.child("Parameters") else { return Self::from_sr2_segment(seg) };
        let time = seg.f32_at("Time")?;
        let hour = (time / 100.0).floor() + (time % 100.0) / 60.0;
        let col = |path: &str, def: Vec3| colour(p, path).unwrap_or(def);
        let num = |path: &str, def: f32| p.f32_at(path).filter(|v| v.is_finite()).unwrap_or(def);
        Some(Self {
            hour: hour.rem_euclid(24.0),
            sky: [
                col("Colors/Skybox_Colors/Pos1", d.sky[0]),
                col("Colors/Skybox_Colors/Pos2", d.sky[1]),
                col("Colors/Skybox_Colors/Pos3", d.sky[2]),
                col("Colors/Skybox_Colors/Pos4", d.sky[3]),
            ],
            sky_blend: [
                d.sky[0],
                col("Colors/Skybox_Colors_Blend/Pos2_2", d.sky_blend[1]),
                col("Colors/Skybox_Colors_Blend/Pos3_2", d.sky_blend[2]),
                col("Colors/Skybox_Colors_Blend/Pos4_2", d.sky_blend[3]),
            ],
            sky_noise: [
                num("Colors/Skybox_Colors/Sky_Noise_1", d.sky_noise[0]),
                num("Colors/Skybox_Colors_Blend/Sky_Noise_2", d.sky_noise[1]),
            ],
            haze: col("Colors/Haze_Color", d.haze),
            haze_height: num("Colors/Haze_Height", d.haze_height),
            ambient: col("Colors/Level_Ambient_Light_Color", d.ambient),
            light: col("Colors/Tod_Light_Color", d.light),
            fill: col("Colors/Fill_Light_Color", d.fill),
            fill_heading: num("Fill_Pos_Override/Heading", d.fill_heading),
            fill_elevation: num("Fill_Pos_Override/Elevation", d.fill_elevation),
            fog_strength: num("Fog/Fog_Strength", d.fog_strength),
            fog_color: col("Fog/Fog_Color", d.fog_color),
            fog_start_d: num("Fog/Fog_Start_Distance", d.fog_start_d), // look54
            fog_end_d: num("Fog/Fog_End_Distance", d.fog_end_d), // look54
            fog_mid_d: d.fog_mid_d, fog_strength_mid: d.fog_strength_mid, fog_color_mid: d.fog_color_mid, // sky84 (SR1 table has no mid point)
            sun_angle: num("Sun/Sun_Rotation_Angle", d.sun_angle),
            light_angle: num("Sun/Light_Rotation_Angle", d.light_angle),
            sun_color: col("Sun/Sun_Colors/Sun_Color1", d.sun_color),
            sun_glow: col("Sun/Sun_Glow_Color", d.sun_glow),
            sun_glow_strength: num("Sun/Sun_Glow_Strength", d.sun_glow_strength),
            sun_glow_power: num("Sun/Sun_Glow_Power", d.sun_glow_power),
            cloud: col("Clouds/Cloud_Color", d.cloud),
            cloud_sun: col("Clouds/Cloud_Sun_Color", d.cloud_sun),
            cloud_new: col("Clouds/Cloud_Color_New", d.cloud_new),
            cloud2: col("Clouds/Cloud_Color_2", d.cloud2),
            cloud_new2: col("Clouds/Cloud_Color_New_2", d.cloud_new2),
            stars: num("Colors/Stars_Amount", d.stars),
            sr1: true, // sr1look64
            tree_ambient: col("Colors/Tree_Ambient_Light_Color", d.tree_ambient), // sr1look64
            shadow_hardness: 1.0, // world86e
            char_light: col("Colors/Char_Ambient/Char_Ambient_Light", d.char_light), // light118
            char_mid: col("Colors/Char_Ambient/Char_Ambient_Mid", d.char_mid), // light118
            char_dark: col("Colors/Char_Ambient/Char_Ambient_Dark", d.char_dark), // light118
        })
    }

    fn lerp(&self, o: &Self, t: f32) -> Self {
        let v = |a: Vec3, b: Vec3| a.lerp(b, t);
        let f = |a: f32, b: f32| a + (b - a) * t;
        // Angles: interpolate the short way round.
        let ang = |a: f32, b: f32| {
            let d = (b - a + 540.0).rem_euclid(360.0) - 180.0;
            a + d * t
        };
        Self {
            hour: f(self.hour, o.hour),
            sky: [v(self.sky[0], o.sky[0]), v(self.sky[1], o.sky[1]), v(self.sky[2], o.sky[2]), v(self.sky[3], o.sky[3])],
            sky_blend: [v(self.sky_blend[0], o.sky_blend[0]), v(self.sky_blend[1], o.sky_blend[1]), v(self.sky_blend[2], o.sky_blend[2]), v(self.sky_blend[3], o.sky_blend[3])],
            sky_noise: [f(self.sky_noise[0], o.sky_noise[0]), f(self.sky_noise[1], o.sky_noise[1])],
            haze: v(self.haze, o.haze),
            haze_height: f(self.haze_height, o.haze_height),
            ambient: v(self.ambient, o.ambient),
            light: v(self.light, o.light),
            fill: v(self.fill, o.fill),
            fill_heading: ang(self.fill_heading, o.fill_heading),
            fill_elevation: f(self.fill_elevation, o.fill_elevation),
            fog_strength: f(self.fog_strength, o.fog_strength),
            fog_color: v(self.fog_color, o.fog_color),
            fog_start_d: f(self.fog_start_d, o.fog_start_d), // look54
            fog_end_d: f(self.fog_end_d, o.fog_end_d), // look54
            fog_mid_d: f(self.fog_mid_d, o.fog_mid_d), fog_strength_mid: f(self.fog_strength_mid, o.fog_strength_mid), fog_color_mid: v(self.fog_color_mid, o.fog_color_mid), // sky84
            sun_angle: ang(self.sun_angle, o.sun_angle),
            light_angle: ang(self.light_angle, o.light_angle),
            sun_color: v(self.sun_color, o.sun_color),
            sun_glow: v(self.sun_glow, o.sun_glow),
            sun_glow_strength: f(self.sun_glow_strength, o.sun_glow_strength),
            sun_glow_power: f(self.sun_glow_power, o.sun_glow_power),
            cloud: v(self.cloud, o.cloud),
            cloud_sun: v(self.cloud_sun, o.cloud_sun),
            cloud_new: v(self.cloud_new, o.cloud_new),
            cloud2: v(self.cloud2, o.cloud2),
            cloud_new2: v(self.cloud_new2, o.cloud_new2),
            stars: f(self.stars, o.stars),
            sr1: self.sr1, // sr1look64
            tree_ambient: v(self.tree_ambient, o.tree_ambient), // sr1look64
            shadow_hardness: f(self.shadow_hardness, o.shadow_hardness), // world86e
            char_light: v(self.char_light, o.char_light), char_mid: v(self.char_mid, o.char_mid), char_dark: v(self.char_dark, o.char_dark), // light118
        }
    }

    /// Direction on the sun's arc for an arc angle in degrees (0 = east
    /// horizon, 90 = overhead, 180 = west horizon), tilted towards +Z.
    pub fn arc_dir(angle_deg: f32) -> Vec3 {
        let a = angle_deg.to_radians();
        let tilt = 25f32.to_radians();
        let d = Vec3::new(a.cos(), a.sin() * tilt.cos(), a.sin() * tilt.sin());
        d.normalize_or(Vec3::Y)
    }

    /// Direction towards the visible sun (may be below the horizon at night).
    pub fn sun_dir(&self) -> Vec3 {
        Self::arc_dir(self.sun_angle)
    }

    /// Direction towards the directional light (sun by day, moon by night),
    /// never lower than 12 degrees above the horizon.
    pub fn light_dir(&self) -> Vec3 {
        let mut a = self.light_angle.rem_euclid(360.0);
        if a > 180.0 {
            a -= 180.0;
        }
        let a = a.clamp(12.0, 168.0);
        Self::arc_dir(a)
    }

    /// Direction towards the fill light (heading around Y, elevation above horizon).
    pub fn fill_dir(&self) -> Vec3 {
        let h = self.fill_heading.to_radians();
        let e = self.fill_elevation.to_radians();
        Vec3::new(h.sin() * e.cos(), e.sin(), -h.cos() * e.cos()).normalize_or(Vec3::Y)
    }
}

/// The parsed table: keyframes sorted by hour.
#[derive(Clone, Debug)]
pub struct TimeOfDay {
    pub keys: Vec<TodKey>,
}

impl Default for TimeOfDay {
    fn default() -> Self {
        Self { keys: vec![TodKey::default()] }
    }
}

impl TimeOfDay {
    /// Parse `time_of_day.xtbl`. Segments without a `<Time>` are skipped.
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let (root, _) = parse_bytes(bytes).map_err(|e| format!("time_of_day.xtbl: {e}"))?;
        let table = root.child("Table").ok_or("time_of_day.xtbl: no <Table>")?;
        let mut keys: Vec<TodKey> = table.children_named("Time_Segment").filter_map(TodKey::from_element).collect();
        if keys.is_empty() {
            return Err("time_of_day.xtbl: no time segments".into());
        }
        keys.sort_by(|a, b| a.hour.total_cmp(&b.hour));
        // Segments at the same minute (e.g. 2000/2001 differ by 1 min) are kept;
        // exact duplicates would divide by zero below.
        keys.dedup_by(|a, b| a.hour == b.hour);
        Ok(Self { keys })
    }

    /// Interpolated state at `hour` (wraps around midnight).
    pub fn sample(&self, hour: f32) -> TodKey {
        let h = hour.rem_euclid(24.0);
        let n = self.keys.len();
        if n == 1 {
            return TodKey { hour: h, ..self.keys[0] };
        }
        // Next key at or after h (wrapping), previous one before it.
        let next = self.keys.iter().position(|k| k.hour > h).unwrap_or(0);
        let prev = (next + n - 1) % n;
        let (a, b) = (&self.keys[prev], &self.keys[next]);
        let span = (b.hour - a.hour).rem_euclid(24.0).max(1e-3);
        let t = ((h - a.hour).rem_euclid(24.0) / span).clamp(0.0, 1.0);
        let mut k = a.lerp(b, t);
        k.hour = h;
        k
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = "<root><Table>\
        <Time_Segment><Name>A</Name><Parameters><Colors><Haze_Color><R>0</R><G>0</G><B>0</B></Haze_Color></Colors></Parameters><Time>600</Time></Time_Segment>\
        <Time_Segment><Name>B</Name><Parameters><Colors><Haze_Color><R>255</R><G>255</G><B>255</B></Haze_Color></Colors></Parameters><Time>1800</Time></Time_Segment>\
        </Table></root>";

    #[test]
    fn parse_and_wrap() {
        let t = TimeOfDay::parse(XML.as_bytes()).unwrap();
        assert_eq!(t.keys.len(), 2);
        assert!((t.sample(12.0).haze.x - 0.5).abs() < 1e-4);
        assert!((t.sample(0.0).haze.x - 0.5).abs() < 1e-4);
        assert!((t.sample(6.0).haze.x).abs() < 1e-4);
        assert!(t.sample(18.0).haze.x > 0.999);
    }

    #[test]
    fn parses_retail_cloud_and_blend_fields() {
        let xml = "<root><Table><Time_Segment><Parameters>\
            <Colors><Skybox_Colors><Sky_Noise_1>0.25</Sky_Noise_1></Skybox_Colors>\
            <Skybox_Colors_Blend><Pos2_2><R>114</R><G>102</G><B>132</B></Pos2_2><Sky_Noise_2>0.4</Sky_Noise_2></Skybox_Colors_Blend></Colors>\
            <Clouds><Cloud_Color_New><R>241</R><G>167</G><B>141</B></Cloud_Color_New><Cloud_Color_2><R>121</R><G>0</G><B>61</B></Cloud_Color_2></Clouds>\
            </Parameters><Time>2000</Time></Time_Segment></Table></root>";
        let k = TimeOfDay::parse(xml.as_bytes()).unwrap().keys[0];
        assert!((k.sky_noise[0] - 0.25).abs() < 1e-6);
        assert!((k.sky_noise[1] - 0.4).abs() < 1e-6);
        assert!((k.sky_blend[1].x - 114.0 / 255.0).abs() < 1e-6);
        assert!((k.cloud_new.y - 167.0 / 255.0).abs() < 1e-6);
        assert!((k.cloud2.z - 61.0 / 255.0).abs() < 1e-6);
    }

    #[test]
    fn retail_table() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
        let Ok(packs) = sr_formats::vpp::PackSet::open_dir(&dir) else { return };
        let Ok(bytes) = packs.read("time_of_day.xtbl") else { return };
        if let Ok(p) = std::env::var("RENDER14_TOD_DUMP") {
            let _ = std::fs::write(p, &bytes); // render14: raw table for inspection
        }
        let t = TimeOfDay::parse(&bytes).unwrap();
        println!("time_of_day.xtbl: {} keys", t.keys.len());
        assert!(t.keys.len() >= 10);
        let noon = t.sample(13.0);
        assert!(noon.light_dir().y > 0.5, "{:?}", noon.light_dir());
        assert!(noon.sky[3].z > noon.sky[3].x);
    }
}
