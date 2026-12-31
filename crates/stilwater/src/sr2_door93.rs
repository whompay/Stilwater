// SPDX-License-Identifier: Apache-2.0
//! door93: SR2 city store doors (USER s93: "Doors can't be opened, I just walk through them", Sloppy Seconds front door).
//! New file, owner door93 (session 93). STILWATER_DOOR93 (default ON, =0 = old: only prison/sr2_int* doors are leaves).

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DOOR93").map_or(true, |v| v.trim() != "0"))
}

/// door93: a city chunk whose usable door leaves (level-object flag 0x2000, see sr2_door65::usable) become door61 leaves.
/// VERIFIED retail (door93_probe job 12000): Sloppy Seconds front door = district chunk sr2_chunk116 'PRBlk05_Int_doorbb01'
/// inst 1956 (engine -532.0 -2.6 -457.9, 0.49 x 2.41 x 1.26 m, flags 0x10022000), side door 'PRBlk05_Int_sidedoorL01' inst 1957;
/// ~300 such leaves in sr2_chunkNNN[_xx] city chunks map-wide (store doors csdoor/gsdoor/musicfdoor/doorbb/..., flags 0x1002_2000).
/// Prison chunks (scan_chunk66: sr2_int*, sr2_chunk151, mover chunks) keep their door61/65 handling.
pub(crate) fn city(stem: &str) -> bool {
    on() && crate::sr2_door61::on() && stem.starts_with("sr2_chunk") && !stem.ends_with("_al") && !stem.contains("_al.") && !crate::sr2_door61::scan_chunk66(stem)
}

/// door93: city leaves open when the player walks into them (retail store doors swing on contact; tss01.lua only calls
/// "the initial doors" interact doors -> GUESSED: city doors = push doors). E/F still opens them too.
pub(crate) fn push(chunk: &str) -> bool { city(chunk) && !on95() /* door95: city doors are E-prompt doors now */ }

/// door95 (USER s95: "the shop doors are supposed to have the door prompts as well with E to open, not just walk into it"):
/// city usable leaves behave like the prison door65 doors: solid when walked into, retail HUD prompt 'Press %ls to open the
/// door' (le_strings 0x81346ebd) when facing a closed unlocked leaf in reach, E/F opens (away from the player), closes after
/// the door61 timer. STILWATER_DOOR95 (default ON, =0 = door93 push-open behaviour). Needs DOOR65 on (prompt path).
pub(crate) fn on95() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::sr2_door65::on65() && std::env::var("STILWATER_DOOR95").map_or(true, |v| v.trim() != "0"))
}

/// door93: a door leaf decoded off the main thread (stream86 worker) - turned into a door61 Leaf by Doors61::add93.
pub(crate) struct Leaf93 {
    pub name: String,
    pub idx: usize,
    pub lo: glam::Vec3,
    pub hi: glam::Vec3,
    pub flags: u32,
    pub org: glam::Vec3,
    pub mesh: sr_render::MeshData,
    pub colors: std::collections::HashMap<String, crate::sr2_chunk::DiffuseColor>,
}

/// door93: same leaf test as Doors61::scan (1.9..2.7 m tall, 0.8..1.7 m bbox diagonal, origin on the box) + usable flag.
pub(crate) fn is_leaf(lo: glam::Vec3, hi: glam::Vec3, org: glam::Vec3, flags: u32) -> bool {
    let size = hi - lo;
    let diag = (size.x * size.x + size.z * size.z).sqrt();
    let inbox = org.cmpge(lo - 0.25).all() && org.cmple(hi + 0.25).all();
    inbox && (1.9..2.7).contains(&size.y) && (0.8..1.7).contains(&diag) && crate::sr2_door65::usable(flags)
}

/// door93: decode the usable door leaves of a city chunk (worker thread safe: no renderer).
pub(crate) fn leaves(stem: &str, cpu: &[u8], gpu: &[u8]) -> Vec<Leaf93> {
    if !city(stem) { return Vec::new(); }
    let t0 = std::time::Instant::now();
    let ipos = crate::sr2_cutscene::chunk_instance_positions(cpu);
    let mut out = Vec::new();
    for (name, idx, lo, hi, flags) in crate::sr2_door61::door_records(cpu) {
        let Some(&org) = ipos.get(idx) else { continue };
        if !is_leaf(lo, hi, org, flags) { continue; }
        let only: std::collections::HashSet<usize> = [idx].into_iter().collect();
        let c = match crate::sr2_chunk::decode_only(cpu, gpu, stem, &only) { Ok(c) => c, Err(e) => { log::warn!("door93: {stem} {name}: {e:#}"); continue } };
        if c.mesh.indices.is_empty() || c.mesh.indices.len() / 3 > 4000 { continue; }
        out.push(Leaf93 { name, idx, lo, hi, flags, org, mesh: c.mesh, colors: c.colors });
    }
    if !out.is_empty() { log::info!("door93: {stem}: {} usable door leaves decoded ({:.0} ms): {:?}", out.len(), t0.elapsed().as_secs_f32() * 1000., out.iter().map(|l| l.name.as_str()).collect::<Vec<_>>()); }
    out
}

#[cfg(test)]
mod tests {
    use glam::Vec3;
    /// door93: every door-named level-object record in every SR2 city chunk: name, engine centre, size, flags, leaf verdict.
    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn door93_probe() {
        let inst = sr_formats::sr2_tables::Sr2Install::find_default().expect("SR2");
        let mut all: Vec<String> = Vec::new();
        for v in &inst.vpps { for e in &v.entries { let n = e.name.to_ascii_lowercase(); if let Some(s) = n.strip_suffix(".chunk_pc") && s.starts_with("sr2_") && !all.iter().any(|x| x == s) { all.push(s.to_string()); } } }
        all.sort();
        let (mut nrec, mut nleaf) = (0, 0);
        for s in &all {
            let Some(cpu) = inst.read(&format!("{s}.chunk_pc")) else { continue };
            let ipos = crate::sr2_cutscene::chunk_instance_positions(&cpu);
            for (name, idx, lo, hi, fl) in crate::sr2_door61::door_records(&cpu) {
                nrec += 1;
                let size = hi - lo;
                let diag = (size.x * size.x + size.z * size.z).sqrt();
                let org = ipos.get(idx).copied();
                let inbox = org.is_some_and(|o| o.cmpge(lo - 0.25).all() && o.cmple(hi + 0.25).all());
                let leaf = inbox && (1.9..2.7).contains(&size.y) && (0.8..1.7).contains(&diag);
                if leaf { nleaf += 1; }
                let c = (lo + hi) * 0.5;
                println!("door93p {s} {name} inst {idx} centre {:.1} {:.1} {:.1} size {:.2} {:.2} {:.2} flags {fl:08x} leaf {leaf} inbox {inbox} org {:?}", -c.x, c.y, c.z, size.x, size.y, size.z, org.map(|o| (-o.x, o.y, o.z)));
            }
        }
        println!("door93p TOTAL chunks {} records {nrec} leaves {nleaf}", all.len());
        let _ = Vec3::ZERO;
    }
}
