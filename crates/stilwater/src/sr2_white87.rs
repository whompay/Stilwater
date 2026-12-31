//! white87: white untextured boxes at the Sloppy Seconds thrift store (session 87). Probe + switch.
//! STILWATER_WHITE87 (default ON, =0 old). STILWATER_WHITE87_LOG='x z r' (engine coords) logs every chunk instance
//! whose origin is within r m of (x, z) with its materials (shader, textures, consts) while chunks decode.

/// white87: master switch (default ON, =0 old).
pub(crate) fn on() -> bool {
    static K: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *K.get_or_init(|| { let v = std::env::var("STILWATER_WHITE87").map_or(true, |v| v.trim() != "0"); log::info!("white87: on {v} (STILWATER_WHITE87=0 old)"); v })
}

/// white87: probe area (engine x, z, radius) from STILWATER_WHITE87_LOG.
pub(crate) fn probe() -> Option<(f32, f32, f32)> {
    static K: std::sync::OnceLock<Option<(f32, f32, f32)>> = std::sync::OnceLock::new();
    *K.get_or_init(|| std::env::var("STILWATER_WHITE87_LOG").ok().and_then(|v| { let f: Vec<f32> = v.split_whitespace().filter_map(|x| x.parse().ok()).collect(); (f.len() == 3).then(|| (f[0], f[1], f[2])) }))
}

/// white87: shader crc -> known name (probe log only).
pub(crate) fn shader_name(crc: u32) -> String {
    const N: &[&str] = &["bb-blend1-ns_s", "bb-blend1_s", "bb-blend2-ns_s", "bb-blend2_s", "bb-floatingdecal1_s", "bb-glass1_s", "bb-glass2_s", "bb-glass3_s",
        "bb-simple1_s", "bb-simple2_s", "bb-simple3_s", "bb-simpledecal1_s", "bb-simplediffusedecal_s", "bb-standard-ns_s", "bb-standard_s", "bb-terrain1_s",
        "bb-tod-window1_s", "bb-tod-window2_s", "bb-tod-window3_s", "bb-tod-window4_s", "bb-water1_s", "sr-twotonediffuse_s", "sr2-arch_light_s",
        "sr2-illumscroll1_s", "sr2-ocean_s", "sr2-simple-tod-window3_s", "sr2-simplediffuse1_s", "sr2-twotonediffusedecal_s", "sr2-water1_s", "sr2-water3_s",
        "bb-fakeinterior_s", "bb-interior_s", "sr2-fakeinterior_s", "bb-illum1_s", "bb-illum_s", "sr2-illum_s", "bb-simplealpha_s", "bb-simpleadd_s",
        "sr2-simpleadditive_s", "sr2-simplealpha_s", "bb-lightvolume_s", "sr2-lightvolume_s", "sr2-light_volume_s", "sr2-arch_light_add_s", "stencilshadow_cpu_s",
        "bb-standard-nodiffuse_s", "bb-standardnodecal_s", "bb-occluder_s", "sr2-occluder_s", "sr2-fake_interior_s", "bb-window_s", "sr2-window_s"];
    N.iter().find(|n| sr_hash::volition_crc(n.as_bytes()) == crc).map_or_else(|| format!("{crc:08x}"), |n| n.to_string())
}

/// white87: retail sr2-simplesign_s shader crc (common.vpp_pc fxo name list, VERIFIED with volition_crc).
pub(crate) const SIMPLESIGN: u32 = 0x1da0_8480;
