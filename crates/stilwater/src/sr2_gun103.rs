// SPDX-License-Identifier: Apache-2.0
//! gun103 (session 103): SR2 player gun feel round 2 vs retail data. STILWATER_GUN103 (default ON, =0 = gun102 behaviour).
//! Probe test gun103_dump writes shells.xtbl / camera_shake.xtbl / camera_free.xtbl / weapon_class.xtbl / player.xtbl and the
//! raw muzzle-flash / tracer effect_pc files to _engine_scratch/s103/gun103/.

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::sr2_gun102::on() && std::env::var("STILWATER_GUN103").map_or(true, |v| v.trim() != "0"))
}

/// RETAIL (VERIFIED, Anim_Files.xtbl <Anim_file><Triggers><Trigger><Name>eject brass</Name><Frame>N</Frame>, all gml1_ player gun
/// clips that carry one; 30 fps clips): the casing leaves the gun at this frame of the clip, not at the shot. Clips without the
/// trigger (pistol / SMG / AK fire) eject at the shot (exe; brass79 as before).
const EJECT103: &[(&str, u32)] = &[
    ("gml1_sg_rd_fire", 22), ("gml1_sg_cr_fire", 26), ("gml1_sg_faim_fire", 19), ("gml1_s12_faim_fire", 1),
    ("gml1_sr_rd_fire", 4), ("gml1_sr_cr_fire", 5),
    ("gml1_so_rd_rload", 10), ("gml1_so_rd_relmv", 12), ("gml1_so_cr_rload", 13), ("gml1_so_cr_relmv", 8),
    ("gml1_ps_rd_rload_rev", 13), ("gml1_ps_rd_relmv_rev", 13),
];
/// seconds into `clip` of its retail 'eject brass' trigger
pub(crate) fn eject_t103(clip: &str) -> Option<f32> {
    EJECT103.iter().find(|e| e.0.eq_ignore_ascii_case(clip.trim())).map(|e| e.1 as f32 / 30.0)
}

#[derive(Default)]
struct St { pend: Vec<(f32, String, u32)>, spent: std::collections::HashMap<String, u32> }
thread_local! { static S: std::cell::RefCell<St> = std::cell::RefCell::new(St::default()); }
fn log103() -> bool { static L: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *L.get_or_init(|| std::env::var("STILWATER_GUN103_LOG").is_ok_and(|v| v.trim() == "1")) }

/// sr2_gun70 frame70, one shot. `fire_clip` = the fire clip the fire layer plays (stand or crouch), `rate` = its play speed.
/// `reload_only` = retail weapons.xtbl flag 'brass during reload only' (twelve_gauge, magnum). True = the casing is handled
/// here (later, on the clip trigger / at the reload) -> the caller skips its at-the-shot brass79.
pub(crate) fn shot103(weapon: &str, brass: &str, fire_clip: &str, rate: f32, reload_only: bool) -> bool {
    if !on() || brass.is_empty() { return false; }
    S.with(|s| {
        let s = &mut *s.borrow_mut();
        if reload_only { *s.spent.entry(weapon.to_ascii_lowercase()).or_insert(0) += 1; return true; }
        let Some(t) = eject_t103(fire_clip) else { return false };
        let d = t / rate.max(1.0);
        if log103() { log::info!("gun103: {weapon} shot -> brass on '{fire_clip}' eject trigger in {d:.3} s"); }
        s.pend.push((d, brass.to_string(), 1));
        true
    })
}
/// sr2_gun70: a reload starts with `reload_clip`. 'brass during reload only' weapons drop their spent casings at the clip's
/// eject trigger (GUESSED: one casing per shot fired since the last reload, max 6).
pub(crate) fn reload103(weapon: &str, brass: &str, reload_clip: &str, reload_only: bool) {
    if !on() || brass.is_empty() || !reload_only { return; }
    S.with(|s| {
        let s = &mut *s.borrow_mut();
        let n = s.spent.remove(&weapon.to_ascii_lowercase()).unwrap_or(0).min(6);
        if n == 0 { return; }
        let d = eject_t103(reload_clip).unwrap_or(0.3);
        if log103() { log::info!("gun103: {weapon} reload '{reload_clip}' -> {n} casings in {d:.3} s"); }
        s.pend.push((d, brass.to_string(), n));
    })
}
/// sr2_gun70 frame70 every frame: due casings leave the ejection port. `muzzle` / `grip` = the drawn gun (item muzzle_flash tag /
/// weapon_handle), `aim` = camera forward. Port = 35 % from the grip toward the muzzle (GUESSED, receiver).
pub(crate) fn frame103(dt: f32, muzzle: Option<glam::Vec3>, grip: Option<glam::Vec3>, aim: glam::Vec3, floor: f32) {
    if !on() { return; }
    let due: Vec<(String, u32)> = S.with(|s| {
        let s = &mut *s.borrow_mut();
        for p in s.pend.iter_mut() { p.0 -= dt; }
        let (d, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut s.pend).into_iter().partition(|p| p.0 <= 0.0);
        s.pend = keep;
        d.into_iter().map(|p| (p.1, p.2)).collect()
    });
    if due.is_empty() { return; }
    let Some(m) = muzzle else { return };
    let port = grip.map_or(m - aim * 0.3, |g| g + (m - g) * 0.35);
    for (b, n) in due {
        if log103() { log::info!("gun103: brass {b} x{n} ejected at {port:.2} (muzzle {m:.2})"); }
        // brass79 puts the casing 0.25 m behind the point it is given
        for _ in 0..n { crate::sr2_gun79::brass79(port + aim * 0.25, aim, &b, floor); }
    }
}

/// gun103: camera kick per shot (deg). Retail has no recoil / camera-kick field (weapons.xtbl, camera_free; recoil = fire clips)
/// -> GUESSED: gun79's 0.35 deg for a 150-force pistol, scaled by sqrt(retail Ragdoll_Force_Shoot / 150), clamped 0.6..1.8 x
/// (tec9 60 -> 0.22, ak47 90 -> 0.27, glock 150 -> 0.35, magnum 300 -> 0.49, pump 450 -> 0.61, twelve_gauge 600 -> 0.63).
pub(crate) fn kick103(rag_force: f32) -> f32 {
    if !on() { return 0.0; }
    0.35 * (rag_force.max(1.0) / 150.0).sqrt().clamp(0.6, 1.8)
}

/// gun103: muzzle flash card scale of a retail Muzzle_Effect = its instant fire_a.mov flash emitter size (effect_pc emitter f[0]
/// of the fire_a.mov emitters with life f[5] <= 1 frame; VERIFIED bytes: muzz_lg 0.397, muzz_md 0.32, muzz_handgun_nl 0.239,
/// muzz_mac 0.163, muzz_minigun 0.48) relative to muzz_handgun_nl (the gun76 0.16 card was fitted on pistols). Meaning of f[0]
/// as size = sr2_bottle97 reading (GUESSED). 1.0 when the file does not parse.
pub(crate) fn flash_scale103(stem: &str) -> f32 {
    if !on() { return 1.0; }
    thread_local! { static C: std::cell::RefCell<std::collections::HashMap<String, f32>> = std::cell::RefCell::new(std::collections::HashMap::new()); }
    if let Some(v) = C.with(|c| c.borrow().get(stem).copied()) { return v; }
    let v = crate::sr2_assets::mesh_file(&format!("{stem}.effect_pc")).and_then(|d| flash_size103(&d)).map_or(1.0, |s| (s / 0.239).clamp(0.4, 3.0));
    log::info!("gun103: muzzle flash {stem} scale {v:.2}");
    C.with(|c| c.borrow_mut().insert(stem.to_string(), v));
    v
}
fn flash_size103(d: &[u8]) -> Option<f32> {
    if d.get(0..4)? != b"71BW" { return None; }
    let u = |o: usize| d.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let f = |o: usize| u(o).map(|x| f32::from_bits(x as u32)).filter(|x| x.is_finite());
    let cstr = |o: usize| -> Option<String> { let e = d.get(o..)?.iter().position(|&b| b == 0)?; Some(String::from_utf8_lossy(&d[o..o + e]).to_ascii_lowercase()) };
    let (nb, tb) = (u(0x18)?, u(0x1c)?);
    if nb > 64 { return None; }
    let bm: Vec<String> = (0..nb).map(|i| u(tb + 4 * i).and_then(|o| cstr(o)).unwrap_or_default()).collect();
    let (ne, eo) = (u(0x28)?, u(0x2c)? + 4);
    let mut best: Option<f32> = None;
    for e in 0..ne.min(64) {
        let b = eo + e * 0xC0;
        if b + 0xC0 > d.len() { break; }
        let bi = u(b + 0x18).and_then(|bb| u(bb + 4)).unwrap_or(usize::MAX);
        if !bm.get(bi).is_some_and(|n| n.starts_with("fire_a")) { continue; }
        let (sz, life) = (f(b + 0x38)?, f(b + 0x38 + 20)?);
        if life <= 0.034 && sz > 0.0 && best.is_none_or(|x| sz > x) { best = Some(sz); }
    }
    best
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore]
    fn gun103_dump() {
        use std::fmt::Write as _;
        let out = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../_engine_scratch/s103/gun103");
        let _ = std::fs::create_dir_all(&out);
        let inst = sr_formats::sr2_tables::Sr2Install::find_default().expect("sr2");
        for f in ["shells.xtbl", "camera_shake.xtbl", "camera_free.xtbl", "weapon_class.xtbl", "player.xtbl", "aim_assist.xtbl", "gameplay_constants.xtbl", "Anim_Files.xtbl", "anim_actions.xtbl"] {
            match inst.read(f) { Some(b) => { let _ = std::fs::write(out.join(f), &b); eprintln!("gun103 dump {f} {} bytes", b.len()); } None => eprintln!("gun103 dump {f} missing") }
        }
        let mut s = String::new();
        for n in ["muzz_lg", "muzz_md", "muzz_mac", "muzz_handgun_nl", "muzz_handgun", "muzz_m16", "muzz_minigun", "muzz_nosmoke", "gun_tracer", "sniper_tracer"] {
            let Some(d) = inst.read(&format!("{n}.effect_pc")) else { let _ = writeln!(s, "{n}: missing"); continue };
            let _ = std::fs::write(out.join(format!("{n}.effect_pc")), &d);
            let _ = writeln!(s, "{n}: {} B", d.len());
        }
        let _ = std::fs::write(out.join("muzz.txt"), &s);
        eprintln!("gun103 dump done\n{s}");
    }
}
