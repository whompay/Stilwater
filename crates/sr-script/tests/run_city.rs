// SPDX-License-Identifier: Apache-2.0
//! Boot the city like the game (ug_lib.lua, sr_city.lua -> sr_city_init(),
//! thread sr_city_main) and run a mission start function, all natives
//! stubbed. Skips without `SR1_PACKFILES`.

use sr_script::ScriptHost;
use std::rc::Rc;
use std::sync::Arc;

fn top(host: &ScriptHost, n: usize) -> String {
    let mut v: Vec<_> = host.call_counts().into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1));
    v.iter().take(n).map(|(k, c)| format!("{k}:{c}")).collect::<Vec<_>>().join(" ")
}

#[test]
fn run_city_and_mission() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else {
        println!("SR1_PACKFILES not set; skipped");
        return;
    };
    let packs = Arc::new(sr_formats::vpp::PackSet::open_dir(dir).unwrap());
    let host = Rc::new(ScriptHost::from_packset(packs).unwrap());
    host.install_include().unwrap();
    host.load_script("ug_lib.lua").unwrap();
    host.load_script("sr_city.lua").unwrap();
    println!("loaded: {} scripts ({:?} ...)", host.loaded().len(), &host.loaded()[..4]);
    host.call_now("sr_city_init").unwrap();
    host.spawn("sr_city_main", vec![]).unwrap();
    host.run_for(5.0, 1.0 / 30.0);
    println!("city t={:.1}s live threads: {}", host.time(), host.live_threads().len());
    println!("  threads: {:?}", host.live_threads());
    println!("  top natives: {}", top(&host, 25));
    for e in host.log().iter().filter(|e| e.frame <= 2).take(60) {
        println!("  [{} {:.2} {}] {}", e.frame, e.time, e.thread, e.text);
    }
    let city_errors = host.errors();
    for e in &city_errors {
        println!("  ERROR {e}");
    }

    // Mission: lc01 (engine loads <mission>.lua and runs the start function
    // named in mission_add, as a thread).
    let before = host.log().len();
    host.load_script("lc01.lua").unwrap();
    host.spawn("lc01_start", vec![]).unwrap();
    host.run_for(5.0, 1.0 / 30.0);
    println!("mission lc01 t={:.1}s live threads: {:?}", host.time(), host.live_threads().len());
    for e in host.log()[before..].iter().filter(|e| e.thread == "lc01_start").skip(40).take(40) {
        println!("  [{} {:.2}] {}", e.frame, e.time, e.text);
    }
    println!("  stubbed natives so far: {}", host.stubbed().len());
    for e in host.errors().iter().skip(city_errors.len()) {
        println!("  ERROR {e}");
    }
    assert!(host.call_counts().get("thread_new_do").copied().unwrap_or(0) > 20);
}
