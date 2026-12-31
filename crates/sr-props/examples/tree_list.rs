// SPDX-License-Identifier: Apache-2.0
//! Print the tree placements of one chunk: hash, engine position, scale, the
//! placement's local up axis in world space.
//! usage: tree_list <chunk name>

fn main() {
    let name = std::env::args().nth(1).unwrap_or_else(|| "sr_chunk01.bbchunk_xbox2".into());
    let packs = sr_formats::vpp::PackSet::open_default().expect("open $SR1_PACKFILES");
    let data = packs.read(&name).expect("read chunk");
    for t in sr_props::tree_placements(&data).expect("trees") {
        let up = t.transform.matrix.transform_vector3(glam::Vec3::Y) / t.transform.scale;
        let p = t.transform.position;
        println!("{:08x} {:.2} {:.2} {:.2} {:.2} {:.3} {:.3} {:.3}", t.tree, p.x, p.y, p.z, t.transform.scale, up.x, up.y, up.z);
    }
}
