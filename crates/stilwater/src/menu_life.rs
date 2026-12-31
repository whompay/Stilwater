// SPDX-License-Identifier: Apache-2.0
//! Ambient life used by the retail-style frontend backdrop.
//!
//! Pedestrians continue to use the population-table path in `peds.rs`; this
//! module only supplies the menu-specific update hook and a moving car phase.
//! The car model is borrowed from `entities.rs`, so no second asset loader is
//! needed and the menu remains safe when assets are still arriving.

use crate::entities::Entities;
use crate::peds::Peds;
use crate::player::Player;
use crate::world::World;
use glam::{Mat4, Vec3};
use sr_render::{EntityInstance, FlyCamera, Renderer};

/// Retail backdrop life is deliberately sparse so the menu remains readable.
/// The exact count/route is not present in the shipped frontend scripts.
pub(crate) const CAR_PERIOD: f32 = 12.0;

pub(crate) struct MenuLife {
    elapsed: f32,
}

impl MenuLife {
    pub(crate) fn new() -> Self {
        Self { elapsed: 0.0 }
    }

    /// Keep the ordinary population-table pedestrian simulation alive while
    /// the frontend owns the camera and player controls.
    pub(crate) fn update_peds(
        &mut self,
        dt: f32,
        player: &Player,
        camera: &FlyCamera,
        world: &World,
        peds: &mut Peds,
        renderer: &mut Renderer,
    ) {
        self.elapsed = (self.elapsed + dt.max(0.0)).rem_euclid(CAR_PERIOD);
        peds.update(dt, player, camera, world, renderer);
    }

    /// A deterministic screen-space crossing route in the menu street. Its
    /// placement is a fit to the supplied retail reference, not an extracted
    /// frontend transform; the model itself is verified game data.
    pub(crate) fn car_transform(&self) -> Mat4 {
        let t = self.elapsed / CAR_PERIOD;
        let x = -22.0 + 44.0 * t;
        Mat4::from_rotation_translation(
            glam::Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
            Vec3::new(728.0 + x, -2.9, 26.0),
        )
    }

    pub(crate) fn car_instances<'a>(
        &self,
        entities: &'a Entities,
        menu: bool,
    ) -> Vec<EntityInstance<'a>> {
        if !menu {
            return Vec::new();
        }
        entities.menu_car_instances(self.car_transform())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn car_route_is_finite_and_loops() {
        let mut life = MenuLife::new();
        let a = life.car_transform();
        life.elapsed = CAR_PERIOD;
        let b = life.car_transform();
        assert!(a.to_cols_array().iter().all(|v| v.is_finite()));
        assert!((a.w_axis.y - b.w_axis.y).abs() < 1.0e-5);
    }
}
