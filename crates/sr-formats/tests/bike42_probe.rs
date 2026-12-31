// bike42: dump the part list + points of the 9 retail SR2 bikes (car_pc) to find the wheels.
use sr_formats::sr2_vehicle as sv;

#[test]
fn bike42_bike_parts() {
    let names = ["bike_standard01", "bike_moped01", "bike_chopper01", "bike_dirt01", "bike_pocket01", "bike_rocket01", "bike_rocket02", "bike_exotic01", "bike_standard02"];
    let mut out = String::new();
    for n in names {
        let v = match sv::load_sr2_vehicle(n) {
            Ok(v) => v,
            Err(e) => { eprintln!("bike42: {n}: {e} - SKIPPED"); continue; }
        };
        let lod = v.assemble(0, &|_| true);
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for x in &lod.vertices { for k in 0..3 { lo[k] = lo[k].min(x.pos[k]); hi[k] = hi[k].max(x.pos[k]); } }
        out += &format!("== {n}: parts {} verts {} bbox {lo:?}..{hi:?}\n", v.parts.len(), lod.vertices.len());
        for (i, p) in v.parts.iter().enumerate() {
            out += &format!("  part {i} '{}' kind {} block {:?} world {:?}\n", p.name, p.kind, p.block, v.part_world(i).1);
        }
        for p in &v.points {
            out += &format!("  point '{}' {:?}\n", p.name, p.pos);
        }
    }
    eprintln!("{out}");
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s42/sr2/bike42");
    let _ = std::fs::write(dir.join("bike_parts.txt"), out);
}
