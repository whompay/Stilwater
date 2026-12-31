// SPDX-License-Identifier: Apache-2.0
//! Checked state snapshots for save/debug hand-off.

use super::police::{CopUnit, PoliceDirector, UnitMode};
use super::rules::ResourceTier;
use glam::Vec3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotError {
    Short,
    Magic,
    Version(u16),
    Count(usize),
    InvalidFloat,
    InvalidEnum(u8),
    Trailing(usize),
    InvalidState,
}

struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], SnapshotError> {
        let end = self.offset.checked_add(n).ok_or(SnapshotError::Short)?;
        if end > self.bytes.len() {
            return Err(SnapshotError::Short);
        }
        let b = &self.bytes[self.offset..end];
        self.offset = end;
        Ok(b)
    }
    fn u8(&mut self) -> Result<u8, SnapshotError> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, SnapshotError> {
        let b = self.take(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Result<u32, SnapshotError> {
        let b = self.take(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn f32(&mut self) -> Result<f32, SnapshotError> {
        Ok(f32::from_bits(self.u32()?))
    }
    fn vec3(&mut self) -> Result<Vec3, SnapshotError> {
        Ok(Vec3::new(self.f32()?, self.f32()?, self.f32()?))
    }
}

fn put_u16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_be_bytes());
}
fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_be_bytes());
}
fn put_f32(out: &mut Vec<u8>, v: f32) {
    put_u32(out, v.to_bits());
}
fn put_vec3(out: &mut Vec<u8>, v: Vec3) {
    put_f32(out, v.x);
    put_f32(out, v.y);
    put_f32(out, v.z);
}

pub fn encode_director(director: &PoliceDirector) -> Vec<u8> {
    let mut out = Vec::with_capacity(32 + director.units.len() * 64);
    out.extend_from_slice(b"PST2");
    put_u16(&mut out, 1);
    put_u16(&mut out, director.level as u16);
    put_f32(&mut out, director.points);
    put_f32(&mut out, director.next_ordinary);
    put_f32(&mut out, director.next_roadblock);
    put_f32(&mut out, director.next_helicopter);
    put_f32(&mut out, director.last_positive_event);
    put_vec3(&mut out, director.respawn_position);
    put_u16(&mut out, director.units.len().min(u16::MAX as usize) as u16);
    for u in director.units.iter().take(u16::MAX as usize) {
        out.extend_from_slice(&u.id.to_be_bytes());
        out.push(match u.tier {
            ResourceTier::Officer => 0,
            ResourceTier::Fbi => 1,
            ResourceTier::Swat => 2,
            ResourceTier::Helicopter => 3,
        });
        out.push(match u.mode {
            UnitMode::Spawning => 0,
            UnitMode::FootPursuit => 1,
            UnitMode::VehiclePursuit => 2,
            UnitMode::Searching => 3,
            UnitMode::Arresting => 4,
            UnitMode::Dead => 5,
            UnitMode::Leaving => 6,
        });
        put_vec3(&mut out, u.position);
        put_vec3(&mut out, u.velocity);
        put_vec3(&mut out, u.last_known_player);
        put_f32(&mut out, u.last_seen);
        put_f32(&mut out, u.search_started);
        put_f32(&mut out, u.arrest_elapsed);
        put_f32(&mut out, u.fire_cooldown);
        put_f32(&mut out, u.health);
    }
    out
}

pub fn decode_director(
    bytes: &[u8],
    policy: super::police::PursuitPolicy,
) -> Result<PoliceDirector, SnapshotError> {
    let mut r = Reader { bytes, offset: 0 };
    if r.take(4)? != b"PST2" {
        return Err(SnapshotError::Magic);
    }
    let version = r.u16()?;
    if version != 1 {
        return Err(SnapshotError::Version(version));
    }
    let level = r.u16()? as u8;
    let points = r.f32()?;
    let next_ordinary = r.f32()?;
    let next_roadblock = r.f32()?;
    let next_helicopter = r.f32()?;
    let last_positive_event = r.f32()?;
    let respawn_position = r.vec3()?;
    let count = usize::from(r.u16()?);
    if count > 128 {
        return Err(SnapshotError::Count(count));
    }
    // s8-police: infinity is the encoded disabled value for future waves and
    // the initial "no positive event" timestamp; NaN remains invalid.
    if points.is_nan()
        || next_ordinary.is_nan()
        || next_roadblock.is_nan()
        || next_helicopter.is_nan()
        || last_positive_event.is_nan()
        || !respawn_position.is_finite()
    {
        return Err(SnapshotError::InvalidFloat);
    }
    let mut d = PoliceDirector::new(policy);
    d.level = level.min(5);
    d.points = points.max(0.0);
    d.next_ordinary = next_ordinary;
    d.next_roadblock = next_roadblock;
    d.next_helicopter = next_helicopter;
    d.last_positive_event = last_positive_event;
    d.respawn_position = respawn_position;
    for _ in 0..count {
        let id = r.u32()?;
        let tier = match r.u8()? {
            0 => ResourceTier::Officer,
            1 => ResourceTier::Fbi,
            2 => ResourceTier::Swat,
            3 => ResourceTier::Helicopter,
            n => return Err(SnapshotError::InvalidEnum(n)),
        };
        let mode = match r.u8()? {
            0 => UnitMode::Spawning,
            1 => UnitMode::FootPursuit,
            2 => UnitMode::VehiclePursuit,
            3 => UnitMode::Searching,
            4 => UnitMode::Arresting,
            5 => UnitMode::Dead,
            6 => UnitMode::Leaving,
            n => return Err(SnapshotError::InvalidEnum(n)),
        };
        let position = r.vec3()?;
        let velocity = r.vec3()?;
        let last_known_player = r.vec3()?;
        let last_seen = r.f32()?;
        let search_started = r.f32()?;
        let arrest_elapsed = r.f32()?;
        let fire_cooldown = r.f32()?;
        let health = r.f32()?;
        if !position.is_finite()
            || !velocity.is_finite()
            || !last_known_player.is_finite()
            || ![
                last_seen,
                search_started,
                arrest_elapsed,
                fire_cooldown,
                health,
            ]
            .iter()
            .all(|x| x.is_finite())
        {
            return Err(SnapshotError::InvalidFloat);
        }
        if id == 0 || health < 0.0 {
            return Err(SnapshotError::InvalidState);
        }
        d.units.push(CopUnit {
            id,
            tier,
            mode,
            position,
            velocity,
            weapon: super::rules::WeaponKind::Glock,
            character: "LW_X_M_Officer_01",
            vehicle: None,
            last_known_player,
            last_seen,
            search_started,
            arrest_elapsed,
            fire_cooldown,
            health,
        });
        d.next_id = d.next_id.max(id.wrapping_add(1));
    }
    if r.offset != bytes.len() {
        return Err(SnapshotError::Trailing(bytes.len() - r.offset));
    }
    Ok(d)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snapshot_roundtrip_empty() {
        let d = PoliceDirector::default();
        let b = encode_director(&d);
        let x = decode_director(&b, d.policy).unwrap();
        assert_eq!(x.level, d.level);
        assert_eq!(x.points, d.points);
    }
    #[test]
    fn snapshot_rejects_truncated() {
        let d = PoliceDirector::default();
        let b = encode_director(&d);
        assert!(decode_director(&b[..b.len() - 1], d.policy).is_err());
    }
    #[test]
    fn snapshot_rejects_bad_magic() {
        let mut b = encode_director(&PoliceDirector::default());
        b[0] = b'X';
        // coord9: PoliceDirector has no Debug/PartialEq -> match instead of assert_eq.
        assert!(matches!(
            decode_director(&b, super::super::police::PursuitPolicy::default()),
            Err(SnapshotError::Magic)
        ));
    }
}
