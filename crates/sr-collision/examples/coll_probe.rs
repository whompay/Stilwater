// SPDX-License-Identifier: Apache-2.0
//! Print instance/broadphase statistics for one chunk.
fn main() {
    let name = std::env::args().nth(1).unwrap_or("sr_chunk40.bbchunk_xbox2".into());
    let packs = sr_formats::vpp::PackSet::open_default().unwrap();
    let data = packs.read(&name).unwrap();
    let l = sr_chunk::layout::walk(&data).unwrap();
    let (co, cs) = l.collision;
    let blocks = sr_collision::mopp::blocks(&data[co..co + cs]).unwrap();
    let mut bp = sr_collision::mopp::keys(blocks[l.meshes.len()].code).unwrap();
    bp.sort();
    bp.dedup();
    let has: Vec<bool> = blocks[..l.meshes.len()].iter().map(|b| !b.code.is_empty()).collect();
    let mut flagcount = std::collections::BTreeMap::new();
    let mut n_mask = 0;
    let mut n_shape = 0;
    for i in 0..l.instance_count {
        let a = l.instances_at + 112 * i;
        let m = u32::from_be_bytes(data[a + 104..a + 108].try_into().unwrap()) as usize;
        let f = u32::from_be_bytes(data[a + 108..a + 112].try_into().unwrap());
        *flagcount.entry((f, has.get(m).copied().unwrap_or(false))).or_insert(0) += 1;
        if has.get(m).copied().unwrap_or(false) {
            n_shape += 1;
            if f & 0x4C7 == 0 {
                n_mask += 1;
            }
        }
    }
    let vbk: Vec<Option<u32>> = l.meshes.iter().map(|m| m.submeshes.first().map(|s| s.vb)).collect();
    let canon: Vec<usize> = vbk.iter().map(|v| vbk.iter().position(|w| w == v).unwrap()).collect();
    let (mut same, mut diff, mut noncanon_with_code) = (0, 0, 0);
    for (k, &c) in canon.iter().enumerate() {
        if c != k {
            if l.meshes[k].submeshes.first().map(|s| &s.batches) == l.meshes[c].submeshes.first().map(|s| &s.batches) { same += 1 } else { diff += 1 }
            if has[k] { noncanon_with_code += 1 }
        }
    }
    let mut n_canon = 0;
    for i in 0..l.instance_count {
        let a = l.instances_at + 112 * i;
        let m = u32::from_be_bytes(data[a + 104..a + 108].try_into().unwrap()) as usize;
        let f = u32::from_be_bytes(data[a + 108..a + 112].try_into().unwrap());
        if f & 0x4C7 == 0 && canon.get(m).is_some_and(|&c| has[c]) { n_canon += 1 }
    }
    println!("non-canonical meshes: same batches {same}, different {diff}, with own code {noncanon_with_code}; collidable by canonical rule {n_canon}");
    println!("{name}: meshes {} instances {} with shape {} masked {} bp keys {} max {:?}", l.meshes.len(), l.instance_count, n_shape, n_mask, bp.len(), bp.last());
    for ((f, h), n) in flagcount {
        println!("  flags {f:#010x} shape {h}: {n}");
    }
}
