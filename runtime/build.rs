fn main() {
    println!("cargo:rerun-if-changed=src/c_utils.c");
    println!("cargo:rerun-if-changed=src/concurrency.c");
    println!("cargo:rerun-if-changed=src/fiber_ctx.S");
    println!("cargo:rerun-if-changed=src/fiber_ctx_win64.asm");
    println!("cargo:rerun-if-changed=src/fiber_ctx_win_arm64.asm");
    println!("cargo:rerun-if-changed=src/collections_common.h");
    println!("cargo:rerun-if-changed=src/list.c");
    println!("cargo:rerun-if-changed=src/map.c");
    println!("cargo:rerun-if-changed=src/set.c");
    println!("cargo:rerun-if-changed=src/strings.c");
    println!("cargo:rerun-if-changed=src/bytes.c");
    println!("cargo:rerun-if-changed=src/stdlib.c");
    println!("cargo:rerun-if-changed=src/stdlib_process.c");
    println!("cargo:rerun-if-changed=src/stdlib_time_math.c");
    println!("cargo:rerun-if-changed=src/net.c");
    println!("cargo:rerun-if-changed=src/http.c");
    println!("cargo:rerun-if-changed=src/any.c");
    println!("cargo:rerun-if-changed=pace_runtime.h");

    let mut build = cc::Build::new();
    if std::env::var("PROFILE").as_deref() == Ok("release") {
        // Override pace-rt's Cargo opt-level = "z" (used to keep Rust deps like
        // rustls/miniz_oxide compact) so hot C collection/runtime code runs at -O3.
        build.opt_level(3);
    }
    build
        .flag_if_supported("-fwrapv")
        .flag_if_supported("-ffunction-sections")
        .flag_if_supported("-fdata-sections")
        .file("src/c_utils.c")
        .file("src/concurrency.c")
        .file("src/list.c")
        .file("src/map.c")
        .file("src/set.c")
        .file("src/strings.c")
        .file("src/bytes.c")
        .file("src/stdlib.c")
        .file("src/stdlib_process.c")
        .file("src/stdlib_time_math.c")
        .file("src/net.c")
        .file("src/http.c")
        .file("src/any.c");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let target_arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();

    if target_os != "windows" {
        build.file("src/fiber_ctx.S");
    } else if target_env == "msvc" {
        if target_arch == "x86_64" {
            build.file("src/fiber_ctx_win64.asm");
        } else if target_arch == "aarch64" {
            build.file("src/fiber_ctx_win_arm64.asm");
        }
    } else if target_arch == "x86_64" || target_arch == "aarch64" {
        build.file("src/fiber_ctx.S");
    }

    if std::env::var_os("CARGO_CFG_TARGET_OS").as_deref() == Some(std::ffi::OsStr::new("macos"))
        && std::env::var_os("MACOSX_DEPLOYMENT_TARGET").is_none()
    {
        let min_ver = if std::env::var_os("CARGO_CFG_TARGET_ARCH").as_deref()
            == Some(std::ffi::OsStr::new("aarch64"))
        {
            "-mmacosx-version-min=11.0"
        } else {
            "-mmacosx-version-min=10.15"
        };
        build.flag_if_supported(min_ver);
    }

    if std::env::var_os("CARGO_FEATURE_SYSTEM_ALLOC").is_some() {
        build.define("PACE_SYSTEM_ALLOC", None);
    }
    println!("cargo:rerun-if-env-changed=CARGO_FEATURE_SYSTEM_ALLOC");
    if let Ok(rt_cflags) = std::env::var("PACE_RT_CFLAGS") {
        for flag in rt_cflags.split_whitespace() {
            build.flag(flag);
        }
    }
    println!("cargo:rerun-if-env-changed=PACE_RT_CFLAGS");

    build.compile("c_utils");
}
