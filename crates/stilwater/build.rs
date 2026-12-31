// perf47: main-thread stack size for the game exe. Windows gives the main thread a 1 MB stack by
// default; lc10 (s47, mission47 job audio12_5435) died with "thread 'main' has overflowed its stack"
// (0xC000041D) during a bot in-car teleport + sr_chunk15 prop streaming, i.e. a deep but finite call
// chain on a heavy frame (not reproduced since). Reserve 16 MB (pages are committed only when touched)
// = same behaviour, more headroom. Other targets keep their default (8 MB on Linux).
fn main() {
    let target = std::env::var("TARGET").unwrap_or_default();
    if target.contains("windows-msvc") {
        println!("cargo:rustc-link-arg-bins=/STACK:16777216");
    } else if target.contains("windows-gnu") {
        println!("cargo:rustc-link-arg-bins=-Wl,--stack,16777216");
    }
    println!("cargo:rerun-if-changed=build.rs");
}
