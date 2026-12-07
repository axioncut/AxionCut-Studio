use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// Copies LGPL FFmpeg shared DLLs from `$FFMPEG_DIR/bin` into Cargo's target directory
/// (`target/<profile>/` and `target/<profile>/deps/`) on Windows so `cargo test` and
/// `aethercut.exe` find `avcodec-*.dll` etc. automatically without mutating system PATH.
fn main() {
    println!("cargo:rerun-if-env-changed=FFMPEG_DIR");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let Ok(ffmpeg_dir) = env::var("FFMPEG_DIR") else {
        return;
    };
    let bin_dir = PathBuf::from(ffmpeg_dir).join("bin");
    if !bin_dir.is_dir() {
        return;
    }
    // Cargo automatically prepends native link-search paths to PATH during `cargo test` & `cargo run`!
    println!("cargo:rustc-link-search=native={}", bin_dir.display());

    let Ok(out_dir) = env::var("OUT_DIR") else {
        return;
    };
    // OUT_DIR is typically `.../target/<profile>/build/<crate>-<hash>/out`
    let out_path = Path::new(&out_dir);
    let Some(profile_dir) = out_path.ancestors().nth(3) else {
        return;
    };
    let deps_dir = profile_dir.join("deps");

    let Ok(entries) = fs::read_dir(&bin_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("dll") {
            let Some(file_name) = path.file_name() else {
                continue;
            };
            for dest_dir in [profile_dir, deps_dir.as_path()] {
                if dest_dir.is_dir() {
                    let dest = dest_dir.join(file_name);
                    if !dest.exists() {
                        let _ = fs::copy(&path, &dest);
                    }
                }
            }
        }
    }
}
