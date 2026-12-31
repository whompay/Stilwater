// SPDX-License-Identifier: Apache-2.0
//! Probe: dumps the material record bytes that follow the texture references
//! of every water material (shader 0xF49170DF). Prints only; needs
//! `SR1_PACKFILES`. Run with `--nocapture`.

use sr_chunk::SHADER_WATER;

fn be(d: &[u8], p: usize) -> u32 {
    u32::from_be_bytes([d[p], d[p + 1], d[p + 2], d[p + 3]])
}

#[test]
fn water_material_constants() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else {
        println!("no packfiles; skipped");
        return;
    };
    let mut shown = 0;
    for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
        let n = entry.name.to_ascii_lowercase();
        if !(n == "sr_alwaysload01.bbchunk_xbox2" || n == "sr_chunk01.bbchunk_xbox2" || n == "sr_chunk17.bbchunk_xbox2") {
            continue;
        }
        let Ok(d) = archive.read(entry) else { continue };
        let Ok(c) = sr_chunk::parse(&d) else { continue };
        for (mi, m) in c.materials.iter().enumerate().filter(|(_, m)| m.shader == SHADER_WATER) {
            let names: Vec<_> = m.textures.iter().map(|(s, i)| format!("{s:08X}:{}", c.texture_name(*i).unwrap_or("?"))).collect();
            println!("{n} mat {mi} name {:08X} tex {names:?}", m.name_hash);
            if m.textures.is_empty() {
                continue;
            }
            let k = m.textures.len();
            for p in (0..d.len().saturating_sub(12 * k + 96)).step_by(4) {
                if (0..k).all(|j| be(&d, p + 12 * j) == m.textures[j].0) {
                    let q = p + 12 * k;
                    let words: Vec<String> = (0..110).map(|j| format!("{:08X}", be(&d, q + 4 * j))).collect();
                    println!("  refs at {p:#x}; after: {}", words.join(""));
                    // Material header (56 bytes) is earlier; print any header whose shader matches.
                    break;
                }
            }
            shown += 1;
            if shown > 12 {
                return;
            }
        }
    }
}
