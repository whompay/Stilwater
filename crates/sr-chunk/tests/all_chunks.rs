// SPDX-License-Identifier: Apache-2.0
//! Parse every real chunk available: `SR1_CITY_DIR` (loose extracted files,
//! default /home/claude/srdata/city when present) and every `.bbchunk_xbox2` in
//! the packfiles under `SR1_PACKFILES`. Skips when neither is available.

use std::path::PathBuf;

#[derive(Default)]
struct Stats {
    files: usize,
    ok: usize,
    tail_ok: usize,
    verts: usize,
    tris: usize,
    submeshes: usize,
    instances: usize,
    textured: usize,
    agree: usize,
    disagree: usize,
}

fn check(name: &str, data: &[u8], st: &mut Stats) {
    // Only version 85 (the shipped city format) is supported; older test chunks
    // such as gdc_buildings2 (v57, variants.vpp_xbox2) are skipped.
    if data.len() >= 8 && u32::from_be_bytes([data[4], data[5], data[6], data[7]]) != 85 {
        println!("SKIP {name}: version {}", u32::from_be_bytes([data[4], data[5], data[6], data[7]]));
        return;
    }
    st.files += 1;
    let l = match sr_chunk::layout::walk(data) {
        Ok(l) => l,
        Err(e) => {
            println!("FAIL {name}: {e}");
            return;
        }
    };
    match sr_chunk::tail::walk(data, &l) {
        Ok((_, end)) if end == data.len() => st.tail_ok += 1,
        Ok((_, end)) => println!("TAIL {name}: ends at {end} of {}", data.len()),
        Err(e) => println!("TAIL {name}: {e}"),
    }
    match sr_chunk::parse(data) {
        Ok(c) => {
            st.ok += 1;
            st.instances += c.instances.len();
            for m in &c.meshes {
                st.verts += m.positions.len();
                st.tris += m.indices.len() / 3;
                st.submeshes += m.submeshes.len();
                st.textured += m.submeshes.iter().filter(|s| s.texture.is_some()).count();
                // Winding check: CCW face normal vs the stored vertex normals.
                if m.submeshes.iter().all(|s| s.flags & sr_chunk::SUBMESH_POSITION_ONLY == 0) {
                    for t in m.indices.chunks_exact(3) {
                        let p = |i: u32| m.positions[i as usize];
                        let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
                        let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
                        let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
                        let f = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
                        let mut d = 0.0;
                        for &i in t {
                            let n = m.normals[i as usize];
                            d += f[0] * n[0] + f[1] * n[1] + f[2] * n[2];
                        }
                        if d > 0.0 {
                            st.agree += 1;
                        } else if d < 0.0 {
                            st.disagree += 1;
                        }
                    }
                }
            }
        }
        Err(e) => println!("FAIL {name}: {e}"),
    }
}

fn report(label: &str, st: &Stats) {
    println!(
        "{label}: {}/{} parsed, tail-to-EOF {}/{}, {} instances, {} world verts, {} tris, {} submeshes ({} textured), \
         winding agrees with normals {:.2}%",
        st.ok,
        st.files,
        st.tail_ok,
        st.files,
        st.instances,
        st.verts,
        st.tris,
        st.submeshes,
        st.textured,
        100.0 * st.agree as f64 / (st.agree + st.disagree).max(1) as f64
    );
}

#[test]
fn parse_all_chunks() {
    let city = std::env::var_os("SR1_CITY_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/home/claude/srdata/city"));
    let mut any = false;
    if city.is_dir() {
        any = true;
        let mut st = Stats::default();
        let mut files: Vec<_> = std::fs::read_dir(&city)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "bbchunk_xbox2"))
            .collect();
        files.sort();
        for p in files {
            check(&p.display().to_string(), &std::fs::read(&p).unwrap(), &mut st);
        }
        report("loose", &st);
        assert_eq!(st.ok, st.files);
    }
    if let Ok(packs) = sr_formats::vpp::PackSet::open_default() {
        any = true;
        let mut st = Stats::default();
        for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
            match archive.read(entry) {
                Ok(d) => check(&entry.name, &d, &mut st),
                Err(e) => println!("READ FAIL {}: {e}", entry.name),
            }
        }
        report("packfiles", &st);
        assert_eq!(st.ok, st.files);
    }
    if !any {
        println!("no chunk data available; skipped");
    }
}
