// SPDX-License-Identifier: Apache-2.0
//! corpse188: retail bodies and the retail docks collision (SR1_PACKFILES); with STILWATER_CORPSE188=0 all three tests fail (old code).
use super::*;
use crate::player::Player;

fn setup() -> Option<(String, Player, GpuChar, FightClips, sr_anim::Anim)> {
    let dir = std::env::var("SR1_PACKFILES").ok()?;
    let assets = std::sync::Arc::new(crate::assets::Assets::open(Some(std::path::Path::new(&dir)), &[], false).ok()?);
    let ca = sr_character::Assets::from_packset(std::sync::Arc::new(sr_formats::vpp::PackSet::open_dir(&dir).ok()?));
    let c = crate::entities::bare_char188(crate::entities::load_char(&ca, "LC_X_M_Thug1-01").ok()?);
    let death = crate::combat::DEATH_CLIPS.iter().find_map(|n| ca.anim(n).ok())?;
    Some((dir, Player::new(assets), c, fight_clips(&ca), death))
}

/// World height of the head as drawn.
fn head(a: &Actor, c: &GpuChar) -> f32 {
    let t = if !a.alive && !a.rag123.global.is_empty() { a.rag123.model } else { Mat4::from_rotation_translation(Quat::from_rotation_y(a.yaw), a.pos) };
    let i = c.ch.rig.find("Head").unwrap();
    let b = c.ch.rig.bind_positions()[i];
    t.transform_point3(a.palette[i].transform_point3(Vec3::new(-b.x, b.y, b.z))).y
}

#[test]
fn killed_while_down_never_stands_up_again() {
    let Some((_, mut player, c, fight, death)) = setup() else { return };
    let (v, t) = ([[-50.0, 0.0, -50.0], [50.0, 0.0, -50.0], [50.0, 0.0, 50.0], [-50.0, 0.0, 50.0]], [[0, 2, 1], [0, 3, 2]]);
    player.physics_mut().add_static_mesh("g", &v, &t).unwrap();
    player.physics_mut().sync();
    let mut combat = crate::combat::Combat::new(None);
    let mut m = Actors::new(None);
    m.fight = fight;
    m.death = Some(death);
    m.chars.insert(key("LC_X_M_Thug1-01"), c);
    let mut bad = Vec::new();
    let dt = 1.0 / 60.0;
    // slots: how many other ragdolls are live when he dies (8 = none free)
    for (slots_used, ragdoll_knock) in [(0, true), (0, false), (8, true), (8, false)] {
        for kill_at in [0.15f32, 0.4, 1.0, 2.0, 2.6, 3.0, 3.4, 3.8] {
            let mut rd = crate::ragdoll::Ragdolls::default();
            m.list.clear();
            m.fall126.clear();
            m.spawn("lc1", "LC_X_M_Thug1-01", "g", Vec3::ZERO, 0.0, None, false);
            let id = m.list[0].id;
            for _ in 0..20 { m.update(dt, &player, false, &mut combat, None); m.rag123(&mut rd, player.physics_mut(), dt); }
            let stand = head(&m.list[0], &m.chars[&key("LC_X_M_Thug1-01")]);
            assert!(stand > 1.3, "stands first ({stand:.2})");
            crate::combat::WHIPKD125.lock().unwrap().push((id, Vec3::Z));
            let (mut t, mut dead, mut at_kill, mut top) = (0.0f32, false, 0.0f32, 0.0f32);
            while t < kill_at + 3.5 {
                if t >= kill_at && !dead {
                    at_kill = head(&m.list[0], &m.chars[&key("LC_X_M_Thug1-01")]);
                    if slots_used > 0 {
                        let (r, g) = (&m.chars[&key("LC_X_M_Thug1-01")].ch.rig, m.chars[&key("LC_X_M_Thug1-01")].ch.rig.bones.iter().map(|_| Mat4::IDENTITY).collect::<Vec<_>>());
                        for k in 0..slots_used { let _ = rd.extra_start(90_000 + k, r, player.physics_mut(), Mat4::from_translation(Vec3::new(10.0 + k as f32 * 3.0, 1.5, 0.0)), &g, Vec3::ZERO); }
                    }
                    dead = true;
                    m.on_hit(id, true, Vec3::new(0.0, 0.0, -3.0));
                }
                m.update(dt, &player, false, &mut combat, None);
                m.rag123(&mut rd, player.physics_mut(), dt);
                let ragdoll_dropped = !ragdoll_knock && !dead && m.list[0].rag123.live;
                if ragdoll_dropped { rd.extra_stop(id); }
                rd.step_test188(player.physics(), dt);
                if dead { top = top.max(head(&m.list[0], &m.chars[&key("LC_X_M_Thug1-01")])); }
                t += dt;
            }
            let end = head(&m.list[0], &m.chars[&key("LC_X_M_Thug1-01")]);
            println!("corpse188 kill at {kill_at:.2} s (slots used {slots_used}, ragdoll knock {ragdoll_knock}): head {at_kill:.2} m at the kill, highest after {top:.2}, end {end:.2}");
            if top > at_kill + 0.35 || end > 0.8 { bad.push((slots_used, ragdoll_knock, kill_at, at_kill, top, end)); }
        }
    }
    assert!(bad.is_empty(), "stood up again after death: {bad:.2?}");
}

/// Gunmen shot beside the real walls of the docks (tss02): nobody ends with a limb on the other side of a wall.
#[test]
fn corpses_by_the_docks_walls_end_outside() {
    let Some((dir, mut player, c, fight, _)) = setup() else { return };
    let assets = crate::assets::Assets::open(Some(std::path::Path::new(&dir)), &[], false).unwrap();
    let centre = Vec3::new(480.0, -3.4, 395.0);
    let mut names: Vec<String> = (1..30).flat_map(|i| ["", "b", "_lc1", "_vk1"].map(|s| format!("sr_chunk{i:02}{s}.bbchunk_xbox2"))).collect();
    let boxes: Vec<(String, Option<(Vec3, Vec3)>)> = names.drain(..).filter_map(|n| { let c = sr_chunk::parse(&assets.read(&n).ok()?).ok()?; let b = (Vec3::from(c.bounds_min), Vec3::from(c.bounds_max)); Some((n, Some(b))) })
        .filter(|(_, b)| b.is_some_and(|(a, b)| centre.x > a.x - 60.0 && centre.x < b.x + 60.0 && centre.z > a.z - 60.0 && centre.z < b.z + 60.0)).collect();
    let t0 = std::time::Instant::now();
    loop {
        player.plan_at(centre, boxes.iter().map(|(n, b)| (n.as_str(), *b)));
        let (l, p) = player.collision_stats();
        if (l > 0 && p == 0) || t0.elapsed().as_secs() > 120 { println!("corpse188 docks: {} chunks {l} loaded {p} pending", boxes.len()); break; }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let phys = player.physics_mut();
    phys.sync();
    let rig = &c.ch.rig;
    let mut seed = 7u64;
    let mut rnd = || { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; (seed >> 40) as f32 / (1u64 << 24) as f32 };
    let dt = 1.0 / 60.0;
    let (mut runs, mut bad, mut ever, mut high, mut torn) = (0, 0, 0, 0, 0);
    let (mut head_out, mut restless, mut neck_max) = (0, 0, 0.0f32);
    let mut tries = 0;
    while runs < 300 && tries < 200_000 {
        tries += 1;
        let p = centre + Vec3::new(rnd() * 120.0 - 60.0, 8.0, rnd() * 120.0 - 60.0);
        let Some(g) = phys.raycast_static(p, Vec3::NEG_Y, 20.0).filter(|h| h.normal.y > 0.9 && h.point.y > -6.0) else { continue };
        let t = rnd() * std::f32::consts::TAU;
        let d = Vec3::new(t.sin(), 0.0, t.cos());
        let Some(w) = phys.raycast_static(g.point + Vec3::Y, d, 1.1).filter(|h| h.normal.y.abs() < 0.3 && -h.normal.dot(d) > 0.5) else { continue };
        if phys.overlap_push130(g.point, 0.3, 1.8, 0.35, crate::props_dyn::ID_BASE).is_some_and(|x| x.1 > 0.04) { continue; }
        runs += 1;
        let an = match runs % 4 { 0 => fight.gun123.rd.as_ref(), 1 => fight.fall126.as_ref(), 2 => fight.gun123.cr.as_ref(), _ => fight.flinch_back.first() }.unwrap();
        let yaw = if runs % 2 == 0 { t } else { t + std::f32::consts::PI } + rnd() - 0.5;
        let global = an.sample(rig, rnd() * an.duration() * if runs % 4 == 1 { 0.6 } else { 1.0 });
        let model = Mat4::from_rotation_translation(Quat::from_rotation_y(yaw), g.point);
        let mut rd = crate::ragdoll::Ragdolls::default();
        let push = [2.5f32, 2.5, 4.0, 7.8][runs / 4 % 4];
        if !rd.extra_start(1, rig, phys, model, &global, d * push + Vec3::Y * 0.6) { continue; }
        let (mut any, mut last) = (false, (0, Vec::new()));
        let mut pel_late = Vec3::ZERO;
        for k in 0..240 {
            rd.step_test188(phys, dt);
            if let Some(x) = rd.walled188(phys, 1) { any |= x.0 > 0; last = x; }
            if k == 200 { pel_late = last.1.first().map_or(Vec3::ZERO, |x| x.0); }
        }
        let Some(pel) = last.1.first().map(|x| x.0) else { torn += 1; continue };
        let stretch = last.1.iter().map(|x| (x.0 - pel).length()).fold(0.0f32, f32::max);
        if stretch > 1.3 || !stretch.is_finite() { torn += 1; }
        ever += any as usize;
        // independent of the fix's own test: head seen from where he stood (1 m up), neck length, still moving after 3.3 s
        let eye = g.point + Vec3::Y;
        let hd = last.1[3].0;
        if phys.raycast_static(eye, hd - eye, (hd - eye).length()).is_some_and(|h| h.normal.y.abs() < 0.3) { head_out += 1; }
        neck_max = neck_max.max((hd - last.1[2].0).length());
        if (pel - pel_late).length() > 0.1 { restless += 1; }
        // pelvis beyond the wall he was shot against counts too
        let through = phys.raycast_static(g.point.with_y(pel.y.max(g.point.y + 0.3)), (pel - g.point).with_y(0.0), (pel - g.point).with_y(0.0).length()).is_some_and(|h| h.normal.y.abs() < 0.3);
        if last.0 > 0 || through { bad += 1; if bad <= 12 { println!("corpse188 bad #{runs}: {} limbs beyond a wall, pelvis through {through}, at {:.1?} wall {:.2} m push {push} pelvis {pel:.2?} head {:.2?}", last.0, g.point, w.distance, last.1[3].0); } }
        if last.1[3].0.y - g.point.y > 0.9 { high += 1; }
    }
    println!("corpse188 docks: {runs} deaths by a wall: {bad} end inside / beyond it, {ever} crossed it at some time, {high} with the head still above 0.9 m, {torn} torn; head hidden from where he stood {head_out}, longest neck {neck_max:.2} m, {restless} still moving after 3.3 s");
    assert!(runs >= 100, "found {runs} wall spots");
    assert!(bad == 0, "{bad} of {runs} bodies end in a wall");
    assert!(torn == 0, "{torn} torn");
}

/// A box trailer (bed 1.38 m over the road, open underneath): a man shot against it falls down beside / under it, he is not lifted
/// into it and left standing.
#[test]
fn shot_against_a_trailer_he_falls_down() {
    let Some((_, mut player, c, fight, _)) = setup() else { return };
    let phys = player.physics_mut();
    phys.add_static_mesh("g", &[[-50.0, 0.0, -50.0], [50.0, 0.0, -50.0], [50.0, 0.0, 50.0], [-50.0, 0.0, 50.0]], &[[0, 2, 1], [0, 3, 2]]).unwrap();
    // x -3..0, y 1.1..4, z -6..6: walls and roof from a box, plus the bed inside at 1.38
    let v: Vec<[f32; 3]> = (0..8).map(|k| [if k & 1 != 0 { 0.0 } else { -3.0 }, if k & 2 != 0 { 4.0 } else { 1.1 }, if k & 4 != 0 { 6.0 } else { -6.0 }]).collect();
    let t = [[0u32, 1, 3], [0, 3, 2], [4, 7, 5], [4, 6, 7], [0, 5, 1], [0, 4, 5], [2, 3, 7], [2, 7, 6], [0, 2, 6], [0, 6, 4], [1, 5, 7], [1, 7, 3]];
    phys.add_static_mesh("trailer", &v, &t).unwrap();
    phys.add_static_mesh("bed", &[[-3.0, 1.38, -6.0], [0.0, 1.38, -6.0], [0.0, 1.38, 6.0], [-3.0, 1.38, 6.0]], &[[0, 2, 1], [0, 3, 2]]).unwrap();
    phys.sync();
    let rig = &c.ch.rig;
    let an = fight.gun123.rd.as_ref().unwrap();
    let mut bad = Vec::new();
    for k in 0..40 {
        let x = 0.35 + 0.02 * (k % 10) as f32;
        let push = [2.5f32, 3.8, 5.0, 7.8][k / 10];
        let yaw = if k % 2 == 0 { -1.57 } else { 1.57 } + 0.05 * k as f32;
        let model = Mat4::from_rotation_translation(Quat::from_rotation_y(yaw), Vec3::new(x, 0.12, 0.0));
        let mut rd = crate::ragdoll::Ragdolls::default();
        assert!(rd.extra_start(1, rig, phys, model, &an.sample(rig, 0.1), Vec3::new(-push, 0.6, 0.0)));
        for _ in 0..240 { rd.step_test188(phys, 1.0 / 60.0); }
        let (_, p) = rd.walled188(phys, 1).unwrap();
        if p[0].0.y > 0.7 { bad.push((x, push, p[0].0, p[3].0)); }
    }
    println!("corpse188 trailer: {} of 40 left up: {bad:.2?}", bad.len());
    assert!(bad.is_empty(), "{} of 40 left standing at / in the trailer", bad.len());
}
