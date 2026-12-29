use std::env;
use std::fs;
use std::path::Path;
use std::process::Command;

fn main() {
    let out_dir = env::var("OUT_DIR").unwrap();
    let manifest_dir = env::var("CARGO_MANIFEST_DIR").unwrap();
    let runtime_dir = Path::new(&manifest_dir)
        .join("../../runtime")
        .canonicalize()
        .expect("Failed to locate pace/runtime directory");

    // Rebuild only if runtime source/header/manifest files change.
    let rt_src = runtime_dir.join("src");
    if let Ok(entries) = fs::read_dir(&rt_src) {
        let mut paths: Vec<_> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
        paths.sort();
        for p in paths {
            if p.is_file() {
                println!("cargo:rerun-if-changed={}", p.display());
            }
        }
    }
    println!("cargo:rerun-if-changed={}", rt_src.display());
    println!(
        "cargo:rerun-if-changed={}",
        runtime_dir.join("Cargo.toml").display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        runtime_dir.join("pace_runtime.h").display()
    );

    let profile = env::var("PROFILE").unwrap_or_else(|_| "debug".to_string());
    let target = env::var("TARGET").unwrap_or_default();
    let host = env::var("HOST").unwrap_or_default();
    let is_cross = !target.is_empty() && target != host;

    // Determine cargo arguments
    let mut args = vec!["build", "--manifest-path", "Cargo.toml"];
    if profile == "release" {
        args.push("--release");
    }
    if is_cross {
        args.push("--target");
        args.push(&target);
    }
    if env::var_os("CARGO_FEATURE_SYSTEM_ALLOC").is_some() {
        args.push("--features");
        args.push("system-alloc");
    }
    println!("cargo:rerun-if-env-changed=CARGO_FEATURE_SYSTEM_ALLOC");
    println!("cargo:rerun-if-env-changed=PACE_RT_CFLAGS");

    let status = Command::new("cargo")
        .current_dir(&runtime_dir)
        .env("CARGO_TARGET_DIR", out_dir.clone() + "/runtime_target")
        .args(&args)
        .status()
        .expect("Failed to build pace-rt");

    if !status.success() {
        panic!("pace-rt build failed");
    }

    let target_dir = if is_cross {
        Path::new(&out_dir)
            .join("runtime_target")
            .join(&target)
            .join(&profile)
    } else {
        Path::new(&out_dir).join("runtime_target").join(&profile)
    };

    // The staticlib name varies by platform.
    // On Linux/macOS it's libpace_rt.a, on Windows it's pace_rt.lib.
    let static_lib_name = if cfg!(windows) {
        "pace_rt.lib"
    } else {
        "libpace_rt.a"
    };

    let src_lib = target_dir.join(static_lib_name);
    let dest_lib = Path::new(&out_dir).join("libpace_rt.a.gz"); // Compressed internally and decompressed on demand

    {
        use std::io::Write;
        let raw_bytes = fs::read(&src_lib).unwrap_or_else(|e| {
            panic!("Failed to read {}: {}", src_lib.display(), e);
        });
        let out_file = fs::File::create(&dest_lib).unwrap_or_else(|e| {
            panic!("Failed to create {}: {}", dest_lib.display(), e);
        });
        let mut encoder = flate2::write::GzEncoder::new(out_file, flate2::Compression::best());
        encoder.write_all(&raw_bytes).unwrap_or_else(|e| {
            panic!("Failed to compress {}: {}", src_lib.display(), e);
        });
        encoder.finish().unwrap_or_else(|e| {
            panic!("Failed to finish compressing {}: {}", dest_lib.display(), e);
        });
    }

    let src_header = runtime_dir.join("pace_runtime.h");
    let dest_header = Path::new(&out_dir).join("pace_runtime.h");
    let mut header_bytes = fs::read(&src_header).unwrap_or_else(|e| {
        panic!("Failed to read {}: {}", src_header.display(), e);
    });
    if env::var_os("CARGO_FEATURE_SYSTEM_ALLOC").is_some() {
        let mut prefixed =
            b"#ifndef PACE_SYSTEM_ALLOC\n#define PACE_SYSTEM_ALLOC 1\n#endif\n".to_vec();
        prefixed.extend_from_slice(&header_bytes);
        header_bytes = prefixed;
    }
    fs::write(&dest_header, &header_bytes).unwrap_or_else(|e| {
        panic!("Failed to write {}: {}", dest_header.display(), e);
    });
}
