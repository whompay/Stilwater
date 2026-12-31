// SPDX-License-Identifier: Apache-2.0
// ffmpeg182: link FFmpeg 4.4 (LGPL) as the replaceable stilwater-ffmpeg.dll when the `ffmpeg` feature is on (was: static libs).
fn main() {
    if std::env::var_os("CARGO_FEATURE_FFMPEG").is_some() && std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ffmpeg");
        println!("cargo:rustc-link-search=native={}", dir.display());
        println!("cargo:rustc-link-lib=dylib=stilwater-ffmpeg");
        println!("cargo:rerun-if-changed=ffmpeg/stilwater-ffmpeg.dll");
        // The exe needs the DLL beside it: OUT_DIR = <target>/<profile>/build/<crate>/out.
        let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
        if let Some(profile) = out.ancestors().nth(3) {
            for to in [profile.to_path_buf(), profile.join("deps")] {
                if let Err(e) = std::fs::copy(dir.join("stilwater-ffmpeg.dll"), to.join("stilwater-ffmpeg.dll")) {
                    println!("cargo:warning=stilwater-ffmpeg.dll not copied to {}: {e}", to.display());
                }
            }
        }
    }
    println!("cargo:rerun-if-changed=build.rs");
}
