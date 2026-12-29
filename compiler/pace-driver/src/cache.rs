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

/// Returns a temporary working directory under `pace_cache_root()/tmp/<name>`,
/// avoiding constrained `/tmp` `tmpfs` mounts during compilation and linking.
pub fn pace_temp_dir(name: &str) -> PathBuf {
    pace_cache_root().join("tmp").join(name)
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
    if release {
        h.update(b"|no-unwind");
    }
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
                .arg("-fdata-sections")
                .arg("-fno-asynchronous-unwind-tables")
                .arg("-fno-unwind-tables");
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
        touch_mtime(&cached_bin);
        Some(cached_bin)
    } else {
        None
    }
}

pub(crate) fn touch_mtime(path: &Path) {
    if let Ok(file) = fs::OpenOptions::new().write(true).open(path) {
        let _ = file.set_modified(std::time::SystemTime::now());
    }
}

/// Throttled wrapper around [`prune_dir_lru`] that skips re-scanning the same
/// directory within a 30-second window per process so multi-file `pace test`
/// runs prune at most once per suite instead of after every dirty compile.
pub(crate) fn prune_dir_lru_throttled(
    dir: &Path,
    max_files: usize,
    max_bytes: u64,
    remove_ok_marker: bool,
    protected: Option<&Path>,
) {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    const COOLDOWN: Duration = Duration::from_secs(30);
    static LAST_PRUNED: OnceLock<Mutex<HashMap<PathBuf, Instant>>> = OnceLock::new();

    let key = dir.to_path_buf();
    let now = Instant::now();
    {
        let mut map = LAST_PRUNED
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(prev) = map.get(&key)
            && now.duration_since(*prev) < COOLDOWN
        {
            return;
        }
        map.insert(key, now);
    }

    prune_dir_lru(dir, max_files, max_bytes, remove_ok_marker, protected);
}

/// Evicts least-recently-used entries in `dir` once file count exceeds `max_files`
/// or total size exceeds `max_bytes`.
///
/// When `protected` is `Some(path)`, that file will not be evicted.
/// When `remove_ok_marker` is true, companion `.ok` markers are removed alongside
/// evicted binaries, and orphaned `.deps` files whose target binary no longer
/// exists are cleaned up.
pub(crate) fn prune_dir_lru(
    dir: &Path,
    max_files: usize,
    max_bytes: u64,
    remove_ok_marker: bool,
    protected: Option<&Path>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(PathBuf, u64, std::time::SystemTime)> = Vec::new();
    let mut deps_files: Vec<PathBuf> = Vec::new();
    let mut total_bytes = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with(".tmp.") || name_str.contains(".tmp.") {
            continue;
        }
        if remove_ok_marker && name_str.ends_with(".ok") {
            continue;
        }
        if remove_ok_marker && name_str.ends_with(".deps") {
            deps_files.push(path);
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let len = meta.len();
        let mtime = meta.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        total_bytes = total_bytes.saturating_add(len);
        files.push((path, len, mtime));
    }
    if files.len() > max_files || total_bytes > max_bytes {
        files.sort_by_key(|(_, _, mtime)| *mtime);
        let mut count = files.len();
        for (path, len, _) in files {
            if count <= max_files && total_bytes <= max_bytes {
                break;
            }
            if protected.is_some_and(|p| p == path) {
                continue;
            }
            if fs::remove_file(&path).is_ok() {
                count = count.saturating_sub(1);
                total_bytes = total_bytes.saturating_sub(len);
                if remove_ok_marker && let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    let _ = fs::remove_file(dir.join(format!("{}.ok", stem)));
                }
            }
        }
    }

    if remove_ok_marker {
        for deps_path in deps_files {
            let Ok(content) = fs::read_to_string(&deps_path) else {
                continue;
            };
            let Some(compile_key) = content.lines().next().and_then(|l| l.strip_prefix("key="))
            else {
                let _ = fs::remove_file(&deps_path);
                continue;
            };
            let has_bin = dir.join(compile_key).is_file()
                || dir.join(format!("{}.exe", compile_key)).is_file();
            if !has_bin {
                let _ = fs::remove_file(&deps_path);
            }
        }
    }
}

pub(crate) fn write_preparse_cache_deps(
    cache_dir: &Path,
    entry_id: &str,
    compile_key: &str,
    source_map: &pace_span::SourceMap,
    embedded_files: &[PathBuf],
    release: bool,
    is_win32: bool,
) {
    let mut paths: Vec<String> = source_map
        .iter_files()
        .filter(|&(_, p)| Path::new(p).is_file())
        .map(|(_, p)| p.to_string())
        .collect();
    for emb in embedded_files {
        if emb.is_file() {
            paths.push(emb.to_string_lossy().to_string());
        }
    }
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

pub(crate) fn source_map_may_have_includes(source_map: &pace_span::SourceMap) -> bool {
    source_map.iter_files().any(|(id, _)| {
        source_map
            .get_source(id)
            .is_some_and(|src| src.contains("includeString") || src.contains("includeBytes"))
    })
}

pub(crate) fn compute_compile_cache_key(
    source_map: &pace_span::SourceMap,
    release: bool,
    is_win32: bool,
) -> String {
    compute_compile_cache_key_with_embedded(source_map, &[], release, is_win32)
}

pub(crate) fn compute_compile_cache_key_with_embedded(
    source_map: &pace_span::SourceMap,
    embedded_files: &[PathBuf],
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
    let mut emb_sorted: Vec<&PathBuf> = embedded_files.iter().collect();
    emb_sorted.sort();
    for emb in emb_sorted {
        h.update(normalize_cache_path(&emb.to_string_lossy()).as_bytes());
        if let Ok(bytes) = fs::read(emb) {
            h.update(bytes.len().to_le_bytes());
            h.update(&bytes);
        }
    }
    hex_digest(h)[..24].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_prune_bin_cache_evicts_oldest_with_ok_marker() {
        let base = std::env::temp_dir().join(format!("pace-bin-prune-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        let old_bin = base.join("old_key");
        let old_ok = base.join("old_key.ok");
        fs::write(&old_bin, b"old").unwrap();
        fs::write(&old_ok, b"").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));

        let mid_bin = base.join("mid_key");
        let mid_ok = base.join("mid_key.ok");
        fs::write(&mid_bin, b"mid").unwrap();
        fs::write(&mid_ok, b"").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));

        let new_bin = base.join("new_key");
        let new_ok = base.join("new_key.ok");
        fs::write(&new_bin, b"new").unwrap();
        fs::write(&new_ok, b"").unwrap();

        // Touch old_bin so mid_bin becomes the least-recently-used entry.
        touch_mtime(&old_bin);
        prune_dir_lru(&base, 2, 1024 * 1024, true, None);

        assert!(old_bin.is_file() && old_ok.is_file());
        assert!(!mid_bin.is_file() && !mid_ok.is_file());
        assert!(new_bin.is_file() && new_ok.is_file());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_prune_dir_lru_protects_target_and_cleans_orphaned_deps() {
        let base =
            std::env::temp_dir().join(format!("pace_prune_deps_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let protected = base.join("key_old");
        let mid = base.join("key_mid");
        let newer = base.join("key_new");
        fs::write(&protected, b"1").unwrap();
        fs::write(base.join("key_old.ok"), b"").unwrap();
        fs::write(base.join("entry_old.deps"), b"key=key_old\ndisk_hash=abc\n").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&mid, b"2").unwrap();
        fs::write(base.join("key_mid.ok"), b"").unwrap();
        fs::write(base.join("entry_mid.deps"), b"key=key_mid\ndisk_hash=def\n").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&newer, b"3").unwrap();
        fs::write(base.join("key_new.ok"), b"").unwrap();
        fs::write(base.join("entry_new.deps"), b"key=key_new\ndisk_hash=ghi\n").unwrap();
        fs::write(
            base.join("orphan.deps"),
            b"key=missing_key\ndisk_hash=xyz\n",
        )
        .unwrap();

        prune_dir_lru(&base, 2, 1024 * 1024, true, Some(&protected));

        assert!(protected.exists(), "protected binary must not be evicted");
        assert!(base.join("entry_old.deps").exists());
        assert!(!mid.exists(), "unprotected older binary should be evicted");
        assert!(!base.join("key_mid.ok").exists());
        assert!(
            !base.join("entry_mid.deps").exists(),
            "evicted binary .deps should be removed"
        );
        assert!(newer.exists());
        assert!(base.join("entry_new.deps").exists());
        assert!(
            !base.join("orphan.deps").exists(),
            "orphaned .deps should be removed"
        );
        let _ = fs::remove_dir_all(&base);
    }
}
