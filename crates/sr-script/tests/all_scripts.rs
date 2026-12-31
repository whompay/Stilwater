// SPDX-License-Identifier: Apache-2.0
//! Compile every `.lua` in the packfiles (skips without `SR1_PACKFILES`).

use sr_script::ScriptHost;

#[test]
fn compile_all_lua() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else {
        println!("SR1_PACKFILES not set; skipped");
        return;
    };
    let packs = sr_formats::vpp::PackSet::open_dir(dir).unwrap();
    let host = ScriptHost::new(Box::new(|_| None)).unwrap();
    let (mut n, mut ok, mut non_utf8) = (0, 0, 0);
    for (a, e) in packs.by_extension("lua") {
        n += 1;
        let b = a.read(e).unwrap();
        if std::str::from_utf8(&b).is_err() {
            non_utf8 += 1;
        }
        let src = sr_script::decode_source(&b);
        match host.compile(&e.name, &src) {
            Ok(_) => ok += 1,
            Err(err) => println!("FAIL {}: {err}", e.name),
        }
    }
    println!("lua: {ok}/{n} compile under Lua 5.1 ({non_utf8} not valid UTF-8)");
    assert_eq!(ok, n);
}
