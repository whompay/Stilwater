// SPDX-License-Identifier: Apache-2.0
//! mover185: the "mesh movers" of a chunk (retail Lua `mesh_mover_play_action` ...): static objects moved by key-framed actions.
//!
//! VERIFIED (parsed on every stock chunk, 299 movers): the tail section `nav908`, counts in the header (u32 BE): 908 movers (28 B),
//! 912 actions (24 B), 916 items (28 B), 920 key times (u32, 4800 ticks/s), 924 positions (3 f32), 928 rotations (4 i16 / 16383),
//! 932 string bytes; the pools follow in that order.
//! - mover: +0 name offset, +4 uid (the `.cts` $Object UID), +8 door table index (u16, ffff = none), +10 flags (4 = looping),
//!   +12 current action, +14 action count, +16 item count, +20 action byte offset, +24 item byte offset
//! - action: name offset, name hash, start tick, -1, end tick, loop
//! - item: +0 position keys (u16), +2 rotation keys (u16), +4 flags, +8 position times, +12 rotation times, +16 positions,
//!   +20 rotations, +24 static object (byte offset / 80)
//! - pose (checked on the sectional factory door: neighbouring panels stay within 8 cm): rotation about the object's own axes
//!   (conjugate quaternion), position offset along the world axes, both relative to the placed instance.
//!
//! Only the movers in [`SPECS`] are taken out of the static world (drawn and collided as entities by stilwater mission/mover185.rs).
//! `STILWATER_MOVER185`: `0` = none (old: baked into the chunk, never move), `all` = every listed one, unset / other = the ones
//! that were looked at in game (`on`).

use crate::layout::Layout;
use crate::tail;
use sr_formats::bytes::{ParseError, Reader, Result, cstr_at};
use std::collections::HashSet;

const TICKS: f32 = 4800.0;

/// A mover the engine plays.
#[derive(Debug)]
pub struct Spec {
    /// chunk file stem, lower case
    pub chunk: &'static str,
    /// mover name inside the chunk
    pub mover: &'static str,
    /// script names (`.cts` $Mover) that resolve to it
    pub names: &'static [&'static str],
    /// looked at in game = on by default
    pub on: bool,
}

pub const SPECS: &[Spec] = &[
    Spec { chunk: "sr_chunk03", mover: "LotGateMover", names: &["sr_city_lotgatemover0"], on: true },
    Spec { chunk: "sr_chunk02", mover: "MeshMover01", names: &["lc08_garage_door", "lc04_start_door", "vk02_garage_door"], on: true },
    Spec { chunk: "sr_chunk23", mover: "Train_Smash", names: &["sr_city_train1"], on: true },
    Spec { chunk: "sr_chunk24", mover: "LearMeshMover01", names: &["sr_city_lc10_learjet"], on: true },
    Spec { chunk: "sr_chunk18", mover: "Plastic_MeshMover01", names: &["lc04_door"], on: false },
    Spec { chunk: "sr_chunk34_vk09", mover: "MeshMPent02", names: &["vk09_elevator1", "vk09_elevator2"], on: false },
];

pub fn enabled(i: usize) -> bool {
    static MODE: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    let m = *MODE.get_or_init(|| match std::env::var("STILWATER_MOVER185").as_deref().map(str::trim) {
        Ok("0") => 0,
        Ok("all") => 2,
        _ => 1,
    });
    m == 2 || m == 1 && SPECS.get(i).is_some_and(|s| s.on)
}

/// Chunk stem of a file name / header name ("sr_chunk02.g_bbchunk_xbox2", "sr_chunk02.tga").
pub fn stem(name: &str) -> String {
    let n = name.rsplit(['/', '\\']).next().unwrap_or(name);
    n.split('.').next().unwrap_or(n).to_ascii_lowercase()
}

#[derive(Clone, Debug)]
pub struct Action {
    pub name: String,
    /// seconds
    pub start: f32,
    pub end: f32,
}

#[derive(Clone, Debug)]
pub struct Item {
    /// index into the static records / `Chunk::objects`
    pub object: usize,
    pub name: String,
    pub instance: Option<usize>,
    /// (seconds, offset in ENGINE world axes)
    pub pos: Vec<(f32, [f32; 3])>,
    /// (seconds, xyzw rotation about the ENGINE mesh-local axes)
    pub rot: Vec<(f32, [f32; 4])>,
}

#[derive(Clone, Debug)]
pub struct Mover {
    pub name: String,
    pub uid: u32,
    pub actions: Vec<Action>,
    pub items: Vec<Item>,
}

pub fn parse(data: &[u8], l: &Layout) -> Result<Vec<Mover>> {
    let r = Reader::new(data);
    let u = |o: usize| r.peek_u32(o).map(|v| v as usize);
    let (sections, _) = tail::walk(data, l)?;
    let Some(s) = sections.iter().find(|s| s.name == "nav908") else { return Ok(Vec::new()) };
    let n: Vec<usize> = (0..7).map(|k| u(908 + 4 * k)).collect::<Result<_>>()?;
    let mut at = [0usize; 7];
    let mut p = s.start;
    for (k, size) in [28usize, 24, 28, 4, 12, 8, 1].into_iter().enumerate() {
        at[k] = p;
        p += size * n[k];
    }
    let [m0, a0, i0, t0, p0, q0, s0] = at;
    let bad = || ParseError::Invalid("mesh mover pool offset".into());
    let str_at = |o: usize| if o < n[6] { cstr_at(data, s0 + o) } else { Err(bad()) };
    let mut out = Vec::with_capacity(n[0]);
    for k in 0..n[0] {
        let m = m0 + 28 * k;
        let (na, ni) = (r.peek_u16(m + 14)? as usize, r.peek_u16(m + 16)? as usize);
        let (ao, io) = (u(m + 20)?, u(m + 24)?);
        if ao + 24 * na > 24 * n[1] || io + 28 * ni > 28 * n[2] {
            return Err(bad());
        }
        let actions = (0..na)
            .map(|j| {
                let a = a0 + ao + 24 * j;
                Ok(Action { name: str_at(u(a)?)?, start: u(a + 8)? as f32 / TICKS, end: u(a + 16)? as f32 / TICKS })
            })
            .collect::<Result<Vec<_>>>()?;
        let items = (0..ni)
            .map(|j| {
                let i = i0 + io + 28 * j;
                let (np, nr) = (r.peek_u16(i)? as usize, r.peek_u16(i + 2)? as usize);
                let (tp, tr, po, ro) = (u(i + 8)?, u(i + 12)?, u(i + 16)?, u(i + 20)?);
                if (np > 0 && (tp + 4 * np > 4 * n[3] || po + 12 * np > 12 * n[4])) || (nr > 0 && (tr + 4 * nr > 4 * n[3] || ro + 8 * nr > 8 * n[5])) {
                    return Err(bad());
                }
                let object = u(i + 24)? / 80;
                let rec = l.static_records.get(object).ok_or_else(bad)?;
                let inst = r.peek_i32(rec.at + 60)?;
                let pos = (0..np)
                    .map(|q| {
                        let v = p0 + po + 12 * q;
                        Ok((u(t0 + tp + 4 * q)? as f32 / TICKS, [-r.peek_f32(v)?, r.peek_f32(v + 4)?, r.peek_f32(v + 8)?]))
                    })
                    .collect::<Result<_>>()?;
                let rot = (0..nr)
                    .map(|q| {
                        let v = q0 + ro + 8 * q;
                        let c = |j: usize| r.peek_u16(v + 2 * j).map(|x| x as i16 as f32 / 16383.0);
                        Ok((u(t0 + tr + 4 * q)? as f32 / TICKS, [-c(0)?, c(1)?, c(2)?, c(3)?]))
                    })
                    .collect::<Result<_>>()?;
                Ok(Item { object, name: rec.name.clone(), instance: usize::try_from(inst).ok().filter(|i| *i < l.instance_count), pos, rot })
            })
            .collect::<Result<Vec<_>>>()?;
        out.push(Mover { name: str_at(u(m)?)?, uid: u(m + 4)? as u32, actions, items });
    }
    Ok(out)
}

/// The switched-on movers of this chunk with their [`SPECS`] index.
pub fn listed(data: &[u8], l: &Layout, name: &str) -> Vec<(usize, Mover)> {
    let stem = stem(name);
    let want: Vec<usize> = (0..SPECS.len()).filter(|&i| SPECS[i].chunk == stem && enabled(i)).collect();
    if want.is_empty() {
        return Vec::new();
    }
    let all = match parse(data, l) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("mover185: {name}: {e}");
            return Vec::new();
        }
    };
    want.into_iter().filter_map(|i| Some((i, all.iter().find(|m| m.name.eq_ignore_ascii_case(SPECS[i].mover))?.clone()))).collect()
}

/// Instances of this chunk that the engine moves itself (no static collider for them).
pub fn instances(data: &[u8], l: &Layout) -> HashSet<usize> {
    listed(data, l, &l.header_name).iter().flat_map(|(_, m)| m.items.iter().filter_map(|i| i.instance)).collect()
}

/// Key at time `t` (linear, clamped): index of the left key and the fraction to the next.
pub fn key_at<T>(keys: &[(f32, T)], t: f32) -> Option<(usize, f32)> {
    let last = keys.len().checked_sub(1)?;
    let i = keys.partition_point(|k| k.0 <= t);
    if i == 0 {
        return Some((0, 0.0));
    }
    if i > last {
        return Some((last, 0.0));
    }
    let (a, b) = (keys[i - 1].0, keys[i].0);
    Some((i - 1, if b > a { (t - a) / (b - a) } else { 0.0 }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mover185_keys() {
        let k = [(0.0, 0), (1.0, 1), (3.0, 2)];
        assert_eq!(key_at(&k, -1.0), Some((0, 0.0)));
        assert_eq!(key_at(&k, 2.0), Some((1, 0.5)));
        assert_eq!(key_at(&k, 9.0), Some((2, 0.0)));
        assert_eq!(key_at::<u8>(&[], 0.0), None);
        assert_eq!(stem("x/sr_chunk02.G_bbchunk"), "sr_chunk02");
    }
}
