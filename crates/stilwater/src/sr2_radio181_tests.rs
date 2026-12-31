// SPDX-License-Identifier: Apache-2.0
//! radio181: rules on small tables, then the user's SR2 files (skipped without them).
use super::*;

fn director() -> Director { Director { rng: 7, order: HashMap::new(), posted: Vec::new(), swap: false } }
fn real() -> Option<(Tables, crate::sr2_audio::Sr2Voice)> {
    let _ = env_logger::builder().is_test(true).filter_level(log::LevelFilter::Info).try_init();
    if crate::saves::sr2_install().is_none() { eprintln!("radio181: no SR2 install - SKIPPED"); return None; }
    let inst = Sr2Install::find_default()?;
    let mut v = crate::sr2_audio::Sr2Voice::open().unwrap();
    let t = Tables::load(&inst, |k| v.seconds181(&k.0, &k.1)).unwrap();
    Some((t, v))
}
fn wave(n: &str, secs: f32) -> Set { Set { waves: vec![Arc::new(Wave { key: ("B".into(), n.into()), secs, vol: 0.8 })], random: false } }
fn small() -> Tables {
    let s = |name: &str, slot, list: &[&str]| Station { name: name.into(), shown: name.into(), slot, list: list.iter().map(|g| (g.to_string(), None)).collect(), selectable: name != "MY", police: name == "POLICE", fbi: false, pirate: name == "PIRATE", custom: name == "MY", hidden: false, before: None, after: None };
    Tables {
        stations: vec![s("OFF", 15, &[]), s("MY", 0, &[]), s("A", 1, &["single", "news", "intro"]), s("PIRATE", 6, &["outro"]), s("POLICE", 13, &["single"])],
        groups: [("single", Group::Single("s1".into())), ("news", Group::News("toss".into())), ("intro", Group::Intro { intro: "dj".into(), song: "s1".into(), offset: -1.0, level: 0.25 }), ("intro10", Group::Intro { intro: "dj".into(), song: "s1".into(), offset: 4.0, level: 0.25 }), ("outro", Group::Outro { song: "s1".into(), outro: "dj".into(), offset: 8.0, level: 0.25 })].into_iter().map(|(k, g)| (k.to_string(), g)).collect(),
        sets: [("s1", 100.0), ("dj", 10.0), ("toss", 5.0), ("story", 30.0)].into_iter().map(|(n, l)| (n.to_string(), wave(n, l))).collect(),
        events: Vec::new(), pirate: (Some(Vec3::ZERO), 1200.0, 2000.0), scale: (0.35, 0.475),
    }
}

#[test]
fn radio181_dial() {
    let t = small();
    let c = |my, police, lost, off: &[&str]| t.dial(&Dial { off: off.iter().map(|s| s.to_string()).collect(), my_radio: my, police, fbi: false, pirate_lost: lost });
    assert_eq!(c(false, false, false, &[]), [1, 6, 15]);
    assert_eq!(c(true, true, false, &["A"]), [0, 6, 13, 15]);
    assert_eq!(c(false, false, true, &["A"]), [15], "everything off: only OFF is left");
    let d = [1, 6, 15];
    assert_eq!((step(&d, 15, true), step(&d, 1, false), step(&d, 1, true), step(&d, 4, true), step(&d, 4, false)), (Some(1), Some(15), Some(6), Some(6), Some(1)));
    assert_eq!((t.noise(1000.0), t.noise(1600.0), t.noise(3000.0)), (0.0, 0.5, 1.0));
    assert_eq!(navpoint("$Navpoint: \"a\"\n$Pos: <1 2 3>\n$Navpoint: \"b\"\n$Pos:  <4.5 -5 6>", "b"), Some(Vec3::new(4.5, -5.0, 6.0)));
}

#[test]
fn radio181_programme() {
    let (t, mut d) = (small(), director());
    let p = d.plan(&t, "intro").unwrap();
    assert_eq!((p.len, p.parts[1].at), (100.0, 0.0));
    assert_eq!((p.parts[1].gain(5.0), p.parts[1].gain(50.0)), (0.25, 1.0));
    let p = d.plan(&t, "intro10").unwrap();
    assert_eq!((p.parts[1].at, p.len), (6.0, 106.0));
    let p = d.plan(&t, "outro").unwrap();
    assert_eq!((p.parts[1].at, p.len), (92.0, 102.0));
    // a news slot needs a posted story, and plays it max times
    let list = t.slot(1).unwrap().list.clone();
    let mut i = 1;
    assert_eq!(d.advance(&t, &list, &mut i).unwrap().what, "intro");
    d.posted.push(Posted { ev: Event { name: "story".into(), news: true, hours: 72.0, max: 1 }, left: 72.0, plays: 0 });
    i = 1;
    let p = d.advance(&t, &list, &mut i).unwrap();
    assert_eq!((p.what.as_str(), p.parts[1].at, p.len), ("news", 5.0, 35.0));
    i = 1;
    assert_eq!(d.advance(&t, &list, &mut i).unwrap().what, "intro");
    // a station goes on while nobody listens
    let mut r = Run::default();
    r.catch_up(&mut d, &t, &list, 0.0, true);
    assert_eq!((r.t, r.plan.as_ref().unwrap().what.as_str()), (0.0, "single"));
    r.catch_up(&mut d, &t, &list, 130.0, true);
    assert_eq!((r.t, r.plan.as_ref().unwrap().what.as_str()), (30.0, "intro"));
}

#[test]
fn radio181_retail_tables() {
    let Some((t, mut store)) = real() else { return };
    let mut d = director();
    let dial = t.dial(&Dial::default());
    for s in t.stations.iter().filter(|s| s.selectable && s.name != "OFF") {
        let (mut i, mut secs, mut none) = (0, 0.0, 0);
        for k in 0..s.list.len() { match d.plan(&t, &s.list[k].0) { Some(p) => secs += p.len, None => none += 1 } }
        assert!(d.advance(&t, &s.list, &mut i).is_some(), "{}", s.name);
        println!("{:>2} {:<26} {} entries, {:.1} h, {none} silent (news / sale slots), on the dial {}", s.slot, s.name, s.list.len(), secs / 3600.0, dial.contains(&s.slot));
    }
    let gaps = t.stations.iter().filter(|s| s.selectable).flat_map(|s| &s.list).filter_map(|(g, _)| match &t.groups[g] { Group::Single(s) if t.sets.get(s).is_none_or(|s| s.waves.is_empty()) => Some(g), Group::Intro { song, .. } | Group::Outro { song, .. } if t.sets.get(song).is_none_or(|s| s.waves.is_empty()) => Some(g), _ => None }).collect::<std::collections::BTreeSet<_>>();
    println!("dial {dial:?}, off {}, pirate {:?}, scale {:?}, entries without a wave {gaps:?}", t.off(), t.pirate, t.scale);
    assert_eq!(dial.len(), 11, "10 stations + OFF at the start of the game");
    assert!(t.pirate.0.is_some() && t.events.len() == 26, "{}", t.events.len());
    assert!(t.events.iter().filter(|e| e.news).all(|e| t.sets.get(&e.name).is_some_and(|s| !s.waves.is_empty())), "news without a wave");
    // names lead to the right waves: lengths agree with Play_Time (minutes.seconds) of the songs. Limit 10 s: most files are a few seconds
    // shorter than the table says. `old` = control: the idx_map number taken as a wave index, over the names where that differs.
    let inst = Sr2Install::find_default().unwrap();
    let m = String::from_utf8_lossy(&inst.read("music.xtbl").unwrap()).into_owned();
    let (mut good, mut old, mut bad, mut vols) = ([0, 0], [0, 0], Vec::new(), BTreeMap::<u8, u32>::new());
    for f in m[..m.find("<TableTemplates>").unwrap()].split("<Name>").skip(1) {
        let bank = text(f, "AudioBanks");
        for x in f.split("<Filename>").skip(1) {
            let (n, p) = (unxml(&x[..x.find('<').unwrap()]), num(tag(x, "Play_Time"), 0.0));
            let Some((l, vol)) = store.seconds181(&bank, &n) else { continue };
            *vols.entry(vol).or_default() += 1;
            let p = p.floor() * 60.0 + p.fract() * 100.0;
            if p > 60.0 { let near = |x: f32| (x - p).abs() < 10.0; if let Some(o) = store.cue_as_wave181(&bank, &n) { old[near(o) as usize] += 1; good[1] += near(l) as usize; } if near(l) { good[0] += 1; } else { bad.push(format!("{n} {l:.0} / {p:.0}")); } }
        }
    }
    println!("song lengths = Play_Time: {} yes, {} no {bad:?}; where cue != wave: by cue {} yes, control (cue number as wave) {} yes {} no; volume bytes {vols:?}", good[0], bad.len(), good[1], old[1], old[0]);
    assert!(good[0] > 10 * bad.len() && good[1] > 100 && good[1] > 3 * old[1], "waves do not belong to the names");
    // the saved playlist's names are radio groups
    assert!(t.stations.iter().any(|s| s.custom && s.slot == 0));
    let i = car_info(&inst, "car_4dr_police01");
    assert!(i.radio && i.switch.starts_with("SFX_RADIO_DIAL") && i.onoff.starts_with("SFX_RADIO_ONOFF"), "{i:?}");
    assert!(!car_info(&inst, "sp_trailer_box01").radio);
    // HUD tags that are not station names are in the user's strings
    let ui = crate::sr2_vint::VintHost::new(Arc::new(inst)).unwrap();
    for s in ["RADIO_OFF", "RADIO_POLICE", "RADIO_FBI", "RADIO_STATION_MY_RADIO"] { assert!(ui.ui.borrow().strings.contains_key(&crate::sr2_vint::vcrc(s)), "{s}"); }
}

/// The whole path on the real mixer (nearly silent): get in, songs play, change station, station switched off, MY RADIO, OFF, pause, get out.
#[test]
fn radio181_drive() {
    if real().is_none() { return; }
    let mut r = Radio::new();
    let run = |r: &mut Radio, secs: f32, f: &dyn Fn(&Radio) -> bool| { let t = Instant::now(); while t.elapsed().as_secs_f32() < secs { r.frame(true, false, 0.01, true); if f(r) { return true; } std::thread::sleep(std::time::Duration::from_millis(16)); } false };
    let sounding = |r: &Radio| r.parts.iter().any(|p| matches!(p, PartState::Play(v) if crate::sr2_sfx61::out180(|o| o.is_active(*v)).unwrap_or(false)));
    r.car = Some(Car { name: "t77_1".into(), kind: "car_4dr_police01".into(), pos: Vec3::ZERO });
    assert!(run(&mut r, 60.0, &sounding), "no music after getting in");
    let first = r.tuned.unwrap();
    // next station
    r.steps.push(true);
    assert!(run(&mut r, 20.0, &|r| r.tuned != Some(first)));
    assert!(run(&mut r, 20.0, &|r| sounding(r) || r.tuned == Some(15)));
    // end of an entry: the next one follows
    let slot = 7;
    r.tune(slot, "test");
    assert!(run(&mut r, 20.0, &sounding));
    let was = r.runs[&slot].plan.as_ref().unwrap().what.clone();
    { let x = r.runs.get_mut(&slot).unwrap(); let l = x.plan.as_ref().unwrap().len; x.t = l - 0.5; }
    for p in &mut r.parts { if let PartState::Play(v) = *p { crate::sr2_sfx61::out180(|o| o.seek(v, usize::MAX)); } }
    assert!(run(&mut r, 20.0, &|r| r.runs[&slot].t < 5.0 && sounding(r) && r.runs[&slot].plan.is_some()), "nothing after {was}");
    // paused: held, not lost
    let t0 = r.runs[&slot].t;
    for _ in 0..20 { r.frame(true, true, 0.01, true); std::thread::sleep(std::time::Duration::from_millis(16)); }
    assert!(r.held && r.runs[&slot].t == t0 && sounding(&r));
    r.frame(true, false, 0.01, true);
    // out: silent, the station goes on
    r.car = None;
    r.frame(true, false, 0.01, true);
    assert!(r.tuned.is_none() && r.parts.is_empty());
    // back in: same station
    r.car = Some(Car { name: "t77_2".into(), kind: "car_4dr_police01".into(), pos: Vec3::ZERO });
    r.frame(true, false, 0.01, true);
    assert_eq!(r.tuned, Some(slot));
    // option off: starts switched off
    r.car = None; r.frame(true, false, 0.01, false);
    r.car = Some(Car { name: "t77_3".into(), kind: "car_4dr_police01".into(), pos: Vec3::ZERO });
    r.frame(true, false, 0.01, false);
    assert_eq!(r.tuned, Some(15));
    r.frame(false, false, 0.01, true);
    assert!(r.tuned.is_none());
}
