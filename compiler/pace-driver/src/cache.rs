use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use crate::link::CompilerKind;
use crate::{RUNTIME_HEADER, RUNTIME_LIB, collect_pace_files_recursive, find_std_package_root};

pub(crate) fn hex_digest(h: Sha256) -> String {
    h.finalize().iter().map(|b| format!("{:02x}", b)).collect()
}

pub(crate) fn runtime_hash_prefix() -> &'static str {
    static RT_HASH: OnceLock<String> = OnceLock::new();
    RT_HASH.get_or_init(|| {
        let mut h = Sha256::new();
        h.update(env!("CARGO_PKG_VERSION").as_bytes());
        h.update(RUNTIME_LIB);
        h.update(RUNTIME_HEADER);
        hex_digest(h)
    })
}

pub(crate) fn toolchain_cache_prefix() -> &'static str {
    static TC_HASH: OnceLock<String> = OnceLock::new();
    TC_HASH.get_or_init(|| {
        let mut h = Sha256::new();
        h.update(runtime_hash_prefix().as_bytes());
        if let Ok(exe) = std::env::current_exe()
            && let Ok(meta) = fs::metadata(&exe)
        {
            h.update(meta.len().to_le_bytes());
            if let Ok(mtime) = meta.modified()
                && let Ok(dur) = mtime.duration_since(std::time::UNIX_EPOCH)
            {
                h.update(dur.as_nanos().to_le_bytes());
            }
        }
        if let Some(cc) = std::env::var_os("CC") {
            h.update(cc.to_string_lossy().as_bytes());
        }
        if let Some(std_root) = find_std_package_root(None) {
            let mut std_files = Vec::new();
            collect_pace_files_recursive(&std_root.join("src"), &mut std_files);
            for path in std_files {
                if let Ok(src) = fs::read_to_string(&path) {
                    h.update(path.to_string_lossy().as_bytes());
                    h.update(src.len().to_le_bytes());
                    h.update(src.as_bytes());
                }
            }
        }
        hex_digest(h)
    })
}

/// Returns the persistent user cache directory for Pace compiler/run/test artifacts.
/// Respects `PACE_CACHE_DIR` if set and non-empty; otherwise uses `dirs::cache_dir()/pace`,
/// falling back to `std::env::temp_dir()/pace-cache`.
pub fn pace_cache_root() -> PathBuf {
    if let Some(dir) = std::env::var_os("PACE_CACHE_DIR")
        && !dir.is_empty()
    {
        return PathBuf::from(dir);
    }
    dirs::cache_dir()
        .map(|d| d.join("pace"))
        .unwrap_or_else(|| std::env::temp_dir().join("pace-cache"))
}

pub(crate) fn shared_runtime_dir() -> Result<&'static PathBuf, String> {
    static RT_DIR: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    let res = RT_DIR.get_or_init(|| {
        let dir = pace_cache_root()
            .join("rt")
            .join(format!("pace-rt-{}", &runtime_hash_prefix()[..16]));
        fs::create_dir_all(&dir)
            .map_err(|e| format!("Failed to create shared runtime dir: {}", e))?;
        let pid = std::process::id();
        let mut runtime_files: Vec<(&str, &[u8], bool)> = vec![
            ("libpace_rt.a", RUNTIME_LIB, true),
            ("pace_runtime.h", RUNTIME_HEADER, false),
        ];
        if cfg!(windows) {
            runtime_files.push(("pace_rt.lib", RUNTIME_LIB, true));
        }
        for (name, bytes, is_gzipped) in runtime_files {
            let target = dir.join(name);
            if !target.is_file() {
                let tmp = dir.join(format!("{}.tmp.{}", name, pid));
                if is_gzipped {
                    use std::io::Read;
                    let mut decoder = flate2::read::GzDecoder::new(bytes);
                    let mut out = Vec::new();
                    decoder
                        .read_to_end(&mut out)
                        .map_err(|e| format!("Failed to decompress {}: {}", name, e))?;
                    fs::write(&tmp, &out)
                        .map_err(|e| format!("Failed to write {}: {}", name, e))?;
                } else {
                    fs::write(&tmp, bytes)
                        .map_err(|e| format!("Failed to write {}: {}", name, e))?;
                }
                let _ = fs::rename(&tmp, &target);
            }
        }
        Ok(dir)
    });
    res.as_ref().map_err(Clone::clone)
}

pub(crate) enum PchArtifact {
    GccIncludeDir(PathBuf),
    ClangPchFile(PathBuf),
}

pub(crate) fn ensure_runtime_pch(
    compiler: &Path,
    kind: CompilerKind,
    runtime_dir: &Path,
    release: bool,
) -> Option<PchArtifact> {
    if !matches!(kind, CompilerKind::GnuLike) {
        return None;
    }
    type PchCacheMap = std::collections::HashMap<(PathBuf, bool, String), Option<PchArtifact>>;
    static PCH_CACHE: OnceLock<std::sync::Mutex<PchCacheMap>> = OnceLock::new();
    let cache = PCH_CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()));
    let cflags = std::env::var("CFLAGS").unwrap_or_default();
    let cache_key = (compiler.to_path_buf(), release, cflags.clone());
    if let Ok(guard) = cache.lock()
        && let Some(cached) = guard.get(&cache_key)
    {
        return cached.as_ref().map(|a| match a {
            PchArtifact::GccIncludeDir(p) => PchArtifact::GccIncludeDir(p.clone()),
            PchArtifact::ClangPchFile(p) => PchArtifact::ClangPchFile(p.clone()),
        });
    }

    let ver_out = Command::new(compiler).arg("--version").output().ok()?;
    let ver_str = String::from_utf8_lossy(&ver_out.stdout).to_lowercase();
    let is_clang = ver_str.contains("clang");
    let is_gcc =
        !is_clang && (ver_str.contains("gcc") || ver_str.contains("free software foundation"));
    if !is_clang && !is_gcc {
        return None;
    }

    let mut h = Sha256::new();
    h.update(compiler.to_string_lossy().as_bytes());
    h.update(ver_out.stdout);
    h.update(b"|cflags=");
    h.update(cflags.as_bytes());
    let comp_hash = &hex_digest(h)[..12];
    let pch_dir = runtime_dir.join(format!(
        "pch_{}_{}",
        comp_hash,
        if release { "rel" } else { "dbg" }
    ));
    fs::create_dir_all(&pch_dir).ok()?;

    static PCH_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _pch_guard = PCH_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    let hdr_path = pch_dir.join("pace_runtime.h");
    let pid = std::process::id();
    if !hdr_path.is_file() {
        let tmp_hdr = pch_dir.join(format!("pace_runtime.h.tmp.{}", pid));
        if fs::write(&tmp_hdr, RUNTIME_HEADER).is_ok() {
            let _ = fs::rename(&tmp_hdr, &hdr_path);
        }
    }

    let (target_pch, tmp_pch, artifact) = if is_clang {
        let p = pch_dir.join("pace_runtime.pch");
        (
            p.clone(),
            pch_dir.join(format!("pace_runtime.pch.tmp.{}", pid)),
            PchArtifact::ClangPchFile(p),
        )
    } else {
        let p = pch_dir.join("pace_runtime.h.gch");
        (
            p.clone(),
            pch_dir.join(format!("pace_runtime.h.gch.tmp.{}", pid)),
            PchArtifact::GccIncludeDir(pch_dir.clone()),
        )
    };

    if !target_pch.is_file() {
        let mut cmd = Command::new(compiler);
        cmd.arg("-fwrapv");
        if release {
            cmd.arg("-O3")
                .arg("-ffunction-sections")
                .arg("-fdata-sections");
        } else {
            cmd.arg("-O0");
        }
        for flag in cflags.split_whitespace() {
            cmd.arg(flag);
        }
        cmd.arg("-x")
            .arg("c-header")
            .arg(&hdr_path)
            .arg("-o")
            .arg(&tmp_pch);
        let ok = cmd.output().map(|o| o.status.success()).unwrap_or(false);
        if !ok {
            let _ = fs::remove_file(&tmp_pch);
            if let Ok(mut guard) = cache.lock() {
                guard.insert(cache_key, None);
            }
            return None;
        }
        let _ = fs::rename(&tmp_pch, &target_pch);
    }

    if let Ok(mut guard) = cache.lock() {
        let stored = match &artifact {
            PchArtifact::GccIncludeDir(p) => PchArtifact::GccIncludeDir(p.clone()),
            PchArtifact::ClangPchFile(p) => PchArtifact::ClangPchFile(p.clone()),
        };
        guard.insert(cache_key, Some(stored));
    }
    Some(artifact)
}

pub(crate) fn normalize_cache_path(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    normalized
        .strip_prefix("./")
        .unwrap_or(&normalized)
        .to_string()
}

pub(crate) fn compute_entry_cache_id(
    file_path: &Path,
    release: bool,
    is_win32: bool,
    dependencies: &std::collections::HashMap<String, PathBuf>,
    workspace_root: Option<&Path>,
) -> String {
    let abs = file_path
        .canonicalize()
        .unwrap_or_else(|_| file_path.to_path_buf());
    let mut h = Sha256::new();
    h.update(normalize_cache_path(&abs.to_string_lossy()).as_bytes());
    h.update([if release { 1 } else { 0 }, if is_win32 { 1 } else { 0 }]);
    let mut deps: Vec<_> = dependencies.iter().collect();
    deps.sort_by(|a, b| a.0.cmp(b.0));
    for (name, path) in deps {
        h.update(name.as_bytes());
        h.update(b"=");
        h.update(normalize_cache_path(&path.to_string_lossy()).as_bytes());
        h.update(b"\n");
    }
    if let Some(root) = workspace_root {
        for manifest in ["pace.toml", "pace.lock"] {
            let p = root.join(manifest);
            if let Ok(bytes) = fs::read(&p) {
                h.update(manifest.as_bytes());
                h.update(bytes.len().to_le_bytes());
                h.update(&bytes);
            }
        }
    }
    hex_digest(h)[..24].to_string()
}

pub(crate) fn compute_disk_files_hash(
    paths: &[String],
    release: bool,
    is_win32: bool,
) -> Option<String> {
    let mut h = Sha256::new();
    h.update(toolchain_cache_prefix().as_bytes());
    h.update([if release { 1 } else { 0 }, if is_win32 { 1 } else { 0 }]);
    for p in paths {
        let bytes = fs::read(p).ok()?;
        h.update(normalize_cache_path(p).as_bytes());
        h.update(bytes.len().to_le_bytes());
        h.update(&bytes);
    }
    Some(hex_digest(h)[..24].to_string())
}

pub(crate) fn try_preparse_cache_hit(
    cache_dir: &Path,
    entry_id: &str,
    release: bool,
    is_win32: bool,
    exe_suffix: &str,
) -> Option<PathBuf> {
    let deps_path = cache_dir.join(format!("{}.deps", entry_id));
    let content = fs::read_to_string(deps_path).ok()?;
    let mut lines = content.lines();
    let compile_key = lines.next()?.strip_prefix("key=")?;
    let expected_disk_hash = lines.next()?.strip_prefix("disk_hash=")?;
    let paths: Vec<String> = lines.map(|s| s.to_string()).collect();
    if paths.is_empty() {
        return None;
    }
    let actual_disk_hash = compute_disk_files_hash(&paths, release, is_win32)?;
    if actual_disk_hash != expected_disk_hash {
        return None;
    }
    let cached_bin = cache_dir.join(format!("{}{}", compile_key, exe_suffix));
    let ok_marker = cache_dir.join(format!("{}.ok", compile_key));
    if cached_bin.is_file() && ok_marker.is_file() {
        Some(cached_bin)
    } else {
        None
    }
}

pub(crate) fn write_preparse_cache_deps(
    cache_dir: &Path,
    entry_id: &str,
    compile_key: &str,
    source_map: &pace_span::SourceMap,
    release: bool,
    is_win32: bool,
) {
    let mut paths: Vec<String> = source_map
        .iter_files()
        .filter(|&(_, p)| Path::new(p).is_file())
        .map(|(_, p)| p.to_string())
        .collect();
    paths.sort();
    paths.dedup();
    let Some(disk_hash) = compute_disk_files_hash(&paths, release, is_win32) else {
        return;
    };
    let mut out = format!("key={}\ndisk_hash={}\n", compile_key, disk_hash);
    for p in paths {
        out.push_str(&p);
        out.push('\n');
    }
    let deps_path = cache_dir.join(format!("{}.deps", entry_id));
    let tmp_path = cache_dir.join(format!("{}.deps.tmp.{}", entry_id, std::process::id()));
    if fs::write(&tmp_path, out).is_ok() {
        let _ = fs::rename(&tmp_path, &deps_path);
    }
}

pub(crate) fn compute_compile_cache_key(
    source_map: &pace_span::SourceMap,
    release: bool,
    is_win32: bool,
) -> String {
    let mut h = Sha256::new();
    h.update(toolchain_cache_prefix().as_bytes());
    h.update([if release { 1 } else { 0 }, if is_win32 { 1 } else { 0 }]);
    let mut files: Vec<_> = source_map.iter_files().collect();
    files.sort_by_key(|(id, _)| id.0);
    for (id, path) in files {
        h.update(normalize_cache_path(path).as_bytes());
        if let Some(src) = source_map.get_source(id) {
            h.update(src.len().to_le_bytes());
            h.update(src.as_bytes());
        }
    }
    hex_digest(h)[..24].to_string()
}
