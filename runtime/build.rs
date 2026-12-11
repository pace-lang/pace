fn main() {
    println!("cargo:rerun-if-changed=src/c_utils.c");
    println!("cargo:rerun-if-changed=src/concurrency.c");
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
    println!("cargo:rerun-if-changed=src/tls.c");
    println!("cargo:rerun-if-changed=src/any.c");
    println!("cargo:rerun-if-changed=pace_runtime.h");
    
    let mut build = cc::Build::new();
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
        .file("src/tls.c")
        .file("src/any.c");

    if std::env::var_os("CARGO_CFG_TARGET_OS").as_deref()
        == Some(std::ffi::OsStr::new("macos"))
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

    if let Some(inc) = find_openssl_include_dir() {
        build.include(inc);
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

fn find_openssl_include_dir() -> Option<std::path::PathBuf> {
    if let Ok(dir) = std::env::var("OPENSSL_INCLUDE_DIR") {
        let p = std::path::PathBuf::from(dir);
        if p.join("openssl/err.h").exists() {
            return Some(p);
        }
    }
    if let Ok(dir) = std::env::var("OPENSSL_DIR") {
        let p = std::path::PathBuf::from(dir).join("include");
        if p.join("openssl/err.h").exists() {
            return Some(p);
        }
    }
    #[cfg(target_os = "windows")]
    {
        for candidate in [
            r"C:\Program Files\OpenSSL\include",
            r"C:\Program Files\OpenSSL-Win64\include",
            r"C:\OpenSSL-Win64\include",
            r"C:\vcpkg\installed\x64-windows\include",
        ] {
            let p = std::path::PathBuf::from(candidate);
            if p.join("openssl/err.h").exists() {
                return Some(p);
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        for candidate in [
            "/opt/homebrew/opt/openssl@3/include",
            "/opt/homebrew/opt/openssl/include",
            "/usr/local/opt/openssl@3/include",
            "/usr/local/opt/openssl/include",
            "/opt/homebrew/include",
            "/usr/local/include",
        ] {
            let p = std::path::PathBuf::from(candidate);
            if p.join("openssl/err.h").exists() {
                return Some(p);
            }
        }
    }
    if let Ok(out) = std::process::Command::new("pkg-config")
        .args(["--cflags-only-I", "openssl"])
        .output()
        && out.status.success()
    {
        let stdout = String::from_utf8_lossy(&out.stdout);
        for tok in stdout.split_whitespace() {
            if let Some(dir) = tok.strip_prefix("-I") {
                let p = std::path::PathBuf::from(dir);
                if p.join("openssl/err.h").exists() {
                    return Some(p);
                }
            }
        }
    }
    None
}
