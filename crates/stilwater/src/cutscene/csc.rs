// SPDX-License-Identifier: Apache-2.0
//! `.csc_xbox2` v4 camera tracks (big-endian, file-relative offsets).
//!
//! Layout (checked on lc01_scene01): u16 version (4), u16 shot count, u32 data
//! size; the descriptors follow the data region at `8 + data size`. Per shot,
//! 8 channels of (u32 count<<16, u32 values offset, u32 times offset):
//! 0 position (3 f32), 1 rotation (4 i16 / 16384, xyzw), 2 FOV (f32 radians),
//! 3..7 optional (DOF / film, unused here). Every shot but the last is followed
//! by two f32: the (start, end) of the NEXT shot; shot 0 starts at 0.
//! Key times are cutscene-global seconds (each channel usually starts with a
//! key at 0.0 that only holds the first value).
//! Values are local to the active slate, in game space.

use glam::{Quat, Vec3};

#[derive(Clone, Debug, Default)]
pub struct Channel<T> {
    pub times: Vec<f32>,
    pub values: Vec<T>,
}

#[derive(Clone, Debug, Default)]
pub struct Shot {
    pub start: f32,
    pub end: f32,
    pub pos: Channel<Vec3>,
    pub rot: Channel<Quat>,
    pub fov: Channel<f32>,
}

#[derive(Clone, Debug, Default)]
pub struct CameraTrack {
    pub shots: Vec<Shot>,
    pub duration: f32,
}

/// One camera sample, slate-local game space.
#[derive(Clone, Copy, Debug)]
pub struct CamSample {
    pub shot: usize,
    pub pos: Vec3,
    pub rot: Quat,
    pub fov: f32,
}

fn find(times: &[f32], t: f32) -> (usize, usize, f32) {
    let n = times.len();
    if n <= 1 || t <= times[0] {
        return (0, 0, 0.0);
    }
    for i in 1..n {
        if t <= times[i] {
            let span = (times[i] - times[i - 1]).max(1e-6);
            return (i - 1, i, ((t - times[i - 1]) / span).clamp(0.0, 1.0));
        }
    }
    (n - 1, n - 1, 0.0)
}

impl Channel<Vec3> {
    fn at(&self, t: f32) -> Option<Vec3> {
        let (a, b, u) = find(&self.times, t);
        Some(self.values.get(a)?.lerp(*self.values.get(b)?, u))
    }
}
impl Channel<Quat> {
    fn at(&self, t: f32) -> Option<Quat> {
        let (a, b, u) = find(&self.times, t);
        Some(self.values.get(a)?.slerp(*self.values.get(b)?, u).normalize())
    }
}
impl Channel<f32> {
    fn at(&self, t: f32) -> Option<f32> {
        let (a, b, u) = find(&self.times, t);
        let (x, y) = (*self.values.get(a)?, *self.values.get(b)?);
        Some(x + (y - x) * u)
    }
}

impl CameraTrack {
    pub fn shot_at(&self, t: f32) -> Option<usize> {
        if self.shots.is_empty() {
            return None;
        }
        Some(self.shots.iter().position(|s| t < s.end).unwrap_or(self.shots.len() - 1))
    }

    /// Sample at cutscene-global time `t`.
    pub fn sample(&self, t: f32) -> Option<CamSample> {
        let i = self.shot_at(t)?;
        let s = &self.shots[i];
        Some(CamSample { shot: i, pos: s.pos.at(t)?, rot: s.rot.at(t).unwrap_or(Quat::IDENTITY), fov: s.fov.at(t).unwrap_or(0.873) })
    }
}

/// cam118: default ON, STILWATER_CAM118=0 = old (only `<stem>.csc_xbox2`; lc08_scene02 then fails to load).
pub fn cam118_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CAM118").map_or(true, |v| v.trim() != "0"))
}

/// cam118: join camera files played one after another (cutscene.xtbl `<Cameras>` order). Each file's times start at 0;
/// file k is shifted by the summed durations of files 0..k (shot bounds and every key time), so its shots follow
/// the previous file's last shot and the shot index runs on (lc08_scene02: cam01 shots 1-10 + cam02 shots 1-8 =
/// Lua shot1..shot18, VERIFIED by the per-shot anim lengths; docs/agent_notes/cam118.md).
pub fn concat(tracks: Vec<CameraTrack>) -> CameraTrack {
    let mut out = CameraTrack::default();
    let mut off = 0.0f32;
    for tr in tracks {
        for mut s in tr.shots {
            s.start += off;
            s.end += off;
            for t in s.pos.times.iter_mut().chain(s.rot.times.iter_mut()).chain(s.fov.times.iter_mut()) {
                *t += off;
            }
            out.shots.push(s);
        }
        off += tr.duration;
    }
    out.duration = off;
    out
}

struct R<'a>(&'a [u8]);
impl R<'_> {
    fn u32(&self, at: usize) -> Result<u32, String> {
        self.0.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]])).ok_or_else(|| format!("truncated at {at:#x}"))
    }
    fn u16(&self, at: usize) -> Result<u16, String> {
        self.0.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]])).ok_or_else(|| format!("truncated at {at:#x}"))
    }
    fn f32(&self, at: usize) -> Result<f32, String> {
        let v = f32::from_bits(self.u32(at)?);
        if v.is_finite() { Ok(v) } else { Err(format!("non-finite f32 at {at:#x}")) }
    }
    fn i16(&self, at: usize) -> Result<i16, String> {
        Ok(self.u16(at)? as i16)
    }
    fn f32s(&self, at: usize, n: usize) -> Result<Vec<f32>, String> {
        (0..n).map(|i| self.f32(at + i * 4)).collect()
    }
}

/// Parse a v4 camera track.
pub fn parse(data: &[u8]) -> Result<CameraTrack, String> {
    let r = R(data);
    let version = r.u16(0)?;
    if version != 4 {
        return Err(format!("csc version {version}, expected 4"));
    }
    let n = r.u16(2)? as usize;
    if n == 0 || n > 512 {
        return Err(format!("csc: {n} shots"));
    }
    let mut cur = 8usize.checked_add(r.u32(4)? as usize).ok_or("csc: size overflow")?;
    let mut raw = Vec::with_capacity(n);
    let mut bounds = Vec::with_capacity(n);
    for s in 0..n {
        let mut ch = [(0usize, 0usize, 0usize); 8];
        for c in ch.iter_mut() {
            *c = ((r.u32(cur)? >> 16) as usize, r.u32(cur + 4)? as usize, r.u32(cur + 8)? as usize);
            if c.0 > 100_000 {
                return Err("csc: key count".into());
            }
            cur += 12;
        }
        if s + 1 < n {
            bounds.push((r.f32(cur)?, r.f32(cur + 4)?));
            cur += 8;
        }
        raw.push(ch);
    }
    let mut shots = Vec::with_capacity(n);
    for (i, ch) in raw.iter().enumerate() {
        let start = if i == 0 { 0.0 } else { bounds[i - 1].0 };
        let end = if i < bounds.len() { bounds[i].0 } else if i > 0 { bounds[i - 1].1 } else { 0.0 };
        let (pc, pv, pt) = ch[0];
        let (rc, rv, rt) = ch[1];
        let (fc, fv, ft) = ch[2];
        let pvals = r.f32s(pv, pc * 3)?;
        let pos = Channel { times: r.f32s(pt, pc)?, values: pvals.chunks_exact(3).map(|v| Vec3::new(v[0], v[1], v[2])).collect() };
        let mut rvals = Vec::with_capacity(rc);
        for k in 0..rc {
            let q = |j: usize| r.i16(rv + k * 8 + j * 2).map(|v| v as f32 / 16384.0);
            rvals.push(Quat::from_xyzw(q(0)?, q(1)?, q(2)?, q(3)?).normalize());
        }
        let rot = Channel { times: r.f32s(rt, rc)?, values: rvals };
        let fov = Channel { times: r.f32s(ft, fc)?, values: r.f32s(fv, fc)? };
        if pos.values.is_empty() {
            return Err(format!("csc: shot {i} has no position keys"));
        }
        shots.push(Shot { start, end: end.max(start), pos, rot, fov });
    }
    // scene13: shot bounds + key time ranges (are camera keys also authored with handles past the cut?)
    if std::env::var_os("STILWATER_CS_ANALYZE").is_some() {
        for (i, s) in shots.iter().enumerate() {
            let k = |t: &[f32]| (t.first().copied().unwrap_or(0.0), t.last().copied().unwrap_or(0.0));
            log::info!("scene13 csc shot {} [{:.3}..{:.3}] bounds {:?} pos keys {:?} rot keys {:?}", i + 1, s.start, s.end, bounds.get(i), k(&s.pos.times), k(&s.rot.times));
        }
    }
    let duration = shots.last().map_or(0.0, |s| s.end);
    Ok(CameraTrack { shots, duration })
}

#[cfg(test)]
mod tests {
    #[test]
    fn rejects_garbage() {
        assert!(super::parse(&[0, 4, 0, 1]).is_err());
        assert!(super::parse(&[]).is_err());
        assert!(super::parse(&[0, 3, 0, 1, 0, 0, 0, 0]).is_err());
    }
    #[test]
    fn real_lc01() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
        let packs = sr_formats::vpp::PackSet::open_dir(dir).unwrap();
        let t = super::parse(&packs.read("lc01_scene01.csc_xbox2").unwrap()).unwrap();
        assert_eq!(t.shots.len(), 8);
        assert!((t.duration - 45.833).abs() < 0.01, "{}", t.duration);
        assert!((t.shots[1].start - 6.2667).abs() < 0.01);
    }
}
