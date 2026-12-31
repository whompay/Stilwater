// SPDX-License-Identifier: Apache-2.0
//! mis178 NAT178: registers the natives of `nat178.rs` (child of `script.rs`: uses its private script state).
//! Addresses = the exe's native table; argument order read from the native bodies.

use super::super::nat178 as nat;
use super::{b_arg, k, n_arg, none, ret, s_arg, Command, St};
use glam::Vec3;
use mlua::{Lua, MultiValue, Value};
use sr_script::ScriptHost;
use std::cell::RefCell;
use std::rc::Rc;

/// Player-visible orders the exe applies (mission/mod.rs `apply`).
#[derive(Clone, Debug, PartialEq)]
pub enum Cmd178 {
    /// cash_add(amount) without a mission reward record (wr07).
    Cash(i64),
    /// set_attack_player_flag / set_attack_enemies_flag: the same bits as the .cts AttackPlayerOnSight / AttackEnemiesOnSight.
    OnSight { npc: String, player: Option<bool>, enemies: Option<bool> },
    /// flee(npc, from, cower): run away from that character.
    Flee { npc: String, from: Vec3 },
    /// inv_item_equip(item) on the player: draw a weapon he carries.
    Equip(String),
}

pub(super) fn install(host: &ScriptHost, st: &Rc<RefCell<St>>) -> mlua::Result<()> {
    nat::reset();
    if !nat::on() { return Ok(()); }
    let reg = |name: &'static str, f: Box<dyn Fn(&Lua, &mut St, &MultiValue) -> mlua::Result<MultiValue>>| {
        let st = st.clone();
        host.register(name, move |lua, a| {
            let mut s = st.borrow_mut();
            s.trace(name, &a);
            f(lua, &mut s, &a)
        })
    };
    // ---- scripted in-world shots
    reg("camera_look_through_do", Box::new(|_, s, a| {
        let name = s_arg(a, 0);
        match s.defs.nav(&name) {
            Some(n) => nat::look_through(&name, n.pos, n.look178(), n_arg(a, 1).unwrap_or(0.0) as f32),
            None => log::info!("nat178: script camera: no navpoint {name}"), // retail: a null navpoint is skipped
        }
        none()
    }))?;
    reg("camera_script_is_finished", Box::new(|_, _, _| ret(Value::Boolean(nat::camera_done()))))?;
    reg("camera_end_script_do", Box::new(|_, _, _| { nat::end_script(); none() }))?;
    reg("modal_begin", Box::new(|_, _, _| { nat::modal(true); none() }))?;
    reg("modal_end", Box::new(|_, _, _| { nat::modal(false); none() }))?;
    reg("scripted_cutscene_playing", Box::new(|_, _, a| { nat::playing(b_arg(a, 0)); none() }))?;
    reg("letterbox_fade_in_do", Box::new(|_, _, a| { nat::letterbox(true, b_arg(a, 0)); none() }))?;
    reg("letterbox_fade_out_do", Box::new(|_, _, a| { nat::letterbox(false, b_arg(a, 0)); none() }))?;
    // ---- hud bar: ug_lib's wrapper hud_bar_on(skin, label, seconds when full) hides the engine's own hud_bar_on
    reg("hud_bar_on_do", Box::new(|_, s, a| {
        let c = s.bar_cur35.min(1);
        let ty = s_arg(a, 0);
        let label = Some(s_arg(a, 1)).filter(|l| !l.is_empty()).unwrap_or_else(|| ty.clone());
        let b = &mut s.bars35[c];
        log::info!("nat178: hud bar {c} on: {ty} '{label}' range {}..{}", b.3, b.4);
        *b = (true, ty, label, b.3, if b.4 > b.3 { b.4 } else { 100.0 }, b.5);
        none()
    }))?;
    // ---- NPC flags
    reg("combat_disable", Box::new(|_, _, a| { nat::set_flags(&s_arg(a, 0), |f| f.combat_off = true); none() }))?;
    reg("combat_enable", Box::new(|_, _, a| { nat::set_flags(&s_arg(a, 0), |f| f.combat_off = false); none() }))?;
    reg("set_perfect_aim", Box::new(|_, _, a| { let on = b_arg(a, 1); nat::set_flags(&s_arg(a, 0), |f| f.perfect = on); none() }))?;
    reg("set_attack_player_flag", Box::new(|_, s, a| {
        s.commands.push(Command::Nat178(Cmd178::OnSight { npc: s_arg(a, 0), player: Some(b_arg(a, 1)), enemies: None }));
        none()
    }))?;
    reg("set_attack_enemies_flag", Box::new(|_, s, a| {
        s.commands.push(Command::Nat178(Cmd178::OnSight { npc: s_arg(a, 0), player: None, enemies: Some(b_arg(a, 1)) }));
        none()
    }))?;
    // forced_target_set(npc, target) (824CCC88: the target's handle at character + 3960)
    reg("forced_target_set", Box::new(|_, s, a| {
        s.commands.push(Command::Attack { actor: s_arg(a, 0), target: s_arg(a, 1) });
        none()
    }))?;
    reg("force_fire_do", Box::new(|_, s, a| {
        // 824CC758: a navpoint (or an object's); false when the shooter or the point is unknown
        let (who, at) = (s_arg(a, 0), s_arg(a, 1));
        let p = s.nav_pos(&at).map(|p| p.0).or_else(|| s.veh_where(&at));
        let ok = p.is_some() && !s.seats35.contains_key(&k(&who)) /* drive-by shots of seated NPCs: not modelled */ && s.actors.get(&k(&who)).is_some_and(|x| x.alive);
        if let Some(p) = p.filter(|_| ok) { nat::order_fire(&who, nat::FireAt::Pos(p)); }
        ret(Value::Boolean(ok))
    }))?;
    reg("force_fire_target_do", Box::new(|_, s, a| {
        let (who, at) = (s_arg(a, 0), s_arg(a, 1));
        let pl = at.eq_ignore_ascii_case("#PLAYER#");
        let ok = !s.seats35.contains_key(&k(&who)) && s.actors.get(&k(&who)).is_some_and(|x| x.alive) && (pl || s.char_where(&at).is_some() || s.veh_where(&at).is_some());
        if ok {
            let t = if pl { nat::FireAt::Player } else if s.actors.contains_key(&k(&at)) { nat::FireAt::Actor(at) } else { s.veh_where(&at).map_or(nat::FireAt::Player, nat::FireAt::Pos) };
            nat::order_fire(&who, t);
        }
        ret(Value::Boolean(ok))
    }))?;
    for n in ["force_fire_check_done", "force_fire_target_check_done"] {
        reg(n, Box::new(|_, s, a| {
            let who = s_arg(a, 0);
            let dead = s.actors.get(&k(&who)).is_none_or(|x| !x.alive);
            ret(Value::Boolean(nat::fire_done(&who) || dead))
        }))?;
    }
    reg("flee_do", Box::new(|_, s, a| {
        let npc = s_arg(a, 0);
        if let Some(from) = s.char_where(&s_arg(a, 1)) {
            nat::set_flags(&npc, |f| f.wander = None);
            s.commands.push(Command::Nat178(Cmd178::Flee { npc, from }));
        }
        none()
    }))?;
    reg("flee_to_navpoint_do", Box::new(|_, s, a| {
        let npc = s_arg(a, 0);
        if let Some((p, _)) = s.nav_pos(&s_arg(a, 1)) {
            nat::set_flags(&npc, |f| { f.combat_off = true; f.wander = None; });
            s.commands.push(Command::MoveTo { actor: npc, target: p, speed: 2.0, fire: false });
        }
        none()
    }))?;
    // wander_start_do(npc, nav or "LEASH", radius; < 0 = the .cts leash) (824E1570); no leash = the call does nothing
    reg("wander_start_do", Box::new(|_, s, a| {
        let npc = s_arg(a, 0);
        let nav = s_arg(a, 1);
        let r = n_arg(a, 2).unwrap_or(-1.0) as f32;
        let leash = s.defs.human(&npc).and_then(|h| h.leash);
        let r = if r < 0.0 { leash } else { Some(r) };
        let at = if nav.eq_ignore_ascii_case("LEASH") { leash.and_then(|_| s.defs.human(&npc).map(|h| h.start_nav.clone())).and_then(|n| s.nav_pos(&n)).map(|p| p.0) } else { s.nav_pos(&nav).map(|p| p.0) };
        if let (Some(r), Some(c)) = (r, at) { nat::set_flags(&npc, |f| f.wander = Some((c, r.max(1.0)))); }
        none()
    }))?;
    // ---- player, money, streets
    reg("inv_item_equip_do", Box::new(|_, s, a| {
        if s_arg(a, 1).eq_ignore_ascii_case("#PLAYER#") { s.commands.push(Command::Nat178(Cmd178::Equip(k(&s_arg(a, 0))))); }
        none()
    }))?;
    reg("cash_add_do", Box::new(|_, s, a| {
        let c = n_arg(a, 0).unwrap_or(0.0) as i64;
        if c != 0 { s.commands.push(Command::Nat178(Cmd178::Cash(c))); }
        none()
    }))?;
    reg("set_traffic_density", Box::new(|_, _, a| { nat::set_traffic(n_arg(a, 0).unwrap_or(1.0) as f32); none() }))?;
    // ug_lib: spawning_peds -> spawning_pedestrians -> _do, spawning_cars -> spawning_vehicles -> _do: the wrappers hid our natives
    reg("spawning_pedestrians_do", Box::new(|_, s, a| { s.commands.push(Command::Spawning { peds: Some(b_arg(a, 0)), cars: None }); none() }))?;
    reg("spawning_vehicles_do", Box::new(|_, s, a| { s.commands.push(Command::Spawning { peds: None, cars: Some(b_arg(a, 0)) }); none() }))?;
    Ok(())
}
