// SPDX-License-Identifier: Apache-2.0
//! homie188 (STILWATER_HOMIE188, default ON, =0 = old): the mission party gets shot at, goes down, can be revived, and fights back.
//!
//! Old: a hostile gunman only ever had the player as his target, so party members never lost a single hit point; they fired only with
//! an attacker within 12 m of the player, every 0.9-1.7 s at 15-45 %.
//! Retail (VERIFIED US_Strings HELP_TEXT_HOMIES): a follower who is taken out lies there for thirty seconds while his picture
//! fades and a timer runs; walk up to him and press the action button to revive him, else he dies (the script's on_death runs then).
//! GUESSED: who a gunman picks, all chances, distances and the slow recovery.

use super::*;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_HOMIE188").map_or(true, |v| v.trim() != "0"))
}

pub(crate) const REVIVE_SECONDS: f32 = 30.0;
pub(crate) const REVIVE_RANGE: f32 = 2.2;
/// A party member looks for attackers while this close to the player (old 12 m).
pub(crate) const FIGHT_R: f32 = 25.0;
/// Share of a bullet's damage a party member takes.
pub(crate) const TAKE: f32 = 0.6;
/// Recovery: seconds without a hit, hit points per second.
const CALM: f32 = 6.0;
const HEAL: f32 = 12.0;

/// Per actor.
#[derive(Clone, Debug, Default)]
pub struct Mind {
    /// Lying, seconds left to revive him.
    pub down: Option<f32>,
    /// Hit this frame (his 'damage received' line).
    pub hurt: bool,
    calm: f32,
    /// A hostile gunman's pick: a party member instead of the player, until `mark_t` runs out.
    mark: Option<u64>,
    mark_t: f32,
}

/// Party member's hit chance at `d` metres and seconds to his next shot.
pub(crate) fn chance(d: f32) -> f32 { if on() { (0.62 - d * 0.012).clamp(0.22, 0.58) } else { crate::mission::gunai123::ally_hit_chance124(d) } }
pub(crate) fn gap(r: f32) -> f32 { if on() { 0.5 + 0.4 * r } else { 0.9 + 0.8 * r } }
pub(crate) fn range() -> f32 { if on() { 36.0 } else { crate::mission::gunai123::ALLY_RANGE124 } }
/// A hostile gunman's hit chance on a party member.
pub(crate) fn chance_on_party(d: f32) -> f32 { (0.38 - d * 0.009).clamp(0.1, 0.3) }

/// Does a gunman go for the party member (`dc` m away) instead of the player (`dp` m)? `sees_player` = free line to the player.
fn picks_party(dc: f32, dp: f32, sees_player: bool, roll: f32) -> bool {
    if !sees_player { return true; }
    roll < if dc < dp * 0.6 { 0.65 } else if dc < dp * 1.4 { 0.4 } else { 0.15 }
}

impl Mind {
    /// The gunman's target for this frame among `party` (visible ones only are picked), None = the player.
    pub(crate) fn target(&mut self, party: &[(u64, Vec3)], pos: Vec3, dp: f32, sees_player: impl Fn() -> bool, clear: impl Fn(Vec3) -> bool, roll: f32, dt: f32) -> Option<(u64, Vec3)> {
        self.mark_t -= dt;
        if self.mark_t <= 0.0 {
            self.mark_t = 2.0 + 2.0 * (roll * 13.0).fract();
            self.mark = party.iter().map(|(id, p)| ((*p - pos).length(), *id, *p)).filter(|c| c.0 < range()).min_by(|a, b| a.0.total_cmp(&b.0))
                .filter(|c| clear(c.2) && picks_party(c.0, dp, sees_player(), roll)).map(|c| c.1);
        }
        let m = self.mark?;
        let t = party.iter().find(|c| c.0 == m).copied();
        if t.is_none() { self.mark = None; self.mark_t = 0.0; } // he is down / in a car: next frame the next pick
        t
    }
}

impl Actors {
    /// Party members a hostile gunman can shoot at now.
    pub(super) fn party188(&self) -> Vec<(u64, Vec3)> {
        if !on() { return Vec::new(); }
        self.list.iter().filter(|a| a.alive && a.follow && !a.in_car && a.h188.down.is_none() && !self.invuln125.contains(&a.id) && !self.civ154.contains(&a.id)).map(|a| (a.id, a.pos)).collect()
    }

    /// A party member lost his last hit point: down for 30 s instead of dead. False = not one of them, he dies as before.
    pub(crate) fn knock188(&mut self, id: u64, from: Vec3) -> bool {
        if !on() { return false; }
        let Some(a) = self.list.iter_mut().find(|a| a.id == id && a.alive && a.follow && !a.in_car) else { return false };
        if a.h188.down.is_some() { return true; }
        a.h188.down = Some(REVIVE_SECONDS);
        a.goal = None;
        a.act = None;
        a.combo = None;
        a.speed = 0.0;
        a.g123.engaged = false;
        let d = (a.pos - from).with_y(0.0).normalize_or(Vec3::Z);
        log::info!("homie188: {} is down, {REVIVE_SECONDS:.0} s to revive him", a.name);
        if carhit139_on() && crate::mission::gunai123::deathrag123_on() && let Ok(mut q) = KRAG139.lock() {
            q.retain(|e| e.0 != id);
            q.push((id, d * 2.0 + Vec3::Y * 0.4));
        }
        self.fall126.insert(id, 0.0); // fall clip when no ragdoll is free
        true
    }

    /// The action button next to a downed party member.
    pub(crate) fn revive188(&mut self, me: Vec3, combat: &mut crate::combat::Combat) -> bool {
        let Some(a) = self.list.iter_mut().filter(|a| a.alive && a.h188.down.is_some() && near(a.pos, me, REVIVE_RANGE)).min_by(|a, b| (a.pos - me).length().total_cmp(&(b.pos - me).length())) else { return false };
        a.h188 = Mind::default();
        a.kd114 = a.kd114.min(0.05); // the get-up clip starts now
        combat.npc_heal188(a.id, f32::INFINITY);
        log::info!("homie188: {} revived", a.name);
        true
    }
    pub(crate) fn can_revive188(&self, me: Vec3) -> bool {
        self.list.iter().any(|a| a.alive && a.h188.down.is_some() && near(a.pos, me, REVIVE_RANGE))
    }
    pub(crate) fn down188(&self, id: u64) -> Option<f32> { self.list.iter().find(|a| a.id == id).and_then(|a| a.h188.down) }

    /// Once per frame: the revive window and the slow recovery.
    pub(super) fn tick188(&mut self, dt: f32, combat: &mut crate::combat::Combat) {
        if !on() { return; }
        let dt = dt.clamp(0.0, 0.1);
        let mut dead = Vec::new();
        for a in self.list.iter_mut().filter(|a| a.alive && a.follow) {
            a.h188.calm += dt;
            if let Some(t) = &mut a.h188.down {
                if !self.hold { *t -= dt; } // not during a cutscene / fade
                if *t <= 0.0 { dead.push(a.id); }
            } else if a.h188.calm > CALM { combat.npc_heal188(a.id, HEAL * dt); }
        }
        for id in dead {
            let Some(a) = self.list.iter_mut().find(|a| a.id == id) else { continue };
            a.alive = false; // the script's on_death runs with the next report_actor
            a.h188.down = None;
            a.dead_t = 10.0; // he lies there already: no death clip, no second ragdoll
            if let (Some(g), Some(c)) = (&a.kd_clip114, self.chars.get(&key(&a.preset))) { a.rag123.global = g.sample(&c.ch.rig, 0.0); }
            a.kd114 = 0.0;
            a.kd_pending114 = false;
            a.getup114 = false;
            log::info!("homie188: {} died, nobody revived him", a.name);
        }
    }

    /// A bullet of an NPC hit party member `id`.
    pub(super) fn hurt188(&mut self, id: u64) {
        if let Some(a) = self.list.iter_mut().find(|a| a.id == id) { a.h188.hurt = true; a.h188.calm = 0.0; }
    }
}

fn near(a: Vec3, b: Vec3, r: f32) -> bool { (a - b).with_y(0.0).length() < r && (a.y - b.y).abs() < 1.5 }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn homie188_gunmen_split_between_player_and_party() {
        let party = [(7u64, Vec3::new(8.0, 0.0, 0.0))];
        let n = |sees: bool, clear: bool| (0..1000).filter(|i| Mind::default().target(&party, Vec3::ZERO, 10.0, || sees, |_| clear, *i as f32 / 1000.0, 0.016).is_some()).count();
        assert_eq!(n(true, false), 0, "never through a wall");
        assert_eq!(n(false, true), 1000, "the player is hidden: the party member is the only target");
        assert!((300..500).contains(&n(true, true)));
    }
    #[test]
    fn homie188_lost_target_is_dropped() {
        let mut m = Mind::default();
        let party = [(7u64, Vec3::new(3.0, 0.0, 0.0))];
        assert!(m.target(&party, Vec3::ZERO, 10.0, || false, |_| true, 0.5, 0.016).is_some());
        assert!(m.target(&[], Vec3::ZERO, 10.0, || false, |_| true, 0.5, 0.016).is_none());
        assert!(m.mark.is_none());
    }
    #[test]
    fn homie188_allies_shoot_better_than_before() {
        for d in [3.0, 10.0, 20.0, 28.0] { assert!((0.62 - d * 0.012f32).clamp(0.22, 0.58) > crate::mission::gunai123::ally_hit_chance124(d)); }
    }
}
