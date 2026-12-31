// SPDX-License-Identifier: Apache-2.0
//! Free-fly camera: yaw/pitch in degrees, right-handed Y-up.
//! Yaw 0 looks down -Z, yaw 90 looks down -X (counter-clockwise seen from above).

use crate::View;
use glam::Vec3;

#[derive(Clone, Copy, Debug)]
pub struct FlyCamera {
    pub pos: Vec3,
    pub yaw_deg: f32,
    pub pitch_deg: f32,
    /// Base speed in m/s.
    pub speed: f32,
    pub fov_y_deg: f32,
}

impl Default for FlyCamera {
    fn default() -> Self {
        Self { pos: Vec3::new(0.0, 10.0, 0.0), yaw_deg: 0.0, pitch_deg: -10.0, speed: 30.0, fov_y_deg: 65.0 }
    }
}

impl FlyCamera {
    pub fn forward(&self) -> Vec3 {
        let (y, p) = (self.yaw_deg.to_radians(), self.pitch_deg.to_radians());
        Vec3::new(-y.sin() * p.cos(), p.sin(), -y.cos() * p.cos())
    }

    pub fn right(&self) -> Vec3 {
        let y = self.yaw_deg.to_radians();
        Vec3::new(y.cos(), 0.0, -y.sin())
    }

    pub fn rotate(&mut self, dyaw: f32, dpitch: f32) {
        self.yaw_deg = (self.yaw_deg + dyaw).rem_euclid(360.0);
        self.pitch_deg = (self.pitch_deg + dpitch).clamp(-89.0, 89.0);
    }

    /// Move by local axes: x = right, y = world up, z = forward.
    pub fn translate_local(&mut self, d: Vec3) {
        self.pos += self.right() * d.x + Vec3::Y * d.y + self.forward() * d.z;
    }

    /// Turn to look at a point.
    pub fn look_at(&mut self, target: Vec3) {
        let d = (target - self.pos).normalize_or(Vec3::NEG_Z);
        self.pitch_deg = d.y.clamp(-1.0, 1.0).asin().to_degrees().clamp(-89.0, 89.0);
        self.yaw_deg = (-d.x).atan2(-d.z).to_degrees().rem_euclid(360.0);
    }

    pub fn view(&self, near: f32, far: f32) -> View {
        View { eye: self.pos, forward: self.forward(), fov_y_deg: self.fov_y_deg, near, far }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn look_at_roundtrip() {
        let mut c = FlyCamera::default();
        c.look_at(Vec3::new(-5.0, 10.0, 0.0));
        assert!((c.forward() - Vec3::NEG_X).length() < 1e-4);
        assert!((c.right() - Vec3::NEG_Z).length() < 1e-4);
    }
}
