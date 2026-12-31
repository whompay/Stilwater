// SPDX-License-Identifier: Apache-2.0
//! What do chunk props add to what the chunk mesh already draws? Per chunk:
//! static objects with/without a render instance, objects flagged 0x4000, movers
//! (`movers404`) whose id matches a static record (+64/+68/+72), and how far a
//! matched mover's transform is from its instance's transform.
//! usage: props_survey [name-substr]

fn be32(d: &[u8], at: usize) -> u32 {
    d.get(at..at + 4).map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

fn main() {
    let filter = std::env::args().nth(1).unwrap_or_else(|| "sr_chunk0".into());
    let packs = sr_formats::vpp::PackSet::open_default().expect("open $SR1_PACKFILES");
    let mut files: Vec<_> = packs
        .by_extension("bbchunk_xbox2")
        .filter(|(_, e)| e.name.to_ascii_lowercase().contains(&filter) && !e.name.contains("_al."))
        .collect();
    files.sort_by(|a, b| a.1.name.cmp(&b.1.name));
    for (archive, entry) in files {
        let Ok(data) = archive.read(entry) else { continue };
        let Ok(l) = sr_chunk::layout::walk(&data) else { continue };
        let Ok(c) = sr_chunk::parse(&data) else { continue };
        let Ok((sections, _)) = sr_chunk::tail::walk(&data, &l) else { continue };
        let no_inst: Vec<&str> = c.objects.iter().filter(|o| o.instance.is_none()).map(|o| o.name.as_str()).collect();
        let flagged = c.objects.iter().filter(|o| o.flags & 0x4000 != 0).count();
        let mut movers = Vec::new();
        if let Some(s) = sections.iter().find(|s| s.name == "movers404") {
            let n = be32(&data, s.start) as usize;
            for i in 0..n.min(100_000) {
                let at = s.start + 4 + 96 * i;
                if at + 96 > s.end {
                    break;
                }
                let f = |o: usize| f32::from_bits(be32(&data, at + o));
                movers.push((be32(&data, at + 8), [f(12), f(16), f(20)], be32(&data, at + 88)));
            }
        }
        let mut matched = 0;
        let mut far = 0;
        let mut samples = Vec::new();
        for (oi, o) in c.objects.iter().enumerate() {
            let at = l.static_records[oi].at;
            let ids = [be32(&data, at + 64), be32(&data, at + 68), be32(&data, at + 72)];
            if let Some(m) = movers.iter().find(|m| ids.contains(&m.0)) {
                matched += 1;
                if let Some(inst) = o.instance.and_then(|i| c.instances.get(i)) {
                    let d = ((inst.position[0] - m.1[0]).powi(2) + (inst.position[1] - m.1[1]).powi(2) + (inst.position[2] - m.1[2]).powi(2)).sqrt();
                    if d > 0.5 {
                        far += 1;
                        if samples.len() < 4 {
                            samples.push(format!("{} inst {:?} mover {:?} flags {:x}/{:x}", o.name, inst.position, m.1, o.flags, m.2));
                        }
                    }
                } else if samples.len() < 4 {
                    samples.push(format!("{} (no instance) mover {:?}", o.name, m.1));
                }
            }
        }
        println!(
            "{}: {} objects ({} without instance, e.g. {:?}), {} flagged 0x4000, {} movers, {} id-matched, {} matched far from instance",
            entry.name,
            c.objects.len(),
            no_inst.len(),
            &no_inst[..no_inst.len().min(4)],
            flagged,
            movers.len(),
            matched,
            far
        );
        for s in samples {
            println!("    {s}");
        }
        if std::env::var("DETAIL").is_ok() {
            // Flagged objects: name, instance position; and each mover's nearest flagged instance.
            let flagged: Vec<(&str, [f32; 3])> = c
                .objects
                .iter()
                .filter(|o| o.flags & 0x4000 != 0)
                .filter_map(|o| Some((o.name.as_str(), c.instances.get(o.instance?)?.position)))
                .collect();
            for (n, p) in flagged.iter().take(8) {
                println!("    flagged {n} at {p:?}");
            }
            let mut dists: Vec<f32> = movers
                .iter()
                .map(|m| {
                    c.instances
                        .iter()
                        .map(|i| (0..3).map(|k| (i.position[k] - m.1[k]).powi(2)).sum::<f32>().sqrt())
                        .fold(f32::MAX, f32::min)
                })
                .collect();
            dists.sort_by(|a, b| a.total_cmp(b));
            if !dists.is_empty() {
                println!("    mover -> nearest instance distance: min {:.2} median {:.2} max {:.2}", dists[0], dists[dists.len() / 2], dists[dists.len() - 1]);
            }
            for m in movers.iter().take(4) {
                println!("    mover id {:08x} at {:?} flags {:x}", m.0, m.1, m.2);
            }
        }
    }
}
