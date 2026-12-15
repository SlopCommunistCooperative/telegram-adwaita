use std::env;
use std::fs;
use std::path::PathBuf;
use std::time::SystemTime;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    // Allow bundled/co-located libtdjson.so alongside the executable.
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN");
    }

    // tdlib-rs emits `cargo:rustc-link-arg=-Wl,-rpath,...` in its own build script,
    // which Cargo does not propagate from library dependencies to the final binary.
    // Locate the downloaded/local tdlib lib directory under target/<profile>/build/
    // and attach its RPATH directly to this binary.
    let Some(out_dir) = env::var_os("OUT_DIR").map(PathBuf::from) else {
        return;
    };
    let Some(build_dir) = out_dir.parent().and_then(|p| p.parent()) else {
        return;
    };

    let Ok(entries) = fs::read_dir(build_dir) else {
        return;
    };

    let mut tdlib_dirs: Vec<(SystemTime, PathBuf)> = entries
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let name = entry.file_name();
            if !name.to_string_lossy().starts_with("tdlib-rs-") {
                return None;
            }
            let lib_dir = entry.path().join("out/tdlib/lib");
            if !lib_dir.join("libtdjson.so").exists() {
                return None;
            }
            let mtime = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            Some((mtime, lib_dir))
        })
        .collect();

    tdlib_dirs.sort_by_key(|entry| std::cmp::Reverse(entry.0));

    if let Some((_, lib_dir)) = tdlib_dirs.first() {
        println!("cargo:rustc-link-arg=-Wl,-rpath,{}", lib_dir.display());
    }
}
