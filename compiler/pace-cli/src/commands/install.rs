use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::{LockOptions, resolve_package_deps_for_toml};

const INSTALLED_FILE: &str = "installed.json";

#[derive(Debug, Clone, PartialEq, Eq)]
struct InstalledRecord {
    version: String,
    source: String,
    bins: Vec<String>,
}

fn pace_bin_dir() -> Result<PathBuf, String> {
    Ok(pace_pkg::pace_home_dir()?.join("bin"))
}

fn installed_manifest_path() -> Result<PathBuf, String> {
    Ok(pace_pkg::pace_home_dir()?.join(INSTALLED_FILE))
}

fn load_installed(path: &Path) -> BTreeMap<String, InstalledRecord> {
    let Ok(content) = fs::read_to_string(path) else {
        return BTreeMap::new();
    };
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&content) else {
        return BTreeMap::new();
    };
    let Some(Value::Object(pkgs)) = map.get("packages") else {
        return BTreeMap::new();
    };
    let mut out = BTreeMap::new();
    for (name, val) in pkgs {
        let Some(obj) = val.as_object() else {
            continue;
        };
        let version = obj
            .get("version")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let source = obj
            .get("source")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let bins = obj
            .get("bins")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        out.insert(
            name.clone(),
            InstalledRecord {
                version,
                source,
                bins,
            },
        );
    }
    out
}

fn save_installed(path: &Path, records: &BTreeMap<String, InstalledRecord>) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create {}: {}", parent.display(), e))?;
    }
    let mut pkgs = serde_json::Map::new();
    for (name, rec) in records {
        pkgs.insert(
            name.clone(),
            json!({
                "version": rec.version,
                "source": rec.source,
                "bins": rec.bins,
            }),
        );
    }
    let root = Value::Object(serde_json::Map::from_iter([(
        "packages".to_string(),
        Value::Object(pkgs),
    )]));
    let body = serde_json::to_string_pretty(&root)
        .map_err(|e| format!("Failed to serialize {}: {}", INSTALLED_FILE, e))?;
    fs::write(path, format!("{}\n", body))
        .map_err(|e| format!("Failed to write {}: {}", path.display(), e))
}

fn parse_package_spec(spec: &str) -> Result<(String, Option<String>), String> {
    if let Some((name, ver)) = spec.split_once('@') {
        if name.is_empty() || ver.is_empty() {
            return Err(format!("Invalid package specifier '{}'", spec));
        }
        pace_pkg::validate_package_name(name)?;
        Ok((name.to_string(), Some(ver.to_string())))
    } else {
        pace_pkg::validate_package_name(spec)?;
        Ok((spec.to_string(), None))
    }
}

fn exe_filename(name: &str) -> String {
    if cfg!(windows) {
        format!("{}.exe", name)
    } else {
        name.to_string()
    }
}

fn copy_executable(src: &Path, dest: &Path) -> Result<(), String> {
    fs::copy(src, dest).map_err(|e| {
        format!(
            "Failed to install binary '{}' to '{}': {}",
            src.display(),
            dest.display(),
            e
        )
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(dest)
            .map_err(|e| format!("Failed to read permissions on '{}': {}", dest.display(), e))?
            .permissions();
        perms.set_mode(0o755);
        fs::set_permissions(dest, perms).map_err(|e| {
            format!(
                "Failed to set executable bit on '{}': {}",
                dest.display(),
                e
            )
        })?;
    }
    Ok(())
}

fn dir_on_path(dir: &Path) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    let canon_dir = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    std::env::split_paths(&path_var).any(|entry| {
        if entry == dir {
            return true;
        }
        entry
            .canonicalize()
            .map(|c| c == canon_dir)
            .unwrap_or(false)
    })
}

pub async fn execute_install_global(
    package: Option<&str>,
    path: Option<&str>,
    lock_opts: LockOptions,
    force: bool,
    debug: bool,
) -> Result<(), String> {
    let bin_dir = pace_bin_dir()?;
    let manifest_record_path = installed_manifest_path()?;

    let (pkg_root, source_label) = if let Some(local_path) = path {
        let p = PathBuf::from(local_path);
        let canonical = p
            .canonicalize()
            .map_err(|e| format!("Invalid --path '{}': {}", local_path, e))?;
        if !canonical.join("pace.toml").is_file() {
            return Err(format!("No pace.toml found in '{}'", canonical.display()));
        }
        let label = format!("local+{}", canonical.display());
        (canonical, label)
    } else if let Some(spec) = package {
        let (pkg_name, ver_req) = parse_package_spec(spec)?;
        let mut resolver = pace_pkg::resolve::DependencyResolver::new();
        resolver.set_offline(lock_opts.offline || lock_opts.frozen);
        println!("Fetching package metadata for {}...", pkg_name);
        let info = resolver.get_package_info(&pkg_name).await?;
        let sdk_version = pace_pkg::resolve::current_sdk_version();
        let selected = pace_pkg::resolve::select_registry_version(
            &pkg_name,
            &info,
            ver_req.as_deref(),
            &sdk_version,
        )?;
        let cache = pace_pkg::cache::CacheManager::new();
        let sha256 = selected.tarball_sha256.as_deref().unwrap_or("");
        println!("Downloading {} v{}...", pkg_name, selected.version);
        let extracted = cache
            .download_and_extract(&pkg_name, &selected.version, sha256)
            .await?;
        (extracted, "registry".to_string())
    } else {
        let cwd = std::env::current_dir().map_err(|_| "Failed to get current directory")?;
        let manifest_path = pace_pkg::find_manifest(&cwd)
            .ok_or("No pace.toml found; pass a package name or --path <dir>")?;
        let root = manifest_path
            .parent()
            .ok_or("Invalid manifest path")?
            .to_path_buf();
        let canonical = root.canonicalize().unwrap_or(root);
        let label = format!("local+{}", canonical.display());
        (canonical, label)
    };

    let toml = pace_pkg::parse_manifest(&pkg_root.join("pace.toml"))?;
    let bins = toml.resolved_bins(&pkg_root);
    if bins.is_empty() {
        return Err(format!(
            "Package '{}' has no binary targets (declare [[bin]] in pace.toml or add src/main.pace)",
            toml.package.name
        ));
    }

    let mut installed = load_installed(&manifest_record_path);
    for bin in &bins {
        let dest = bin_dir.join(exe_filename(&bin.name));
        if dest.exists() && !force {
            let owned_by_same = installed
                .get(&toml.package.name)
                .is_some_and(|rec| rec.bins.contains(&exe_filename(&bin.name)));
            if !owned_by_same {
                return Err(format!(
                    "Binary '{}' already exists at {} (pass --force to overwrite)",
                    bin.name,
                    dest.display()
                ));
            }
        }
    }

    // Resolve dependencies without touching any project's pace.lock.
    let deps = resolve_package_deps_for_toml(&pkg_root, &toml, false, false, lock_opts).await?;

    let build_dir = pace_driver::cache::pace_temp_dir(&format!(
        "pace-install-{}-{}",
        toml.package.name,
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&build_dir);
    fs::create_dir_all(&build_dir)
        .map_err(|e| format!("Failed to create temporary build directory: {}", e))?;
    let build_dir_cleanup = build_dir.clone();
    let _temp_guard = std::mem::DropGuard::new(build_dir_cleanup, |dir| {
        let _ = fs::remove_dir_all(&dir);
    });

    let release = !debug;
    let mut installed_bins = Vec::with_capacity(bins.len());
    fs::create_dir_all(&bin_dir)
        .map_err(|e| format!("Failed to create {}: {}", bin_dir.display(), e))?;

    for bin in &bins {
        if !bin.path.exists() {
            return Err(format!(
                "Binary target '{}' source file not found: {}",
                bin.name,
                bin.path.display()
            ));
        }
        println!(
            "Compiling {} v{} ({})...",
            bin.name,
            toml.package.version,
            if release { "release" } else { "debug" }
        );
        pace_driver::compile_file(pace_driver::CompileOptions {
            file_path: &bin.path,
            output_dir: &build_dir,
            output_name: &bin.name,
            run: false,
            check_only: false,
            release,
            dependencies: &deps,
            is_lib: false,
            capture_output: false,
            workspace_root: Some(&pkg_root),
            check_target_file: None,
            allow_missing_main: false,
            cache_dir: None,
            run_args: &[],
            emit_c: false,
            json_diagnostics: false,
            apply_fixes: false,
        })?;

        let exe_name = exe_filename(&bin.name);
        let built_bin = build_dir.join(&exe_name);
        let dest_bin = bin_dir.join(&exe_name);
        copy_executable(&built_bin, &dest_bin)?;
        println!("Installed {}", dest_bin.display());
        installed_bins.push(exe_name);
    }

    installed.insert(
        toml.package.name.clone(),
        InstalledRecord {
            version: toml.package.version.clone(),
            source: source_label,
            bins: installed_bins,
        },
    );
    save_installed(&manifest_record_path, &installed)?;

    if !dir_on_path(&bin_dir) {
        println!(
            "\nNote: {} is not in your PATH.\nAdd it with: export PATH=\"{}:$PATH\"",
            bin_dir.display(),
            bin_dir.display()
        );
    }

    Ok(())
}

pub fn execute_uninstall_global(name: &str, json: bool) -> Result<(), String> {
    let bin_dir = pace_bin_dir()?;
    let manifest_record_path = installed_manifest_path()?;
    let mut installed = load_installed(&manifest_record_path);

    let key = if installed.contains_key(name) {
        Some(name.to_string())
    } else {
        let exe = exe_filename(name);
        installed
            .iter()
            .find(|(_, rec)| rec.bins.contains(&exe) || rec.bins.iter().any(|b| b == name))
            .map(|(pkg, _)| pkg.clone())
    };

    let Some(pkg_name) = key else {
        return Err(format!(
            "Package or binary '{}' is not installed globally",
            name
        ));
    };

    let mut removed_bins = Vec::new();
    if let Some(rec) = installed.remove(&pkg_name) {
        for bin in &rec.bins {
            let bin_path = bin_dir.join(bin);
            if bin_path.exists() {
                fs::remove_file(&bin_path)
                    .map_err(|e| format!("Failed to remove '{}': {}", bin_path.display(), e))?;
                removed_bins.push(bin_path.display().to_string());
                if !json {
                    println!("Removed {}", bin_path.display());
                }
            }
        }
    }
    save_installed(&manifest_record_path, &installed)?;
    if json {
        println!(
            "{}",
            json!({
                "ok": true,
                "command": "uninstall",
                "package": pkg_name,
                "removed_bins": removed_bins,
            })
        );
    } else {
        println!("Uninstalled {}", pkg_name);
    }
    Ok(())
}

pub fn execute_list_global() -> Result<(), String> {
    let manifest_record_path = installed_manifest_path()?;
    let installed = load_installed(&manifest_record_path);
    if installed.is_empty() {
        println!("No global Pace binaries installed.");
        return Ok(());
    }
    for (pkg, rec) in installed {
        let bins = rec.bins.join(", ");
        println!("{} v{} ({}) [{}]", pkg, rec.version, bins, rec.source);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_package_spec() {
        assert_eq!(
            parse_package_spec("pace_husk").unwrap(),
            ("pace_husk".to_string(), None)
        );
        assert_eq!(
            parse_package_spec("pace_husk@^0.2.0").unwrap(),
            ("pace_husk".to_string(), Some("^0.2.0".to_string()))
        );
        assert!(parse_package_spec("pace_husk@").is_err());
        assert!(parse_package_spec("@0.1.0").is_err());
    }

    #[test]
    fn test_installed_manifest_roundtrip() {
        let dir = std::env::temp_dir().join(format!("pace_installed_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join(INSTALLED_FILE);

        let mut records = BTreeMap::new();
        records.insert(
            "husk_cli".to_string(),
            InstalledRecord {
                version: "0.1.0".to_string(),
                source: "registry".to_string(),
                bins: vec!["pace-husk".to_string(), "pace-create-husk-app".to_string()],
            },
        );
        save_installed(&path, &records).unwrap();
        let loaded = load_installed(&path);
        assert_eq!(loaded, records);

        let _ = fs::remove_dir_all(&dir);
    }
}
