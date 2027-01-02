// SPDX-License-Identifier: Apache-2.0
//! los188 (STILWATER_LOS188, default ON, =0 = old): walls, cars and other solid things stop NPC bullets and hide the player.
//!
//! Old: every sight test accepted a wall up to 0.5-0.8 m in front of the player ("the ray ends near him"), so somebody
//! standing right behind a wall was seen; it always aimed at a standing chest, also at a crouching player; and the bullet itself was
//! never tested, so a "hit" went through anything that came in between, parked cars and crates included.
//! Now a gunman needs a free line to the chest or the head, and the bullet is traced before it does damage.
//! GUESSED: body heights; things within 2.5 m of the shooter do not stop his shot (people shooting over the car they stand behind).

use glam::Vec3;
use sr_physics::PhysicsWorld;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_LOS188").map_or(true, |v| v.trim() != "0"))
}

/// QA only (STILWATER_LOS188_QA=1): log every hit on the player with what lies in between.
pub(crate) fn qa() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_LOS188_QA").is_ok_and(|v| v.trim() == "1"))
}

/// Slack at the far end of a ray (m).
const END: f32 = 0.05;
/// Cars / crates this close to the shooter are his own cover (m).
const NEAR: f32 = 2.5;

type Ray<'a> = &'a dyn Fn(Vec3, Vec3, f32) -> Option<(f32, Vec3)>;

/// First thing between `from` and `to`: (point, normal). `walls` = static city, `all` = everything solid (None = walls only).
fn first(walls: Ray, all: Option<Ray>, from: Vec3, to: Vec3) -> Option<(Vec3, Vec3)> {
    let d = to - from;
    let l = d.length();
    if !l.is_finite() || l < 0.1 { return None; }
    let d = d / l;
    if let Some((t, n)) = walls(from, d, l) && t < l - END { return Some((from + d * t, n)); }
    let all = all?;
    let mut s = NEAR.min(l * 0.5);
    for _ in 0..3 {
        if s >= l - END { return None; }
        match all(from + d * s, d, l - s) {
            Some((t, _)) if t < 0.01 => s += 1.5, // started inside the thing he shoots over
            Some((t, n)) if s + t < l - END => return Some((from + d * (s + t), n)),
            _ => return None,
        }
    }
    None
}

fn trace(phys: &PhysicsWorld, from: Vec3, to: Vec3, walls_only: bool) -> Option<(Vec3, Vec3)> {
    let w = |o: Vec3, d: Vec3, m: f32| phys.raycast_static(o, d, m).map(|h| (h.distance, h.normal));
    let a = |o: Vec3, d: Vec3, m: f32| phys.raycast(o, d, m).map(|h| (h.distance, h.normal));
    first(&w, if walls_only { None } else { Some(&a) }, from, to)
}

/// Free line of fire.
pub(crate) fn clear(phys: &PhysicsWorld, from: Vec3, to: Vec3) -> bool { trace(phys, from, to, false).is_none() }

/// Heights above the feet a gunman can aim at, best first.
pub(crate) fn heights(crouched: bool) -> [f32; 2] { if crouched { [0.7, 1.05] } else { [1.3, 1.65] } }

/// What a gunman with his eyes at `eye` can hit of the player standing at `feet`: None = nothing, he is behind cover.
/// A player in a vehicle sits behind his own car body: only walls count then.
pub(crate) fn aim(phys: &PhysicsWorld, eye: Vec3, feet: Vec3, crouched: bool, in_car: bool) -> Option<Vec3> {
    heights(crouched).into_iter().map(|h| feet + Vec3::Y * h).find(|p| trace(phys, eye, *p, in_car).is_none())
}

/// The bullet from the muzzle `from` to `to`: where something solid stops it (point, normal). Traced from half a metre behind the
/// muzzle: a barrel pushed through a wall does not shoot out of the other side.
pub(crate) fn bullet(phys: &PhysicsWorld, from: Vec3, to: Vec3, in_car: bool) -> Option<(Vec3, Vec3)> {
    if !on() { return None; }
    trace(phys, from - (to - from).normalize_or_zero() * 0.5, to, in_car)
}

thread_local! { static CROUCH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
/// The player's stance this frame (for the crowd code, which only gets his feet).
pub(crate) fn set_crouched(v: bool) { CROUCH.with(|c| c.set(v)); }
pub(crate) fn crouched() -> bool { CROUCH.with(|c| c.get()) }

#[cfg(test)]
mod tests {
    use super::*;
    /// A wall at x = `at`, as high as `top`.
    fn wall(at: f32, top: f32) -> impl Fn(Vec3, Vec3, f32) -> Option<(f32, Vec3)> {
        move |o, d, m| {
            if d.x.abs() < 1e-6 { return None; }
            let t = (at - o.x) / d.x;
            (t >= 0.0 && t <= m && (o + d * t).y < top).then_some((t, -Vec3::X))
        }
    }
    fn none(_: Vec3, _: Vec3, _: f32) -> Option<(f32, Vec3)> { None }
    #[test]
    fn los188_wall_right_in_front_of_the_player_hides_him() {
        let (eye, chest) = (Vec3::Y * 1.4, Vec3::new(10.0, 1.3, 0.0));
        assert!(first(&wall(9.6, 9.0), None, eye, chest).is_some(), "0.4 m in front of him: was seen and hit before");
        assert!(first(&wall(10.5, 9.0), None, eye, chest).is_none(), "a wall behind him does not matter");
    }
    #[test]
    fn los188_cars_stop_bullets_but_not_the_shooters_own() {
        let (eye, chest) = (Vec3::Y * 1.4, Vec3::new(10.0, 1.3, 0.0));
        assert!(first(&none, Some(&wall(6.0, 1.45)), eye, chest).is_some());
        assert!(first(&none, Some(&wall(1.5, 1.45)), eye, chest).is_none());
        assert!(first(&none, None, eye, chest).is_none(), "player in a car: walls only");
    }
    #[test]
    fn los188_crouching_behind_a_low_wall() {
        let w = wall(9.5, 1.2);
        let sees = |c: bool| heights(c).into_iter().any(|h| first(&w, None, Vec3::Y * 1.4, Vec3::new(10.0, h, 0.0)).is_none());
        assert!(sees(false));
        assert!(!sees(true));
    }
}
