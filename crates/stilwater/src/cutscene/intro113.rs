// SPDX-License-Identifier: Apache-2.0
//! intro113 (s113, USER: "fix the stuff not correctly lining up in the opening cutscene: gunshots not synced, the spray
//! bottle doesn't leave the gangster's hand when thrown"). Analysis test + the tss_intro sync rules.

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_INTRO113").map_or(true, |v| v.trim() != "0"))
}

/// intro113: the rules below are scoped to the opening cutscene tss_intro (USER task scope). The scan test
/// (out/s113/intro113/scan113.txt) shows the prop release rule would also move hitman_chinatown Wong's magnuml (L-HandProp
/// 1.1-1.3 m off for the whole scene) and lc10_scene02 Angelo's cellphone (0.37 m): not looked at, so not changed.
static ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// intro113: called when a cutscene definition is loaded.
pub fn set_scene(name: &str) {
    ACTIVE.store(name.eq_ignore_ascii_case("tss_intro"), std::sync::atomic::Ordering::Relaxed);
}

/// intro113: switch on and the playing cutscene is tss_intro.
pub fn active() -> bool {
    on() && ACTIVE.load(std::sync::atomic::Ordering::Relaxed)
}

/// intro113 (spray can throw, tss_intro t 43.7): retail clips animate the hand-prop bone (R-/L-HandProp) away from
/// the hand when the item is thrown or dropped: tss_intro_vkc_13..15 move it 0.47 m at 43.73 s, 1.7 m at 43.83, an arc
/// to ~7 m, on the ground (y 0.05) from 45.2 s (out/s113/intro113/dump113.txt, VERIFIED). cut32/hand104b put small
/// props at the BIND position of that bone (retail in-hand keys decode 0.02-0.17 m off the palm in every tss_intro
/// clip, VERIFIED max 0.166), so the can never left the hand. Beyond RELEASE_M the prop follows the clip's bone.
/// RELEASE_M = 0.3 GUESSED (between the 0.17 m in-hand maximum and the 0.47 m first thrown frame).
pub const RELEASE_M: f32 = 0.3;

/// intro113: the clip's prop-bone position key `tr` is so far from its bind offset that the item left the hand.
/// csprop114: the release rule for every scene (scan113: besides tss_intro only hitman_chinatown and lc10_scene02 move a
/// hand-prop bone > RELEASE_M: lc10 Angelo's phone goes into his coat pocket (bone next to r-coatside01) before npc_holster
/// at shot 4; Wong's magnum bone is under the floor only while it is holstered (unholstered at shot 8, then in the hand)).
pub fn released(tr: glam::Vec3, bind: glam::Vec3) -> bool {
    (active() || (on() && super::cine114::csprop_on())) && (tr - bind).length() > RELEASE_M
}

/// intro113: the hand-prop bone of `hand` left the hand (thrown / dropped item, see `released`). A dropped gun does not fire.
pub fn hand_prop_released(ch: &sr_character::Character, global: &[glam::Mat4], hand: crate::combat::Hand) -> bool {
    if !active() { return false; }
    let names: &[&str] = if hand == crate::combat::Hand::Left { &["left hand", "l-hand", "bip01 l hand"] } else { &["right hand", "r-hand", "bip01 r hand"] };
    let Some(tag) = ch.rig.tags.iter().find(|t| names.iter().any(|n| t.name.eq_ignore_ascii_case(n))) else { return false };
    let Some(p) = ch.rig.bones.get(tag.bone).and_then(|b| b.parent) else { return false };
    let (Some(g), Some(gp)) = (global.get(tag.bone), global.get(p)) else { return false };
    let local = gp.inverse() * *g;
    released(local.w_axis.truncate(), ch.rig.bones[tag.bone].local_offset)
}

/// intro113: gang of a cutscene actor by its script name (tss_intro CS_lca/lcb/lcc = Los Carnales, CS_vka/vkc/vb = Vice
/// Kings, CS_wra/wrb/wrc = Westside Rollerz; everyone else (player, Troy, Julius) = 0).
pub fn faction(name: &str) -> u8 {
    let n = name.to_ascii_lowercase();
    let n = n.trim_start_matches("cs_");
    if n.starts_with("lc") { 1 } else if n.starts_with("vk") || n.starts_with("vb") { 2 } else if n.starts_with("wr") { 3 } else { 0 }
}

/// intro113: the chest of a posed actor (world), the point a shooter aims at.
pub fn chest(ch: &sr_character::Character, global: &[glam::Mat4], model: glam::Mat4) -> Option<glam::Vec3> {
    let b = ch.rig.find("Spine2").or_else(|| ch.rig.find("Spine1")).or_else(|| ch.rig.find("Spine"))?;
    let p = global.get(b)?.w_axis.truncate();
    Some(model.transform_point3(glam::Vec3::new(-p.x, p.y, p.z))) // rig space is mirrored in x (as actor_head)
}

/// intro113 (USER: tss_intro gunshots not synced): retail has no fire events (no fx tracks, no anim event tags, nothing
/// in the Lua: VERIFIED front26 + s113 dumps), the shots are only in the soundtrack. The old rule flashed the NEAREST
/// gun in view at every gunshot: in live run 11281 that was guns of actors lying on the ground (55.67, 56.31), a
/// crouching VK hiding his head (64.27), LC pointing at the sky (59.8-60.1), a slumped LC (68.17). Now only a gun
/// whose barrel points at an actor of another gang (or a non-gang actor) fires: angle to that actor's chest below
/// AIM_DEG. Returns the angle (deg) and the target name. AIM_DEG = 25 GUESSED (STILWATER_INTRO113_AIM_DEG).
pub fn aim(pos: glam::Vec3, dir: glam::Vec3, shooter: &str, targets: &[(String, glam::Vec3)]) -> Option<(f32, String)> {
    let me = faction(shooter);
    targets
        .iter()
        .filter(|(n, _)| !n.eq_ignore_ascii_case(shooter) && faction(n) != me)
        .filter_map(|(n, c)| {
            let v = *c - pos;
            let d = v.length();
            (d > 0.3 && d < 60.0).then(|| (v.dot(dir) / d).clamp(-1.0, 1.0).acos().to_degrees()).map(|a| (a, n.clone()))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
}

/// intro113: a shooter is not lying on the ground: chest at least UPRIGHT_M above the actor's ground (model origin).
/// Live run 11283: dead VK lying in the street 'aimed' at someone at 82.16 / 83.79 (gun 0.2 m above the street).
/// Lying chest ~0.1-0.3 m. UPRIGHT_M = 0.45 GUESSED (0.6 in job 11284 also cut crouching WR at the car's arrival).
pub const UPRIGHT_M: f32 = 0.45;

/// intro113: chest height above the actor's ground (None = no spine bone).
pub fn chest_height(ch: &sr_character::Character, global: &[glam::Mat4], model: glam::Mat4) -> Option<f32> {
    chest(ch, global, model).map(|c| c.y - model.w_axis.y)
}

pub fn upright(ch: &sr_character::Character, global: &[glam::Mat4], model: glam::Mat4) -> bool {
    chest_height(ch, global, model).is_none_or(|h| h >= UPRIGHT_M)
}

pub fn aim_deg() -> f32 {
    static D: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *D.get_or_init(|| std::env::var("STILWATER_INTRO113_AIM_DEG").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(25.0))
}

/// intro113: an actor is in the scene at `shot` once its first cutscene clip started (tss_intro Julius / Troy stand
/// at their CTS start until shot 45 and are neither shooters nor targets before that). The player always is.
pub fn present(a: &super::def::ActorDef, shot: usize) -> bool {
    !active() || a.is_player() || a.shots.iter().any(|(s, _, c)| *s <= shot && c.is_some())
}

/// intro113: loudness gate on the soundtrack gunshot onsets. The HF-transient detector (audio_cs::gun_onsets) also
/// fires on quiet clicks / hits: tss_intro peak mix rms within 50 ms of the onset is 8399-36187 for the drive-by
/// shots (47.9-68.1, 81-83.8) but 2609-6274 at 84.68 / 88.26 / 89.51 (VK hits the player, no gun out in the
/// picture) / 91.46 / 95.29 / 95.71 / 104.30 (out/s113/intro113/env113.txt, VERIFIED). LOUD_RMS = 7500 GUESSED.
pub const LOUD_RMS: f32 = 7500.0;

pub fn loud(clips: &[(String, stilwater_audio::SoundClip)], onsets: Vec<f32>) -> Vec<f32> {
    if !active() { return onsets; }
    let Some(sr) = clips.first().map(|(_, c)| c.sample_rate).filter(|&r| r > 0) else { return onsets };
    let win = (sr / 400).max(1) as usize;
    let n = 20; // 50 ms
    let peak = |t: f32| -> f32 {
        let i0 = (t * sr as f32) as usize;
        let mut best = 0.0f32;
        for w in 0..n {
            let mut acc = 0.0f64;
            let mut cnt = 0usize;
            for i in i0 + w * win..i0 + (w + 1) * win {
                let mut m = 0.0f32;
                for (_, c) in clips.iter().filter(|(_, c)| c.sample_rate == sr) {
                    let ch = c.channels.max(1) as usize;
                    if let Some(f) = c.pcm.get(i * ch..(i + 1) * ch) { m += f.iter().map(|&v| v as f32).sum::<f32>() / ch as f32; }
                }
                acc += (m as f64).powi(2);
                cnt += 1;
            }
            best = best.max((acc / cnt.max(1) as f64).sqrt() as f32);
        }
        best
    };
    let (keep, drop): (Vec<f32>, Vec<f32>) = onsets.into_iter().partition(|&t| peak(t) >= LOUD_RMS);
    log::info!("intro113: gunshot onsets kept {} dropped (quiet) {:?}", keep.len(), drop.iter().map(|t| (t * 100.0).round() / 100.0).collect::<Vec<_>>());
    keep
}

#[cfg(test)]
mod tests {
    use super::super::{audio_cs, def};
    use std::fmt::Write as _;
    use std::sync::Arc;

    fn prop_bones(rig: &sr_anim::Rig) -> Vec<(String, usize)> {
        rig.tags.iter().filter(|t| { let n = t.name.to_ascii_lowercase(); n.contains("hand") }).map(|t| (t.name.clone(), t.bone)).collect()
    }

    /// intro113_scan: every SR1 cutscene: actors with held items whose clip moves a hand-prop bone beyond RELEASE_M
    /// (= scenes whose props change with the intro113 release rule). Output out/s113/intro113/scan113.txt.
    #[test]
    fn intro113_scan() {
        let Some(dir) = crate::find_packfiles(None) else { eprintln!("intro113: no packfiles, skipped"); return };
        let packs = Arc::new(sr_formats::vpp::PackSet::open_dir(&dir).expect("packs"));
        let assets = sr_character::Assets::from_packset(packs.clone());
        let mut names: Vec<String> = std::fs::read_dir(&dir).map(|r| r.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.to_ascii_lowercase().starts_with("cs_") && n.ends_with(".vpp_xbox2")).map(|n| n[3..n.len() - 10].to_string()).collect()).unwrap_or_default();
        names.sort();
        let mut s = String::new();
        let mut rigs: std::collections::HashMap<String, sr_anim::Rig> = Default::default();
        for n in &names {
            let Ok(d) = def::load(&packs, n) else { let _ = writeln!(s, "{n}: no def"); continue };
            let starts: Vec<f32> = d.camera.shots.iter().map(|x| x.start).collect();
            for a in d.actors.iter().filter(|a| a.items.iter().any(|(_, i)| !i.trim().is_empty())) {
                if !rigs.contains_key(&a.preset) {
                    let Ok(c) = crate::entities::load_char(&assets, &a.preset) else { continue };
                    rigs.insert(a.preset.clone(), c.ch.rig.clone());
                }
                let rig = &rigs[&a.preset];
                let pb = prop_bones(rig);
                for (shot, _, clip) in &a.shots {
                    let Some(clip) = clip else { continue };
                    let Ok(anim) = assets.anim(clip) else { continue };
                    let t0 = starts.get(*shot).copied().unwrap_or(0.0);
                    for (tn, b) in &pb {
                        let mut first: Option<f32> = None;
                        let mut mx = 0.0f32;
                        let mut k = 0;
                        while k as f32 * 0.1 <= anim.duration() {
                            let loc = anim.sample_local_trs(rig, k as f32 * 0.1);
                            let o = (loc[*b].1 - rig.bones[*b].local_offset).length();
                            mx = mx.max(o);
                            if o > super::super::intro113::RELEASE_M && first.is_none() { first = Some(t0 + k as f32 * 0.1); }
                            k += 1;
                        }
                        if let Some(f) = first { let _ = writeln!(s, "{n} {} items {:?} clip {clip} {tn} max {mx:.2} m first > {:.1} at cs {f:.1}", a.name, a.items.iter().map(|x| &x.1).collect::<Vec<_>>(), super::super::intro113::RELEASE_M); }
                    }
                }
            }
        }
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../out/s113/intro113");
        let _ = std::fs::create_dir_all(&out);
        std::fs::write(out.join("scan113.txt"), &s).expect("write");
        eprintln!("intro113 scan: {} scenes, {} lines", names.len(), s.lines().count());
    }

    /// intro113_dump: tss_intro shot starts, soundtrack gunshot onsets, per armed actor the hand-prop bone
    /// local offset from bind (a thrown / dropped prop moves away) and the hand-prop angular speed peaks (recoil).
    #[test]
    fn intro113_dump() {
        let Some(dir) = crate::find_packfiles(None) else { eprintln!("intro113: no packfiles, skipped"); return };
        let packs = Arc::new(sr_formats::vpp::PackSet::open_dir(&dir).expect("packs"));
        let d = def::load(&packs, "tss_intro").expect("def");
        let mut s = String::new();
        let starts: Vec<f32> = d.camera.shots.iter().map(|x| x.start).collect();
        let _ = writeln!(s, "shots {}: {:?}", starts.len(), starts.iter().enumerate().map(|(i, t)| format!("{}:{:.3}", i + 1, t)).collect::<Vec<_>>());
        if let Some(cue) = &d.audio && let Ok(clips) = audio_cs::decode(&dir, cue) {
            let o = audio_cs::gun_onsets(&clips);
            let _ = writeln!(s, "onsets {}: {:?}", o.len(), o.iter().map(|t| format!("{t:.3}")).collect::<Vec<_>>());
            // envelope: per 2.5 ms window, HF (2nd difference) rms and plain rms of the mono mix of all stems
            let sr = clips[0].1.sample_rate;
            let len = clips.iter().map(|(_, c)| c.pcm.len() / c.channels.max(1) as usize).max().unwrap_or(0);
            let mut mix = vec![0.0f32; len];
            for (n, c) in &clips {
                let ch = c.channels.max(1) as usize;
                let _ = writeln!(s, "stem {n} sr {} ch {ch} frames {}", c.sample_rate, c.pcm.len() / ch);
                for (i, f) in c.pcm.chunks_exact(ch).enumerate() { mix[i] += f.iter().map(|&v| v as f32).sum::<f32>() / ch as f32; }
            }
            let win = (sr / 400).max(1) as usize;
            let mut env = String::new();
            let (mut p1, mut p2) = (0.0f32, 0.0f32);
            for w in 0..len / win {
                let (mut a, mut b) = (0.0f64, 0.0f64);
                for &x in &mix[w * win..(w + 1) * win] { let h = x - 2.0 * p1 + p2; p2 = p1; p1 = x; a += (h as f64).powi(2); b += (x as f64).powi(2); }
                let _ = writeln!(env, "{:.4} {:.0} {:.0}", (w * win) as f32 / sr as f32, (a / win as f64).sqrt(), (b / win as f64).sqrt());
            }
            let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../out/s113/intro113");
            let _ = std::fs::create_dir_all(&out);
            let _ = std::fs::write(out.join("env113.txt"), env);
        }
        let assets = sr_character::Assets::from_packset(packs.clone());
        for a in &d.actors {
            let _ = writeln!(s, "actor {} preset {} items {:?} armed {:?} visible {:?}", a.name, a.preset, a.items, a.armed, a.visible);
            if a.items.is_empty() { continue; }
            let Ok(c) = crate::entities::load_char(&assets, &a.preset) else { continue };
            let rig = &c.ch.rig;
            let pb = prop_bones(rig);
            let _ = writeln!(s, "  tags {:?}", pb.iter().map(|(n, b)| format!("{n}->{}#{}", rig.bones[*b].name, b)).collect::<Vec<_>>());
            for (shot, _, clip) in &a.shots {
                let Some(clip) = clip else { continue };
                let Ok(anim) = assets.anim(clip) else { continue };
                let t0 = starts.get(*shot).copied().unwrap_or(0.0);
                let dur = anim.duration();
                let _ = writeln!(s, "  clip {clip} shot {} t0 {t0:.3} dur {dur:.3}", shot + 1);
                let step = 1.0 / 30.0;
                let mut prev: Vec<Option<glam::Quat>> = vec![None; pb.len()];
                let mut k = 0;
                while (k as f32) * step <= dur + 1e-4 {
                    let lt = k as f32 * step;
                    let loc = anim.sample_local_trs(rig, lt);
                    let g = anim.sample(rig, lt);
                    let mut line = format!("    {:.3} (cs {:.3})", lt, t0 + lt);
                    for (j, (n, b)) in pb.iter().enumerate() {
                        let off = loc[*b].1 - rig.bones[*b].local_offset;
                        let (_, q, p) = g[*b].to_scale_rotation_translation();
                        let par = rig.bones[*b].parent.map(|pp| g[pp].w_axis.truncate()).unwrap_or_default();
                        let w = prev[j].map(|q0| q0.angle_between(q) / step).unwrap_or(0.0);
                        prev[j] = Some(q);
                        let _ = write!(line, " | {} off {:.3} ({:.2},{:.2},{:.2}) dhand {:.3} w {:.1} pos ({:.2},{:.2},{:.2})", &n[..n.len().min(6)], off.length(), off.x, off.y, off.z, (p - par).length(), w, p.x, p.y, p.z);
                    }
                    let _ = writeln!(s, "{line}");
                    k += 1;
                }
            }
        }
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../out/s113/intro113");
        let _ = std::fs::create_dir_all(&out);
        std::fs::write(out.join("dump113.txt"), &s).expect("write");
        eprintln!("intro113: wrote {} bytes", s.len());
    }
}
