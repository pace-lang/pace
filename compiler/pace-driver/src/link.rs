use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CompilerKind {
    GnuLike,
    Msvc,
}

fn compiler_kind_for(executable: &Path) -> CompilerKind {
    let stem = executable
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(stem.as_str(), "cl" | "clang-cl") {
        CompilerKind::Msvc
    } else {
        CompilerKind::GnuLike
    }
}

fn find_executable_in_path(
    candidate: &str,
    path_var: Option<&std::ffi::OsStr>,
    is_windows: bool,
) -> Option<PathBuf> {
    if candidate.contains('/') || candidate.contains('\\') {
        let p = PathBuf::from(candidate);
        if p.is_file() {
            return Some(p);
        }
        if is_windows && !candidate.to_ascii_lowercase().ends_with(".exe") {
            let with_exe = PathBuf::from(format!("{}.exe", candidate));
            if with_exe.is_file() {
                return Some(with_exe);
            }
        }
        return None;
    }

    let path_var = path_var?;
    for dir in std::env::split_paths(path_var) {
        let direct = dir.join(candidate);
        if direct.is_file() {
            return Some(direct);
        }
        if is_windows && !candidate.to_ascii_lowercase().ends_with(".exe") {
            let with_exe = dir.join(format!("{}.exe", candidate));
            if with_exe.is_file() {
                return Some(with_exe);
            }
        }
    }
    None
}

fn is_clang_compiler(executable: &Path) -> bool {
    let stem = executable
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    stem == "clang" || stem.starts_with("clang-")
}

fn is_tcc_compiler(executable: &Path) -> bool {
    let stem = executable
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    stem == "tcc"
}

fn detect_fast_linker_with(
    compiler: &Path,
    path_var: Option<&std::ffi::OsStr>,
    release: bool,
    is_windows: bool,
    is_macos: bool,
) -> Option<&'static str> {
    if release
        || is_windows
        || is_macos
        || is_tcc_compiler(compiler)
        || !is_clang_compiler(compiler)
    {
        return None;
    }
    if find_executable_in_path("ld.mold", path_var, false).is_some()
        || find_executable_in_path("mold", path_var, false).is_some()
    {
        return Some("mold");
    }
    if find_executable_in_path("ld.lld", path_var, false).is_some() {
        return Some("lld");
    }
    None
}

#[cfg(test)]
fn resolve_c_compiler_with(
    cc_env: Option<&str>,
    path_var: Option<&std::ffi::OsStr>,
    is_windows: bool,
    is_msvc_env: bool,
) -> Result<(PathBuf, CompilerKind), String> {
    resolve_c_compiler_for_with(cc_env, path_var, is_windows, is_msvc_env, true)
}

fn resolve_c_compiler_for_with(
    cc_env: Option<&str>,
    path_var: Option<&std::ffi::OsStr>,
    is_windows: bool,
    is_msvc_env: bool,
    _release: bool,
) -> Result<(PathBuf, CompilerKind), String> {
    if let Some(cc) = cc_env.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(found) = find_executable_in_path(cc, path_var, is_windows) {
            let kind = compiler_kind_for(&found);
            return Ok((found, kind));
        }
        return Err(format!("C compiler '{}' specified by CC was not found", cc));
    }

    let candidates: &[&str] = if is_windows && is_msvc_env {
        &["cl.exe", "clang-cl.exe", "clang.exe", "cc.exe", "gcc.exe"]
    } else if is_windows {
        &["cc.exe", "gcc.exe", "clang.exe", "cl.exe"]
    } else {
        &["clang", "cc", "gcc"]
    };

    for candidate in candidates {
        if let Some(found) = find_executable_in_path(candidate, path_var, is_windows) {
            let kind = compiler_kind_for(&found);
            return Ok((found, kind));
        }
    }

    Err(format!(
        "No C compiler found in PATH (tried: {}). Set CC or install a C compiler.",
        candidates.join(", ")
    ))
}

#[allow(dead_code)]
pub(crate) fn resolve_c_compiler() -> Result<(PathBuf, CompilerKind), String> {
    resolve_c_compiler_for(true)
}

pub(crate) fn resolve_c_compiler_for(release: bool) -> Result<(PathBuf, CompilerKind), String> {
    let cc_env = std::env::var("CC")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| std::env::var("PACE_CC").ok());
    let path_var = std::env::var_os("PATH");
    resolve_c_compiler_for_with(
        cc_env.as_deref(),
        path_var.as_deref(),
        cfg!(windows),
        cfg!(target_env = "msvc"),
        release,
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LinkItem {
    /// Library search directory (`-L<dir>` / `/LIBPATH:<dir>`).
    SearchPath(String),
    /// Library by name (`-l<name>` / `<name>.lib`).
    LibName(String),
    /// Direct library file path (`libfoo.a`, `sqlite3.lib`, `/path/to/libfoo.so`).
    LibFile(String),
    /// Apple framework (`-framework <name>`).
    Framework(String),
    /// Raw compiler/linker flag (e.g. `-pthread`, `-Wl,-rpath,...`).
    RawFlag(String),
}

/// Split a shell-style flag string (e.g. `pkg-config --libs` output) into tokens,
/// preserving quoted substrings and backslash-escaped characters.
fn split_shell_flags(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut quote: Option<char> = None;
    let mut chars = input.chars().peekable();

    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else if c == '\\' && q == '"' {
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                } else {
                    current.push(c);
                }
            }
            None => {
                if c.is_whitespace() {
                    if in_token {
                        tokens.push(std::mem::take(&mut current));
                        in_token = false;
                    }
                } else if c == '\'' || c == '"' {
                    quote = Some(c);
                    in_token = true;
                } else if c == '\\' {
                    in_token = true;
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                } else {
                    in_token = true;
                    current.push(c);
                }
            }
        }
    }
    if in_token {
        tokens.push(current);
    }
    tokens
}

fn is_library_file_or_path(tok: &str) -> bool {
    if tok.contains('/') || tok.contains('\\') {
        return true;
    }
    let lower = tok.to_ascii_lowercase();
    const LIB_EXTS: &[&str] = &[".a", ".so", ".dylib", ".lib", ".dll", ".tbd", ".o", ".obj"];
    if LIB_EXTS.iter().any(|ext| lower.ends_with(ext)) {
        return true;
    }
    Path::new(tok).is_dir()
}

fn parse_linker_tokens(tokens: &[String]) -> Vec<LinkItem> {
    let mut items = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let tok = tokens[i].trim();
        if tok.is_empty() {
            i += 1;
            continue;
        }
        if tok == "-L" && i + 1 < tokens.len() {
            items.push(LinkItem::SearchPath(tokens[i + 1].trim().to_string()));
            i += 2;
        } else if let Some(dir) = tok.strip_prefix("-L") {
            let dir = dir.trim();
            if !dir.is_empty() {
                items.push(LinkItem::SearchPath(dir.to_string()));
            }
            i += 1;
        } else if tok.len() > 9
            && (tok[..9].eq_ignore_ascii_case("/LIBPATH:")
                || tok[..9].eq_ignore_ascii_case("-LIBPATH:"))
        {
            let dir = tok[9..].trim();
            if !dir.is_empty() {
                items.push(LinkItem::SearchPath(dir.to_string()));
            }
            i += 1;
        } else if tok == "-l" && i + 1 < tokens.len() {
            let lib = tokens[i + 1].trim();
            if !lib.is_empty() {
                items.push(LinkItem::LibName(lib.to_string()));
            }
            i += 2;
        } else if let Some(lib) = tok.strip_prefix("-l") {
            let lib = lib.trim();
            if !lib.is_empty() {
                items.push(LinkItem::LibName(lib.to_string()));
            }
            i += 1;
        } else if tok == "-framework" && i + 1 < tokens.len() {
            let fw = tokens[i + 1].trim();
            if !fw.is_empty() {
                items.push(LinkItem::Framework(fw.to_string()));
            }
            i += 2;
        } else if tok.starts_with('-') {
            items.push(LinkItem::RawFlag(tok.to_string()));
            i += 1;
        } else if is_library_file_or_path(tok) {
            if Path::new(tok).is_dir() {
                items.push(LinkItem::SearchPath(tok.to_string()));
            } else {
                items.push(LinkItem::LibFile(tok.to_string()));
            }
            i += 1;
        } else {
            items.push(LinkItem::LibName(tok.to_string()));
            i += 1;
        }
    }
    items
}

fn resolve_pkg_config(pkg_config_bin: &str, spec: &str) -> Result<Vec<LinkItem>, String> {
    let pkgs: Vec<&str> = spec.split_whitespace().collect();
    if pkgs.is_empty() {
        return Err("@link(\"pkg-config:...\") requires at least one package name".to_string());
    }
    let output = match Command::new(pkg_config_bin)
        .arg("--libs")
        .args(&pkgs)
        .output()
    {
        Ok(out) => out,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(pkgs
                .into_iter()
                .map(|p| LinkItem::LibName(p.to_string()))
                .collect());
        }
        Err(e) => {
            return Err(format!(
                "Failed to run '{}' for @link(\"pkg-config:{}\"): {}",
                pkg_config_bin, spec, e
            ));
        }
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("pkg-config --libs {} failed", pkgs.join(" "))
        } else {
            format!("pkg-config --libs {} failed: {}", pkgs.join(" "), stderr)
        });
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let tokens = split_shell_flags(&stdout);
    Ok(parse_linker_tokens(&tokens))
}

fn resolve_link_items_with(
    link_libs: &[String],
    pkg_config_bin: &str,
) -> Result<Vec<LinkItem>, String> {
    let mut items = Vec::new();
    let mut pending_tokens = Vec::new();

    for raw in link_libs {
        let entry = raw.trim();
        if entry.is_empty() {
            continue;
        }
        if let Some(spec) = entry.strip_prefix("pkg-config:") {
            if !pending_tokens.is_empty() {
                items.extend(parse_linker_tokens(&pending_tokens));
                pending_tokens.clear();
            }
            items.extend(resolve_pkg_config(pkg_config_bin, spec.trim())?);
        } else if let Some(fw) = entry.strip_prefix("framework:") {
            if !pending_tokens.is_empty() {
                items.extend(parse_linker_tokens(&pending_tokens));
                pending_tokens.clear();
            }
            let fw_name = fw.trim();
            if !fw_name.is_empty() {
                items.push(LinkItem::Framework(fw_name.to_string()));
            }
        } else if entry.starts_with('-') && entry.contains(char::is_whitespace) {
            pending_tokens.extend(split_shell_flags(entry));
        } else {
            pending_tokens.push(entry.to_string());
        }
    }
    if !pending_tokens.is_empty() {
        items.extend(parse_linker_tokens(&pending_tokens));
    }
    Ok(items)
}

pub(crate) fn resolve_link_items(link_libs: &[String]) -> Result<Vec<LinkItem>, String> {
    let pkg_config_bin = std::env::var("PKG_CONFIG")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "pkg-config".to_string());
    resolve_link_items_with(link_libs, &pkg_config_bin)
}

#[allow(dead_code)]
pub(crate) struct CCompileSpec<'a> {
    pub compiler: &'a Path,
    pub kind: CompilerKind,
    pub c_file: &'a Path,
    pub bin_file: &'a Path,
    pub runtime_dir: &'a Path,
    pub release: bool,
    pub is_windows: bool,
    pub link_items: &'a [LinkItem],
}

pub(crate) struct CObjectCompileSpec<'a> {
    pub compiler: &'a Path,
    pub kind: CompilerKind,
    pub c_file: &'a Path,
    pub obj_file: &'a Path,
    pub include_dir: &'a Path,
    pub runtime_dir: &'a Path,
    pub release: bool,
    pub debug_info: bool,
}

pub(crate) struct CLinkSpec<'a> {
    pub compiler: &'a Path,
    pub kind: CompilerKind,
    pub obj_files: &'a [PathBuf],
    pub bin_file: &'a Path,
    pub runtime_dir: &'a Path,
    pub release: bool,
    pub debug_info: bool,
    pub is_windows: bool,
    pub link_items: &'a [LinkItem],
}

fn append_msvc_link_args(
    cmd: &mut Command,
    runtime_dir: &Path,
    release: bool,
    link_items: &[LinkItem],
) {
    cmd.arg("/link").arg("/STACK:8388608");
    if !release {
        cmd.arg("/DEBUG");
    }
    cmd.arg(runtime_dir.join("pace_rt.lib"))
        .arg("ws2_32.lib")
        .arg("psapi.lib")
        .arg("shell32.lib")
        .arg("user32.lib")
        .arg("userenv.lib")
        .arg("kernel32.lib")
        .arg("advapi32.lib")
        .arg("bcrypt.lib");
    for item in link_items {
        match item {
            LinkItem::SearchPath(dir) => {
                cmd.arg(format!("/LIBPATH:{}", dir));
            }
            LinkItem::LibName(lib) => {
                // Windows UCRT includes math functions without a separate m.lib.
                if lib == "m" {
                    continue;
                }
                let lib_arg = if lib.ends_with(".lib") {
                    lib.clone()
                } else {
                    format!("{}.lib", lib)
                };
                cmd.arg(lib_arg);
            }
            LinkItem::LibFile(path) => {
                cmd.arg(path);
            }
            LinkItem::Framework(_) => {}
            LinkItem::RawFlag(flag) => {
                if flag.starts_with('/') {
                    cmd.arg(flag);
                }
            }
        }
    }
}

fn append_gnu_link_args(
    cmd: &mut Command,
    runtime_dir: &Path,
    release: bool,
    is_windows: bool,
    link_items: &[LinkItem],
) {
    cmd.arg("-L").arg(runtime_dir).arg("-lpace_rt");
    if !is_windows {
        cmd.arg("-lpthread").arg("-lm");
        if cfg!(target_env = "musl") {
            cmd.arg("-lucontext");
        }
    }
    for item in link_items {
        match item {
            LinkItem::SearchPath(dir) => {
                cmd.arg(format!("-L{}", dir));
            }
            LinkItem::LibName(lib) => {
                cmd.arg(format!("-l{}", lib));
            }
            LinkItem::LibFile(path) => {
                cmd.arg(path);
            }
            LinkItem::Framework(name) => {
                cmd.arg("-framework").arg(name);
            }
            LinkItem::RawFlag(flag) => {
                cmd.arg(flag);
            }
        }
    }
    if release {
        if cfg!(target_os = "macos") {
            cmd.arg("-Wl,-dead_strip");
        } else {
            cmd.arg("-Wl,--gc-sections")
                .arg("-Wl,--build-id=none")
                .arg("-s");
        }
    }
    if let Ok(ldflags) = std::env::var("LDFLAGS") {
        for flag in ldflags.split_whitespace() {
            cmd.arg(flag);
        }
    }
}

pub(crate) fn build_c_object_command(spec: &CObjectCompileSpec<'_>) -> Command {
    let mut cmd = Command::new(spec.compiler);
    match spec.kind {
        CompilerKind::Msvc => {
            cmd.arg("/nologo").arg("/std:c11").arg("/MD").arg("/c");
            if spec.release {
                cmd.arg("/O2");
            } else {
                cmd.arg("/Od").arg("/Z7");
            }
            cmd.arg(format!("/I{}", spec.include_dir.display()))
                .arg(format!("/I{}", spec.runtime_dir.display()))
                .arg(spec.c_file)
                .arg(format!("/Fo:{}", spec.obj_file.display()));
        }
        CompilerKind::GnuLike => {
            cmd.arg("-c").arg("-fwrapv");
            if spec.release {
                cmd.arg("-O3")
                    .arg("-ffunction-sections")
                    .arg("-fdata-sections")
                    .arg("-fno-asynchronous-unwind-tables")
                    .arg("-fno-unwind-tables");
            } else {
                cmd.arg("-O0")
                    .arg(if spec.debug_info { "-g" } else { "-g0" })
                    .arg("-pipe");
            }
            if let Ok(cflags) = std::env::var("CFLAGS") {
                for flag in cflags.split_whitespace() {
                    cmd.arg(flag);
                }
            }
            cmd.arg(format!("-I{}", spec.include_dir.display()))
                .arg(format!("-I{}", spec.runtime_dir.display()))
                .arg(spec.c_file)
                .arg("-o")
                .arg(spec.obj_file);
        }
    }
    cmd
}

pub(crate) fn build_c_link_command(spec: &CLinkSpec<'_>) -> Command {
    let mut cmd = Command::new(spec.compiler);
    match spec.kind {
        CompilerKind::Msvc => {
            cmd.arg("/nologo").arg("/MD");
            for obj in spec.obj_files {
                cmd.arg(obj);
            }
            cmd.arg(format!("/Fe:{}", spec.bin_file.display()));
            append_msvc_link_args(&mut cmd, spec.runtime_dir, spec.release, spec.link_items);
        }
        CompilerKind::GnuLike => {
            if !spec.release {
                if spec.debug_info {
                    cmd.arg("-g");
                }
                let path_var = std::env::var_os("PATH");
                if let Some(ld) = detect_fast_linker_with(
                    spec.compiler,
                    path_var.as_deref(),
                    spec.release,
                    spec.is_windows,
                    cfg!(target_os = "macos"),
                ) {
                    cmd.arg(format!("-fuse-ld={}", ld));
                }
            }
            for obj in spec.obj_files {
                cmd.arg(obj);
            }
            append_gnu_link_args(
                &mut cmd,
                spec.runtime_dir,
                spec.release,
                spec.is_windows,
                spec.link_items,
            );
            cmd.arg("-o").arg(spec.bin_file);
        }
    }
    cmd
}

#[allow(dead_code)]
pub(crate) fn build_c_compile_command(spec: &CCompileSpec<'_>) -> Command {
    let CCompileSpec {
        compiler,
        kind,
        c_file,
        bin_file,
        runtime_dir,
        release,
        is_windows,
        link_items,
    } = *spec;
    let mut cmd = Command::new(compiler);
    match kind {
        CompilerKind::Msvc => {
            cmd.arg("/nologo").arg("/std:c11").arg("/MD");
            if release {
                cmd.arg("/O2");
            } else {
                cmd.arg("/Od").arg("/Z7");
            }
            let obj_file = c_file.with_extension("obj");
            cmd.arg(format!("/I{}", runtime_dir.display()))
                .arg(c_file)
                .arg(format!("/Fo:{}", obj_file.display()))
                .arg(format!("/Fe:{}", bin_file.display()));
            append_msvc_link_args(&mut cmd, runtime_dir, release, link_items);
        }
        CompilerKind::GnuLike => {
            cmd.arg("-fwrapv");
            if release {
                cmd.arg("-O3")
                    .arg("-ffunction-sections")
                    .arg("-fdata-sections")
                    .arg("-fno-asynchronous-unwind-tables")
                    .arg("-fno-unwind-tables");
            } else {
                cmd.arg("-O0").arg("-g").arg("-pipe");
            }
            if let Ok(cflags) = std::env::var("CFLAGS") {
                for flag in cflags.split_whitespace() {
                    cmd.arg(flag);
                }
            }
            cmd.arg(format!("-I{}", runtime_dir.display())).arg(c_file);
            append_gnu_link_args(&mut cmd, runtime_dir, release, is_windows, link_items);
            cmd.arg("-o").arg(bin_file);
        }
    }
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn test_resolve_c_compiler_and_build_commands() {
        let base = std::env::temp_dir().join(format!("pace_cc_resolve_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let dir1 = base.join("bin1");
        let dir2 = base.join("bin2");
        fs::create_dir_all(&dir1).unwrap();
        fs::create_dir_all(&dir2).unwrap();

        fs::write(dir1.join("gcc"), "").unwrap();
        fs::write(dir2.join("cc"), "").unwrap();
        fs::write(dir2.join("clang"), "").unwrap();
        fs::write(dir2.join("cl.exe"), "").unwrap();

        let path_var = std::env::join_paths([&dir1, &dir2]).unwrap();

        let (cc_path, cc_kind) =
            resolve_c_compiler_with(None, Some(path_var.as_os_str()), false, false).unwrap();
        assert_eq!(cc_path, dir2.join("clang"));
        assert_eq!(cc_kind, CompilerKind::GnuLike);

        let (msvc_path, msvc_kind) =
            resolve_c_compiler_with(None, Some(path_var.as_os_str()), true, true).unwrap();
        assert_eq!(msvc_path, dir2.join("cl.exe"));
        assert_eq!(msvc_kind, CompilerKind::Msvc);

        let (override_path, override_kind) =
            resolve_c_compiler_with(Some("clang"), Some(path_var.as_os_str()), false, false)
                .unwrap();
        assert_eq!(override_path, dir2.join("clang"));
        assert_eq!(override_kind, CompilerKind::GnuLike);

        assert!(
            resolve_c_compiler_with(Some("missing-cc"), Some(path_var.as_os_str()), false, false)
                .is_err()
        );

        let rt_dir = base.join("rt");
        let c_file = base.join("out/app.c");
        let msvc_bin = base.join("out/app.exe");
        let msvc_links = resolve_link_items(&["sqlite3".to_string()]).unwrap();
        let msvc_cmd = build_c_compile_command(&CCompileSpec {
            compiler: &msvc_path,
            kind: CompilerKind::Msvc,
            c_file: &c_file,
            bin_file: &msvc_bin,
            runtime_dir: &rt_dir,
            release: true,
            is_windows: true,
            link_items: &msvc_links,
        });
        let msvc_args: Vec<String> = msvc_cmd
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert!(msvc_args.contains(&"/nologo".to_string()));
        assert!(msvc_args.contains(&"/MD".to_string()));
        assert!(msvc_args.contains(&"/O2".to_string()));
        assert!(
            msvc_args
                .iter()
                .any(|a| a.starts_with("/Fo:") && a.ends_with("app.obj"))
        );
        assert!(
            msvc_args
                .iter()
                .any(|a| a.starts_with("/Fe:") && a.ends_with("app.exe"))
        );
        assert!(msvc_args.contains(&"sqlite3.lib".to_string()));
        assert!(!msvc_args.contains(&"-lpthread".to_string()));

        let unix_bin = base.join("out/app");
        let gnu_links = resolve_link_items(&["sqlite3".to_string()]).unwrap();
        let gnu_cmd = build_c_compile_command(&CCompileSpec {
            compiler: &cc_path,
            kind: CompilerKind::GnuLike,
            c_file: &c_file,
            bin_file: &unix_bin,
            runtime_dir: &rt_dir,
            release: false,
            is_windows: false,
            link_items: &gnu_links,
        });
        let gnu_args: Vec<String> = gnu_cmd
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert!(gnu_args.contains(&"-fwrapv".to_string()));
        assert!(gnu_args.contains(&"-O0".to_string()));
        assert!(gnu_args.contains(&"-pipe".to_string()));
        assert!(gnu_args.contains(&"-lpthread".to_string()));
        assert!(gnu_args.contains(&"-lm".to_string()));
        assert!(gnu_args.contains(&"-lsqlite3".to_string()));

        // Verify CFLAGS and LDFLAGS forwarding (e.g. for sanitizer runs)
        unsafe {
            std::env::set_var(
                "CFLAGS",
                "-fsanitize=address,undefined -fno-omit-frame-pointer",
            );
            std::env::set_var("LDFLAGS", "-fsanitize=address,undefined");
        }
        let san_cmd = build_c_compile_command(&CCompileSpec {
            compiler: &cc_path,
            kind: CompilerKind::GnuLike,
            c_file: &c_file,
            bin_file: &unix_bin,
            runtime_dir: &rt_dir,
            release: false,
            is_windows: false,
            link_items: &[],
        });
        unsafe {
            std::env::remove_var("CFLAGS");
            std::env::remove_var("LDFLAGS");
        }
        let san_args: Vec<String> = san_cmd
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert!(san_args.contains(&"-fsanitize=address,undefined".to_string()));
        assert!(san_args.contains(&"-fno-omit-frame-pointer".to_string()));

        let gnu_rel_cmd = build_c_compile_command(&CCompileSpec {
            compiler: &cc_path,
            kind: CompilerKind::GnuLike,
            c_file: &c_file,
            bin_file: &unix_bin,
            runtime_dir: &rt_dir,
            release: true,
            is_windows: false,
            link_items: &[],
        });
        let gnu_rel_args: Vec<String> = gnu_rel_cmd
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert!(gnu_rel_args.contains(&"-O3".to_string()));
        assert!(gnu_rel_args.contains(&"-ffunction-sections".to_string()));
        assert!(gnu_rel_args.contains(&"-fdata-sections".to_string()));
        if cfg!(target_os = "macos") {
            assert!(gnu_rel_args.contains(&"-Wl,-dead_strip".to_string()));
        } else {
            assert!(gnu_rel_args.contains(&"-Wl,--gc-sections".to_string()));
            assert!(gnu_rel_args.contains(&"-s".to_string()));
        }

        let inc_dir = base.join("inc");
        let obj_file = base.join("out/app.o");
        let gnu_obj_cmd = build_c_object_command(&CObjectCompileSpec {
            compiler: &cc_path,
            kind: CompilerKind::GnuLike,
            c_file: &c_file,
            obj_file: &obj_file,
            include_dir: &inc_dir,
            runtime_dir: &rt_dir,
            release: false,
            debug_info: true,
        });
        let gnu_obj_args: Vec<String> = gnu_obj_cmd
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert!(gnu_obj_args.contains(&"-c".to_string()));
        assert!(gnu_obj_args.contains(&"-g".to_string()));
        assert!(gnu_obj_args.contains(&format!("-I{}", inc_dir.display())));

        let gnu_link_cmd = build_c_link_command(&CLinkSpec {
            compiler: &cc_path,
            kind: CompilerKind::GnuLike,
            obj_files: std::slice::from_ref(&obj_file),
            bin_file: &unix_bin,
            runtime_dir: &rt_dir,
            release: false,
            debug_info: true,
            is_windows: false,
            link_items: &[],
        });
        let gnu_link_args: Vec<String> = gnu_link_cmd
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert!(gnu_link_args.contains(&"-g".to_string()));
        assert!(gnu_link_args.contains(&obj_file.to_string_lossy().to_string()));

        let msvc_obj_cmd = build_c_object_command(&CObjectCompileSpec {
            compiler: &msvc_path,
            kind: CompilerKind::Msvc,
            c_file: &c_file,
            obj_file: &obj_file,
            include_dir: &inc_dir,
            runtime_dir: &rt_dir,
            release: false,
            debug_info: true,
        });
        let msvc_obj_args: Vec<String> = msvc_obj_cmd
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert!(msvc_obj_args.contains(&"/c".to_string()));
        assert!(msvc_obj_args.contains(&"/Z7".to_string()));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_portable_link_items_and_pkg_config() {
        let base = std::env::temp_dir().join(format!("pace_portable_link_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let lib_dir = base.join("custom_lib_dir");
        fs::create_dir_all(&lib_dir).unwrap();

        let raw_links = vec![
            "m".to_string(),
            "-lsqlite3".to_string(),
            "-L/opt/homebrew/lib".to_string(),
            "-L /usr/local/lib".to_string(),
            format!("/LIBPATH:{}", lib_dir.display()),
            lib_dir.to_string_lossy().to_string(),
            "/tmp/libfoo.a".to_string(),
            "-framework CoreFoundation".to_string(),
            "framework:Security".to_string(),
            "-Wl,-rpath,/opt/lib".to_string(),
        ];
        let items = resolve_link_items_with(&raw_links, "pkg-config").unwrap();
        assert_eq!(
            items,
            vec![
                LinkItem::LibName("m".to_string()),
                LinkItem::LibName("sqlite3".to_string()),
                LinkItem::SearchPath("/opt/homebrew/lib".to_string()),
                LinkItem::SearchPath("/usr/local/lib".to_string()),
                LinkItem::SearchPath(lib_dir.to_string_lossy().to_string()),
                LinkItem::SearchPath(lib_dir.to_string_lossy().to_string()),
                LinkItem::LibFile("/tmp/libfoo.a".to_string()),
                LinkItem::Framework("CoreFoundation".to_string()),
                LinkItem::Framework("Security".to_string()),
                LinkItem::RawFlag("-Wl,-rpath,/opt/lib".to_string()),
            ]
        );

        let cc_path = PathBuf::from("cc");
        let c_file = base.join("app.c");
        let gnu_cmd = build_c_compile_command(&CCompileSpec {
            compiler: &cc_path,
            kind: CompilerKind::GnuLike,
            c_file: &c_file,
            bin_file: &base.join("app"),
            runtime_dir: &base,
            release: false,
            is_windows: false,
            link_items: &items,
        });
        let gnu_args: Vec<String> = gnu_cmd
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert!(gnu_args.contains(&"-lm".to_string()));
        assert!(gnu_args.contains(&"-lsqlite3".to_string()));
        assert!(!gnu_args.contains(&"-l-lsqlite3".to_string()));
        assert!(gnu_args.contains(&"-L/opt/homebrew/lib".to_string()));
        assert!(gnu_args.contains(&"-L/usr/local/lib".to_string()));
        assert!(gnu_args.contains(&"/tmp/libfoo.a".to_string()));
        assert!(
            gnu_args
                .windows(2)
                .any(|w| w == ["-framework", "CoreFoundation"])
        );
        assert!(gnu_args.contains(&"-Wl,-rpath,/opt/lib".to_string()));

        let msvc_cmd = build_c_compile_command(&CCompileSpec {
            compiler: &PathBuf::from("cl.exe"),
            kind: CompilerKind::Msvc,
            c_file: &c_file,
            bin_file: &base.join("app.exe"),
            runtime_dir: &base,
            release: false,
            is_windows: true,
            link_items: &items,
        });
        let msvc_args: Vec<String> = msvc_cmd
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert!(!msvc_args.contains(&"m.lib".to_string()));
        assert!(msvc_args.contains(&"ws2_32.lib".to_string()));
        assert!(msvc_args.contains(&"sqlite3.lib".to_string()));
        assert!(msvc_args.contains(&"/LIBPATH:/opt/homebrew/lib".to_string()));
        assert!(msvc_args.contains(&"/LIBPATH:/usr/local/lib".to_string()));
        assert!(msvc_args.contains(&"/tmp/libfoo.a".to_string()));
        assert!(!msvc_args.contains(&"-framework".to_string()));
        assert!(!msvc_args.contains(&"CoreFoundation".to_string()));
        assert!(!msvc_args.contains(&"-Wl,-rpath,/opt/lib".to_string()));

        let fallback = resolve_link_items_with(
            &["pkg-config:sqlite3".to_string()],
            "/nonexistent-pkg-config-bin",
        )
        .unwrap();
        assert_eq!(fallback, vec![LinkItem::LibName("sqlite3".to_string())]);

        assert!(resolve_link_items_with(&["pkg-config:".to_string()], "pkg-config").is_err());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let fake_pc = base.join("fake-pkg-config");
            fs::write(
                &fake_pc,
                "#!/bin/sh\nif [ \"$1\" = \"--libs\" ] && [ \"$2\" = \"sqlite3\" ]; then\n  echo '-L\"/opt/my libs/sqlite\" -lsqlite3 -pthread'\n  exit 0\nfi\necho 'Package not found' >&2\nexit 1\n",
            )
            .unwrap();
            let mut perms = fs::metadata(&fake_pc).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&fake_pc, perms).unwrap();

            let pc_items = resolve_link_items_with(
                &["pkg-config:sqlite3".to_string()],
                &fake_pc.to_string_lossy(),
            )
            .unwrap();
            assert_eq!(
                pc_items,
                vec![
                    LinkItem::SearchPath("/opt/my libs/sqlite".to_string()),
                    LinkItem::LibName("sqlite3".to_string()),
                    LinkItem::RawFlag("-pthread".to_string()),
                ]
            );

            let pc_err = resolve_link_items_with(
                &["pkg-config:missing_pkg".to_string()],
                &fake_pc.to_string_lossy(),
            )
            .unwrap_err();
            assert!(pc_err.contains("Package not found"), "{}", pc_err);
        }

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_dev_prefers_clang_and_detects_fast_linker() {
        let base = std::env::temp_dir().join(format!("pace_fast_dev_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        fs::write(base.join("cc"), "").unwrap();
        fs::write(base.join("clang"), "").unwrap();
        fs::write(base.join("ld.lld"), "").unwrap();

        let path_var = base.as_os_str();
        let (dev_cc, _) =
            resolve_c_compiler_for_with(None, Some(path_var), false, false, false).expect("dev cc");
        assert_eq!(dev_cc, base.join("clang"));

        let (rel_cc, _) = resolve_c_compiler_for_with(None, Some(path_var), false, false, true)
            .expect("release cc");
        assert_eq!(rel_cc, base.join("clang"));

        // Detects lld for dev clang on Linux
        assert_eq!(
            detect_fast_linker_with(&dev_cc, Some(path_var), false, false, false),
            Some("lld")
        );
        // Prefers mold over lld when available
        fs::write(base.join("ld.mold"), "").unwrap();
        assert_eq!(
            detect_fast_linker_with(&dev_cc, Some(path_var), false, false, false),
            Some("mold")
        );
        // Disabled for release, macOS, Windows, and tcc
        assert_eq!(
            detect_fast_linker_with(&dev_cc, Some(path_var), true, false, false),
            None
        );
        assert_eq!(
            detect_fast_linker_with(&dev_cc, Some(path_var), false, false, true),
            None
        );
        assert_eq!(
            detect_fast_linker_with(&dev_cc, Some(path_var), false, true, false),
            None
        );
        assert_eq!(
            detect_fast_linker_with(
                Path::new("/usr/bin/tcc"),
                Some(path_var),
                false,
                false,
                false
            ),
            None
        );

        let _ = fs::remove_dir_all(&base);
    }
}
