// SPDX-License-Identifier: Apache-2.0
//! bottle96: retail cutscene effects (<Shot><CSEffects><CSEffect>) - TSSP02-01 bottle smash (ctscn_tssp02-01).
//! STILWATER_BOTTLE96 (default ON, =0 old: cutscene effects ignored).

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BOTTLE96").map_or(true, |v| v.trim() != "0"))
}

#[cfg(test)]
mod bottle96_tests {
    /// dump the retail effect files of the cutscene effects into _engine_scratch/s96/bottle96
    #[test]
    fn bottle96_dump() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("bottle96: no SR2 install"); return };
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s96/bottle96");
        std::fs::create_dir_all(&dir).unwrap();
        let stems = std::env::var("BOTTLE96_STEMS").unwrap_or("ctscn_tssp02-01,glass_shoot,ctscn_ro11-01_glassbreak,melee_blood,ctscn_br02-02_glass,ctscn_tsse04-02_glass".into());
        for s in stems.split(',') {
            for ext in ["effect_pc", "g_effect_pc", "peg_pc", "g_peg_pc"] {
                let n = format!("{s}.{ext}");
                match inst.read(&n) { Some(d) => { println!("bottle96 dump {n} {} bytes", d.len()); std::fs::write(dir.join(&n), &d).unwrap(); } None => println!("bottle96 dump {n} MISSING") }
            }
        }
    }
}
