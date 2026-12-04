use crate::{
    cache::CacheManager,
    find_manifest, pace_home_dir, parse_manifest,
    resolve::{
        DependencyResolver, PaceLock, current_sdk_version, is_sdk_compatible,
        version_req_allows_prerelease,
    },
    semver_req::VersionConstraint,
    validate_package_name,
};
use flate2::Compression;
use flate2::write::GzEncoder;
use reqwest::multipart;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::env;
use std::fs;
use std::path::Path;
use tokio::task::JoinSet;
use toml_edit::{DocumentMut, InlineTable, Item, Value, value};

const MAX_PUBLISH_BYTES: usize = 50 * 1024 * 1024;

#[derive(Debug, Clone)]
struct GitignoreRule {
    negated: bool,
    anchored: bool,
    pattern: String,
}

#[derive(Debug, Serialize)]
struct OutdatedEntry {
    name: String,
    current: String,
    compatible: String,
    latest: String,
}

fn set_dep_version_in_table(
    table: &mut dyn toml_edit::TableLike,
    pkg_name: &str,
    new_ver: &str,
) {
    if let Some(existing) = table.get_mut(pkg_name) {
        if let Some(inline) = existing.as_inline_table_mut() {
            inline.insert("version", new_ver.into());
            return;
        }
        if let Some(subtable) = existing.as_table_mut() {
            subtable.insert("version", value(new_ver));
            return;
        }
    }
    table.insert(pkg_name, value(new_ver));
}

fn upsert_dep_in_doc(
    doc: &mut DocumentMut,
    table_name: &str,
    name: &str,
    ver: Option<&str>,
    path: Option<&str>,
) -> Result<(), String> {
    if !doc.contains_key(table_name) {
        doc[table_name] = toml_edit::table();
    }
    let item = doc
        .get_mut(table_name)
        .ok_or_else(|| format!("Failed to access [{}]", table_name))?;
    let table = item
        .as_table_like_mut()
        .ok_or_else(|| format!("[{}] in pace.toml is not a valid table", table_name))?;

    if let Some(local_path) = path {
        if let Some(existing) = table.get_mut(name) {
            if let Some(inline) = existing.as_inline_table_mut() {
                inline.insert("path", local_path.into());
                if let Some(v) = ver {
                    inline.insert("version", v.into());
                }
                return Ok(());
            }
            if let Some(subtable) = existing.as_table_mut() {
                subtable.insert("path", value(local_path));
                if let Some(v) = ver {
                    subtable.insert("version", value(v));
                }
                return Ok(());
            }
        }
        let mut inline = InlineTable::new();
        if let Some(v) = ver {
            inline.insert("version", v.into());
        }
        inline.insert("path", local_path.into());
        table.insert(name, Item::Value(Value::InlineTable(inline)));
        return Ok(());
    }

    if let Some(v) = ver {
        set_dep_version_in_table(table, name, v);
        return Ok(());
    }

    Err(format!("Either a version or --path is required for '{}'", name))
}

fn remove_dep_from_doc(doc: &mut DocumentMut, table_name: &str, name: &str) -> bool {
    let removed = if let Some(table) = doc.get_mut(table_name).and_then(|i| i.as_table_like_mut()) {
        let was_present = table.remove(name).is_some();
        let is_empty = table.is_empty();
        (was_present, is_empty)
    } else {
        (false, false)
    };
    if removed.1 {
        doc.remove(table_name);
    }
    removed.0
}

/// Prints added, updated, or removed packages between `old_lock` and `new_lock`.
/// Returns `true` if any change was printed.
pub fn print_lock_changes(old_lock: Option<&PaceLock>, new_lock: &PaceLock) -> bool {
    let mut changed = false;
    if let Some(old_lock) = old_lock {
        for (name, new_pkg) in &new_lock.packages {
            if let Some(old_pkg) = old_lock.packages.get(name) {
                if new_pkg.version != old_pkg.version {
                    println!(
                        "    Updating {} v{} -> v{}",
                        name, old_pkg.version, new_pkg.version
                    );
                    changed = true;
                }
            } else {
                println!("      Adding {} v{}", name, new_pkg.version);
                changed = true;
            }
        }
        for name in old_lock.packages.keys() {
            if !new_lock.packages.contains_key(name) {
                println!("    Removing {}", name);
                changed = true;
            }
        }
    } else {
        for (name, new_pkg) in &new_lock.packages {
            println!("      Adding {} v{}", name, new_pkg.version);
            changed = true;
        }
    }
    changed
}

fn print_lock_diff(old_lock: Option<&PaceLock>, new_lock: &PaceLock) {
    if !print_lock_changes(old_lock, new_lock) {
        println!("Dependencies are up to date.");
    }
}

/// Concurrently downloads and extracts all non-local dependencies in `lock`.
pub async fn download_lock_packages(cache: &CacheManager, lock: &PaceLock) -> Result<(), String> {
    download_lock_packages_with_options(cache, lock, false).await
}

/// Downloads or offline-verifies all non-local dependencies in `lock`.
pub async fn download_lock_packages_with_options(
    cache: &CacheManager,
    lock: &PaceLock,
    offline: bool,
) -> Result<(), String> {
    if offline {
        let mut missing = Vec::new();
        for (pkg_name, pkg_info) in &lock.packages {
            if pkg_info
                .source
                .as_deref()
                .is_some_and(|s| s.starts_with("local+"))
            {
                continue;
            }
            let checksum = pkg_info.checksum.as_deref().unwrap_or("");
            if !cache.is_package_cached(pkg_name, &pkg_info.version, checksum) {
                missing.push(format!("{}@{}", pkg_name, pkg_info.version));
            }
        }
        if !missing.is_empty() {
            return Err(format!(
                "Offline mode: missing cached package(s): {}",
                missing.join(", ")
            ));
        }
        return Ok(());
    }

    let mut join_set = JoinSet::new();
    for (pkg_name, pkg_info) in &lock.packages {
        if pkg_info
            .source
            .as_deref()
            .is_some_and(|s| s.starts_with("local+"))
        {
            continue;
        }
        let cache = cache.clone();
        let name = pkg_name.clone();
        let version = pkg_info.version.clone();
        let checksum = pkg_info.checksum.clone().unwrap_or_default();
        join_set.spawn(async move {
            cache
                .download_and_extract(&name, &version, &checksum)
                .await
        });
    }

    while let Some(res) = join_set.join_next().await {
        match res {
            Ok(Ok(_)) => {}
            Ok(Err(e)) => return Err(e),
            Err(e) => return Err(format!("Download task failed: {}", e)),
        }
    }
    Ok(())
}

/// Installs dependencies respecting `pace.lock` (`--locked`, `--frozen`, `--offline`).
pub async fn install_dependencies(locked: bool, frozen: bool, offline: bool) -> Result<(), String> {
    let current_dir = env::current_dir().map_err(|_| "Failed to get current directory")?;
    let manifest_path = find_manifest(&current_dir)
        .ok_or("No pace.toml found in this directory or any parent directory")?;
    let root = manifest_path.parent().ok_or("Invalid manifest path")?;

    let toml = parse_manifest(&manifest_path)?;
    let lockfile_path = root.join("pace.lock");
    let require_lock = locked || frozen;
    let is_offline = offline || frozen;

    let old_lock = if lockfile_path.exists() {
        Some(DependencyResolver::read_lockfile(&lockfile_path)?)
    } else if require_lock {
        return Err(
            "pace.lock not found; cannot run with --locked/--frozen until lockfile exists"
                .to_string(),
        );
    } else {
        None
    };

    let cache = CacheManager::new();
    if let Some(ref existing) = old_lock
        && let Some(fast_lock) = crate::resolve::try_fast_path_lock(&toml, root, existing, &cache)
    {
        print_lock_diff(old_lock.as_ref(), &fast_lock);
        return Ok(());
    }

    let mut resolver = DependencyResolver::new();
    resolver.set_offline(is_offline);
    if let Some(ref lock) = old_lock {
        resolver.load_lock(lock.clone());
    }

    let lock = resolver.resolve_from_dir(&toml, root, true).await?;
    if require_lock
        && let Some(ref existing) = old_lock
        && existing != &lock
    {
        return Err(
            "pace.lock is out of date with pace.toml; run `pace install` or `pace update` without --locked/--frozen"
                .to_string(),
        );
    }

    download_lock_packages_with_options(&cache, &lock, is_offline).await?;

    if !require_lock {
        resolver.write_lockfile(&lockfile_path, &lock)?;
    }

    print_lock_diff(old_lock.as_ref(), &lock);
    Ok(())
}

pub async fn add_dependency(name: &str, version: Option<&str>, dev: bool) -> Result<(), String> {
    add_dependency_with_options(name, version, None, dev, false).await
}

pub async fn add_dependency_with_options(
    name: &str,
    version: Option<&str>,
    path: Option<&str>,
    dev: bool,
    offline: bool,
) -> Result<(), String> {
    validate_package_name(name)?;
    let current_dir = env::current_dir().map_err(|_| "Failed to get current directory")?;
    let manifest_path = find_manifest(&current_dir)
        .ok_or("No pace.toml found in this directory or any parent directory")?;
    let root = manifest_path.parent().ok_or("Invalid manifest path")?;

    let content = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("Failed to read pace.toml: {}", e))?;
    let mut doc = content
        .parse::<DocumentMut>()
        .map_err(|e| format!("Failed to parse pace.toml: {}", e))?;

    let lockfile_path = root.join("pace.lock");
    let mut resolver = DependencyResolver::new();
    resolver.set_offline(offline);
    if lockfile_path.exists()
        && let Ok(old_lock) = DependencyResolver::read_lockfile(&lockfile_path)
    {
        resolver.load_lock(old_lock);
    }

    let sdk_version = current_sdk_version();
    let ver = if let Some(v) = version {
        VersionConstraint::parse(v)?;
        Some(v.to_string())
    } else if path.is_some() {
        None
    } else {
        println!("Fetching latest compatible version of {}...", name);
        let info = resolver.get_package_info(name).await?;
        let mut best: Option<semver::Version> = None;
        let mut sdk_rejected: Option<(String, String)> = None;
        for v_info in &info.version_info {
            if v_info.yanked {
                continue;
            }
            if let Ok(parsed) = semver::Version::parse(&v_info.version)
                && parsed.pre.is_empty()
            {
                if is_sdk_compatible(v_info.sdk.as_deref(), &sdk_version) {
                    if best.as_ref().is_none_or(|b| parsed > *b) {
                        best = Some(parsed);
                    }
                } else if sdk_rejected.is_none() {
                    sdk_rejected = Some((
                        v_info.version.clone(),
                        v_info.sdk.clone().unwrap_or_default(),
                    ));
                }
            }
        }
        if let Some(b) = best {
            Some(format!("^{}", b))
        } else if let Some((ver_str, req_sdk)) = sdk_rejected {
            return Err(format!(
                "No SDK-compatible release found for '{}': v{} requires Pace SDK {}, but current SDK is {}",
                name, ver_str, req_sdk, sdk_version
            ));
        } else {
            return Err(format!(
                "No stable non-yanked release found for '{}' (specify an explicit version or prerelease constraint)",
                name
            ));
        }
    };

    let (table_name, other_table) = if dev {
        ("dev-dependencies", "dependencies")
    } else {
        ("dependencies", "dev-dependencies")
    };
    remove_dep_from_doc(&mut doc, other_table, name);
    upsert_dep_in_doc(&mut doc, table_name, name, ver.as_deref(), path)?;

    let doc_str = doc.to_string();
    let toml: crate::PaceToml = toml::from_str(&doc_str)
        .map_err(|e| format!("Failed to parse updated pace.toml: {}", e))?;

    let lock = resolver
        .resolve_from_dir(&toml, root, true)
        .await
        .map_err(|e| {
            format!(
                "Dependency resolution failed for '{}': {}",
                name, e
            )
        })?;

    let cache = CacheManager::new();
    download_lock_packages_with_options(&cache, &lock, offline).await?;

    fs::write(&manifest_path, doc_str).map_err(|e| format!("Failed to write pace.toml: {}", e))?;
    resolver.write_lockfile(&lockfile_path, &lock)?;

    match (ver, path) {
        (Some(v), Some(p)) => println!("Added {} {} (path: {})", name, v, p),
        (Some(v), None) => println!("Added {} version {}", name, v),
        (None, Some(p)) => println!("Added {} (path: {})", name, p),
        (None, None) => println!("Added {}", name),
    }
    Ok(())
}

pub async fn remove_dependency(name: &str) -> Result<(), String> {
    remove_dependencies(&[name.to_string()]).await
}

pub async fn remove_dependencies(names: &[String]) -> Result<(), String> {
    if names.is_empty() {
        return Err("Specify at least one package name to remove".to_string());
    }
    for name in names {
        validate_package_name(name)?;
    }

    let current_dir = env::current_dir().map_err(|_| "Failed to get current directory")?;
    let manifest_path = find_manifest(&current_dir)
        .ok_or("No pace.toml found in this directory or any parent directory")?;
    let root = manifest_path.parent().ok_or("Invalid manifest path")?;

    let content = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("Failed to read pace.toml: {}", e))?;
    let mut doc = content
        .parse::<DocumentMut>()
        .map_err(|e| format!("Failed to parse pace.toml: {}", e))?;

    let mut missing = Vec::new();
    for name in names {
        let removed =
            remove_dep_from_doc(&mut doc, "dependencies", name)
                | remove_dep_from_doc(&mut doc, "dev-dependencies", name);
        if !removed {
            missing.push(name.as_str());
        }
    }

    if !missing.is_empty() {
        return Err(format!(
            "Package(s) not declared in pace.toml: {}",
            missing.join(", ")
        ));
    }

    let doc_str = doc.to_string();
    let toml: crate::PaceToml = toml::from_str(&doc_str)
        .map_err(|e| format!("Failed to parse updated pace.toml: {}", e))?;

    let lockfile_path = root.join("pace.lock");
    let mut resolver = DependencyResolver::new();
    if lockfile_path.exists()
        && let Ok(old_lock) = DependencyResolver::read_lockfile(&lockfile_path)
    {
        resolver.load_lock(old_lock);
    }

    let lock = resolver
        .resolve_from_dir(&toml, root, true)
        .await
        .map_err(|e| format!("Dependency resolution failed after removal: {}", e))?;

    let cache = CacheManager::new();
    download_lock_packages(&cache, &lock).await?;

    fs::write(&manifest_path, doc_str).map_err(|e| format!("Failed to write pace.toml: {}", e))?;
    resolver.write_lockfile(&lockfile_path, &lock)?;

    println!("Removed {}", names.join(", "));
    Ok(())
}

pub fn clean(cache: bool) -> Result<(), String> {
    if cache {
        let pace_dir = pace_home_dir()?;
        let cache_dir = pace_dir.join("cache");
        if cache_dir.exists() {
            fs::remove_dir_all(&cache_dir)
                .map_err(|e| format!("Failed to clean cache directory: {}", e))?;
            println!("Cleaned global cache at {}", cache_dir.display());
        } else {
            println!("Global cache is already empty.");
        }
    }

    let current_dir = env::current_dir().map_err(|_| "Failed to get current directory")?;
    if let Some(manifest_path) = find_manifest(&current_dir) {
        let root = manifest_path.parent().ok_or("Invalid manifest path")?;
        let mut cleaned_any = false;
        for dir_name in ["build", "target"] {
            let dir = root.join(dir_name);
            if dir.exists() {
                fs::remove_dir_all(&dir)
                    .map_err(|e| format!("Failed to clean {} directory: {}", dir_name, e))?;
                println!("Cleaned {} directory at {}", dir_name, dir.display());
                cleaned_any = true;
            }
        }
        if !cleaned_any {
            println!("Build directory is already empty.");
        }
    } else if !cache {
        return Err("No pace.toml found in this directory or any parent directory".to_string());
    }

    Ok(())
}

pub async fn update_dependencies(latest: bool) -> Result<(), String> {
    update_dependencies_with_options(None, latest).await
}

pub async fn update_dependencies_with_options(
    target_pkg: Option<&str>,
    latest: bool,
) -> Result<(), String> {
    if let Some(pkg) = target_pkg {
        validate_package_name(pkg)?;
    }

    let current_dir = env::current_dir().map_err(|_| "Failed to get current directory")?;
    let manifest_path = find_manifest(&current_dir)
        .ok_or("No pace.toml found in this directory or any parent directory")?;
    let root = manifest_path.parent().ok_or("Invalid manifest path")?;

    let mut toml = parse_manifest(&manifest_path)?;
    if let Some(pkg) = target_pkg
        && !toml.dependencies.contains_key(pkg)
        && !toml.dev_dependencies.contains_key(pkg)
    {
        return Err(format!(
            "Package '{}' is not declared in [dependencies] or [dev-dependencies]",
            pkg
        ));
    }

    let lockfile_path = root.join("pace.lock");
    let old_lock = if lockfile_path.exists() {
        DependencyResolver::read_lockfile(&lockfile_path).ok()
    } else {
        None
    };

    let mut resolver = DependencyResolver::new();
    if target_pkg.is_some()
        && let Some(ref lock) = old_lock
    {
        resolver.load_lock(lock.clone());
    }

    if latest {
        let clear_matching = |deps: &mut HashMap<String, crate::Dependency>| {
            for (name, dep) in deps.iter_mut() {
                if target_pkg.is_some_and(|t| t != name) {
                    continue;
                }
                if let crate::Dependency::Version(_) = dep {
                    *dep = crate::Dependency::Version("*".to_string());
                } else if let crate::Dependency::Detailed { version, path } = dep
                    && path.is_none()
                {
                    *version = Some("*".to_string());
                }
            }
        };
        clear_matching(&mut toml.dependencies);
        clear_matching(&mut toml.dev_dependencies);
    }

    let lock = resolver.resolve_for_update(&toml, root, target_pkg).await?;

    let cache = CacheManager::new();
    download_lock_packages(&cache, &lock).await?;

    if latest {
        let content = fs::read_to_string(&manifest_path)
            .map_err(|e| format!("Failed to read pace.toml: {}", e))?;
        let mut doc = content
            .parse::<DocumentMut>()
            .map_err(|e| format!("Failed to parse pace.toml: {}", e))?;

        for table_key in ["dependencies", "dev-dependencies"] {
            if let Some(table) = doc.get_mut(table_key).and_then(|t| t.as_table_like_mut()) {
                let keys: Vec<String> = table.iter().map(|(k, _)| k.to_string()).collect();
                for pkg_name in keys {
                    if target_pkg.is_some_and(|t| t != pkg_name) {
                        continue;
                    }
                    if let Some(pkg_info) = lock.packages.get(&pkg_name) {
                        if pkg_info
                            .source
                            .as_deref()
                            .is_some_and(|s| s.starts_with("local+"))
                        {
                            continue;
                        }
                        set_dep_version_in_table(
                            table,
                            &pkg_name,
                            &format!("^{}", pkg_info.version),
                        );
                    }
                }
            }
        }
        fs::write(&manifest_path, doc.to_string())
            .map_err(|e| format!("Failed to write pace.toml: {}", e))?;
    }

    resolver.write_lockfile(&lockfile_path, &lock)?;
    print_lock_diff(old_lock.as_ref(), &lock);
    Ok(())
}

pub async fn list_outdated() -> Result<(), String> {
    list_outdated_with_options(false, false).await
}

pub async fn list_outdated_with_options(json: bool, exit_code: bool) -> Result<(), String> {
    let current_dir = env::current_dir().map_err(|_| "Failed to get current directory")?;
    let manifest_path = find_manifest(&current_dir)
        .ok_or("No pace.toml found in this directory or any parent directory")?;

    let root = manifest_path.parent().ok_or("Invalid manifest path")?;
    let toml = parse_manifest(&manifest_path)?;
    let lockfile_path = root.join("pace.lock");

    // If lockfile is absent, fall back to resolving against registry so un-locked projects work too
    let lock = if lockfile_path.exists() {
        DependencyResolver::read_lockfile(&lockfile_path)?
    } else {
        let mut r = DependencyResolver::new();
        r.resolve_from_dir(&toml, root, true).await?
    };

    let mut constraints_map: HashMap<String, Vec<String>> = HashMap::new();
    for (pkg_name, dep) in toml.dependencies.iter().chain(toml.dev_dependencies.iter()) {
        if dep.path().is_none() {
            constraints_map
                .entry(pkg_name.clone())
                .or_default()
                .push(dep.version().unwrap_or("*").to_string());
        }
    }

    let mut queries = BTreeMap::new();
    for (pkg_name, locked_pkg) in &lock.packages {
        if locked_pkg
            .source
            .as_deref()
            .is_some_and(|s| s.starts_with("local+"))
        {
            continue;
        }
        queries.insert(pkg_name.clone(), locked_pkg.version.clone());
    }

    let mut join_set = JoinSet::new();
    for pkg_name in queries.keys() {
        let name = pkg_name.clone();
        join_set.spawn(async move {
            let mut r = DependencyResolver::new();
            let info_res = r.get_package_info(&name).await;
            (name, info_res)
        });
    }

    let mut fetched = BTreeMap::new();
    let mut fetch_errors = Vec::new();
    while let Some(res) = join_set.join_next().await {
        match res {
            Ok((name, Ok(info))) => {
                fetched.insert(name, info);
            }
            Ok((name, Err(err))) => fetch_errors.push(format!("{}: {}", name, err)),
            Err(e) => fetch_errors.push(e.to_string()),
        }
    }

    // Collect transitive dependency constraints from the currently locked versions' metadata
    for (pkg_name, locked_ver_str) in &queries {
        if let Some(info) = fetched.get(pkg_name)
            && let Some(ver_info) = info
                .version_info
                .iter()
                .find(|v| v.version == *locked_ver_str)
        {
            for (sub_name, sub_req) in &ver_info.dependencies {
                constraints_map
                    .entry(sub_name.clone())
                    .or_default()
                    .push(sub_req.clone());
            }
        }
    }

    let sdk_version = current_sdk_version();
    let mut entries = Vec::new();

    for (pkg_name, locked_ver_str) in &queries {
        let Some(info) = fetched.get(pkg_name) else {
            continue;
        };
        let Ok(locked_ver) = semver::Version::parse(locked_ver_str) else {
            continue;
        };

        let parsed_reqs: Vec<VersionConstraint> = constraints_map
            .get(pkg_name)
            .map(|list| {
                list.iter()
                    .filter_map(|s| VersionConstraint::parse(s).ok())
                    .collect()
            })
            .unwrap_or_default();

        let allow_pre = !locked_ver.pre.is_empty()
            || parsed_reqs
                .iter()
                .any(|r| version_req_allows_prerelease(Some(r)));

        let mut highest_ver: Option<semver::Version> = None;
        let mut highest_compatible_ver: Option<semver::Version> = None;

        for v_info in &info.version_info {
            if v_info.yanked {
                continue;
            }
            let Ok(ver) = semver::Version::parse(&v_info.version) else {
                continue;
            };
            if !ver.pre.is_empty() && !allow_pre {
                continue;
            }
            if highest_ver.as_ref().is_none_or(|hv| ver > *hv) {
                highest_ver = Some(ver.clone());
            }
            let matches_all = if parsed_reqs.is_empty() {
                true
            } else {
                parsed_reqs.iter().all(|req| req.matches(&ver))
            };
            if matches_all
                && is_sdk_compatible(v_info.sdk.as_deref(), &sdk_version)
                && highest_compatible_ver.as_ref().is_none_or(|hv| ver > *hv)
            {
                highest_compatible_ver = Some(ver);
            }
        }

        if let Some(latest_ver) = highest_ver
            && latest_ver > locked_ver
        {
            let compatible = match highest_compatible_ver {
                Some(ref cv) if *cv > locked_ver => cv.to_string(),
                _ => "-".to_string(),
            };
            entries.push(OutdatedEntry {
                name: pkg_name.clone(),
                current: locked_ver_str.clone(),
                compatible,
                latest: latest_ver.to_string(),
            });
        }
    }

    if !fetch_errors.is_empty() {
        return Err(format!(
            "Failed to check some packages:\n{}",
            fetch_errors.join("\n")
        ));
    }

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&entries).unwrap_or_else(|_| "[]".to_string())
        );
    } else if entries.is_empty() {
        println!("Everything is up to date.");
    } else {
        println!(
            "{:<20} {:<15} {:<15} {:<15}",
            "Package", "Current", "Update", "Latest"
        );
        println!("{:-<20} {:-<15} {:-<15} {:-<15}", "", "", "", "");
        for entry in &entries {
            println!(
                "{:<20} {:<15} {:<15} {:<15}",
                entry.name, entry.current, entry.compatible, entry.latest
            );
        }
    }

    if exit_code && !entries.is_empty() {
        return Err(format!("{} outdated package(s) found", entries.len()));
    }

    Ok(())
}

pub fn login(token: &str) -> Result<(), String> {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return Err("Authentication token cannot be empty".to_string());
    }
    let pace_dir = pace_home_dir()?;
    if !pace_dir.exists() {
        fs::create_dir_all(&pace_dir)
            .map_err(|e| format!("Failed to create .pace dir: {}", e))?;
    }
    let creds_path = pace_dir.join("credentials.toml");
    let content = format!("token = \"{}\"\n", trimmed.replace('"', "\\\""));

    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(&creds_path)
            .map_err(|e| format!("Failed to write credentials: {}", e))?;
        f.write_all(content.as_bytes())
            .map_err(|e| format!("Failed to write credentials: {}", e))?;
    }
    #[cfg(not(unix))]
    {
        fs::write(&creds_path, content)
            .map_err(|e| format!("Failed to write credentials: {}", e))?;
    }

    println!("Credentials saved to {}", creds_path.display());
    Ok(())
}

fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let mut dp = vec![vec![false; t.len() + 1]; p.len() + 1];
    dp[0][0] = true;
    for i in 1..=p.len() {
        if p[i - 1] == '*' {
            dp[i][0] = dp[i - 1][0];
        }
    }
    for i in 1..=p.len() {
        for j in 1..=t.len() {
            if p[i - 1] == '*' {
                dp[i][j] = dp[i - 1][j] || dp[i][j - 1];
            } else if p[i - 1] == '?' || p[i - 1] == t[j - 1] {
                dp[i][j] = dp[i - 1][j - 1];
            }
        }
    }
    dp[p.len()][t.len()]
}

fn parse_gitignore_rules(lines: &[String]) -> Vec<GitignoreRule> {
    let mut rules = Vec::new();
    for raw in lines {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let (negated, rest) = if let Some(stripped) = trimmed.strip_prefix('!') {
            (true, stripped.trim_start())
        } else {
            (false, trimmed)
        };
        let anchored = rest.starts_with('/');
        let pat = rest.trim_matches('/').to_string();
        if pat.is_empty() {
            continue;
        }
        rules.push(GitignoreRule {
            negated,
            anchored,
            pattern: pat,
        });
    }
    rules
}

fn rule_matches(rule: &GitignoreRule, name: &str, rel_norm: &str) -> bool {
    let pat = rule.pattern.as_str();
    if let Some(sub) = pat.strip_prefix("**/") {
        return rule_matches(
            &GitignoreRule {
                negated: rule.negated,
                anchored: false,
                pattern: sub.to_string(),
            },
            name,
            rel_norm,
        );
    }

    if rule.anchored || pat.contains('/') {
        return glob_match(pat, rel_norm)
            || rel_norm.starts_with(&format!("{}/", pat.trim_end_matches("/*")));
    }

    if pat.contains('*') || pat.contains('?') {
        return glob_match(pat, name) || glob_match(pat, rel_norm);
    }

    rel_norm == pat || name == pat || rel_norm.starts_with(&format!("{}/", pat))
}

fn is_ignored_path(name: &str, relative: &Path, patterns: &[String]) -> bool {
    let rel_norm = relative.to_string_lossy().replace('\\', "/");
    let rules = parse_gitignore_rules(patterns);
    let mut ignored = false;
    for rule in &rules {
        if rule_matches(rule, name, &rel_norm) {
            ignored = !rule.negated;
        }
    }
    ignored
}

fn changelog_has_version(changelog: &str, version: &str) -> bool {
    changelog.lines().any(|line| {
        let trimmed = line.trim();
        if !trimmed.starts_with('#') {
            return false;
        }
        let body = trimmed.trim_start_matches('#').trim();
        let token = body.split_whitespace().next().unwrap_or("");
        let cleaned = token
            .trim_start_matches('[')
            .trim_end_matches(']')
            .trim_start_matches('v');
        cleaned == version
    })
}

fn build_package_tarball(root: &Path, gitignore_patterns: &[String]) -> Result<(Vec<u8>, usize), String> {
    let mut tar_bytes = Vec::new();
    let mut file_count = 0usize;
    {
        let enc = GzEncoder::new(&mut tar_bytes, Compression::default());
        let mut tar = tar::Builder::new(enc);

        let walker = walkdir::WalkDir::new(root).follow_links(false).into_iter();
        for entry in walker.filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            if e.path_is_symlink() {
                return false;
            }
            let name = e.file_name().to_string_lossy();
            let rel_norm = e
                .path()
                .strip_prefix(root)
                .map(|r| r.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            if name == ".git"
                || name == ".pace"
                || name == "pace.lock"
                || name == ".env"
                || name.starts_with(".env.")
                || rel_norm == "target"
                || rel_norm == "build"
            {
                return false;
            }
            if let Ok(rel) = e.path().strip_prefix(root)
                && is_ignored_path(&name, rel, gitignore_patterns)
            {
                return false;
            }
            true
        }) {
            let entry = entry.map_err(|e| e.to_string())?;
            if entry.depth() == 0 || entry.path_is_symlink() {
                continue;
            }
            let path = entry.path();
            let relative = path.strip_prefix(root).map_err(|e| e.to_string())?;
            let ftype = entry.file_type();
            if ftype.is_file() {
                tar.append_path_with_name(path, relative)
                    .map_err(|e| format!("Failed to add to tarball: {}", e))?;
                file_count += 1;
            } else if ftype.is_dir() {
                tar.append_dir(relative, path)
                    .map_err(|e| format!("Failed to add directory to tarball: {}", e))?;
            }
        }

        let mut enc = tar
            .into_inner()
            .map_err(|e| format!("Failed to finish tar: {}", e))?;
        enc.try_finish()
            .map_err(|e| format!("Failed to finish gzip: {}", e))?;
    }
    Ok((tar_bytes, file_count))
}

pub async fn publish() -> Result<(), String> {
    publish_with_options(false).await
}

pub async fn publish_with_options(dry_run: bool) -> Result<(), String> {
    let current_dir = env::current_dir().map_err(|_| "Failed to get current directory")?;
    let manifest_path = find_manifest(&current_dir)
        .ok_or("No pace.toml found in this directory or any parent directory")?;

    let root = manifest_path.parent().ok_or("Invalid manifest path")?;
    let toml = parse_manifest(&manifest_path)?;

    validate_package_name(&toml.package.name)?;
    semver::Version::parse(&toml.package.version).map_err(|e| {
        format!(
            "Invalid package version '{}' in pace.toml: {}",
            toml.package.version, e
        )
    })?;
    VersionConstraint::parse(&toml.environment.sdk).map_err(|e| {
        format!(
            "Invalid SDK requirement '{}' in pace.toml: {}",
            toml.environment.sdk, e
        )
    })?;

    for (dep_name, dep) in toml.dependencies.iter().chain(toml.dev_dependencies.iter()) {
        if dep.path().is_some() {
            return Err(format!(
                "Cannot publish package with local path dependency '{}'",
                dep_name
            ));
        }
        if let Some(ver_req) = dep.version() {
            VersionConstraint::parse(ver_req).map_err(|e| {
                format!(
                    "Invalid version constraint '{}' for dependency '{}': {}",
                    ver_req, dep_name, e
                )
            })?;
        }
    }

    if !root.join("src/lib.pace").is_file() && !root.join("src/main.pace").is_file() {
        return Err("Cannot publish package: missing src/lib.pace or src/main.pace".to_string());
    }

    let changelog_path = root.join("CHANGELOG.md");
    if !changelog_path.exists() {
        return Err(format!(
            "CHANGELOG.md not found. Please document version {} in CHANGELOG.md before publishing.",
            toml.package.version
        ));
    }
    let changelog = fs::read_to_string(&changelog_path)
        .map_err(|e| format!("Failed to read CHANGELOG.md: {}", e))?;
    if !changelog_has_version(&changelog, &toml.package.version) {
        return Err(format!(
            "Version {} is not documented in CHANGELOG.md. Add a heading for {} (e.g. `## [{}]`) before publishing.",
            toml.package.version, toml.package.version, toml.package.version
        ));
    }

    let mut gitignore_patterns: Vec<String> = vec![
        ".env".to_string(),
        ".env.*".to_string(),
        ".DS_Store".to_string(),
    ];
    let gitignore_path = root.join(".gitignore");
    if gitignore_path.exists()
        && let Ok(content) = fs::read_to_string(&gitignore_path)
    {
        for line in content.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() && !trimmed.starts_with('#') {
                gitignore_patterns.push(trimmed.trim_end_matches('/').to_string());
            }
        }
    }

    let root_owned = root.to_path_buf();
    let (tarball_bytes, file_count) = tokio::task::spawn_blocking(move || {
        build_package_tarball(&root_owned, &gitignore_patterns)
    })
    .await
    .map_err(|e| format!("Tarball task failed: {}", e))??;

    if tarball_bytes.is_empty() || file_count == 0 {
        return Err("Package tarball would contain 0 files".to_string());
    }
    if tarball_bytes.len() > MAX_PUBLISH_BYTES {
        return Err(format!(
            "Package tarball is too large ({} bytes, max 50MB)",
            tarball_bytes.len()
        ));
    }

    let manifest_json = serde_json::to_string(&toml).map_err(|e| e.to_string())?;
    let readme = match fs::read_to_string(root.join("README.md")) {
        Ok(r) => r,
        Err(_) => {
            eprintln!("warning: README.md not found; publishing without README");
            String::new()
        }
    };

    if dry_run {
        println!(
            "Dry run passed for {} v{} ({} files, {:.1} KB compressed). Package ready and was NOT published.",
            toml.package.name,
            toml.package.version,
            file_count,
            tarball_bytes.len() as f64 / 1024.0
        );
        return Ok(());
    }

    let token = env::var("PACE_TOKEN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let pace_dir = pace_home_dir().ok()?;
            let creds_path = pace_dir.join("credentials.toml");
            if !creds_path.exists() {
                return None;
            }
            let content = fs::read_to_string(&creds_path).ok()?;
            let doc = content.parse::<toml_edit::DocumentMut>().ok()?;
            doc.get("token")
                .and_then(|t| t.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .ok_or_else(|| {
            "PACE_TOKEN environment variable is empty/not set and no valid credentials found"
                .to_string()
        })?;

    let description = toml.package.description.unwrap_or_default();

    let registry_url = env::var("PACE_REGISTRY_URL")
        .unwrap_or_else(|_| "https://pace-registry.pace-lang.workers.dev/api/packages".to_string());
    let url = format!("{}/{}/publish", registry_url, toml.package.name);

    let form = multipart::Form::new()
        .text("version", toml.package.version.clone())
        .text("description", description)
        .text("manifest", manifest_json)
        .text("readme", readme)
        .text("changelog", changelog)
        .part(
            "tarball",
            multipart::Part::bytes(tarball_bytes)
                .file_name("package.tar.gz")
                .mime_str("application/gzip")
                .map_err(|e| format!("Failed to set mime string: {}", e))?,
        );

    let client = crate::resolve::build_http_client();
    let res = client
        .post(&url)
        .header("Authorization", format!("Bearer {}", token))
        .multipart(form)
        .send()
        .await
        .map_err(|e| format!("Failed to send publish request: {}", e))?;

    if res.status().is_success() {
        println!(
            "Successfully published {} v{}",
            toml.package.name, toml.package.version
        );
        Ok(())
    } else {
        let text = res.text().await.unwrap_or_default();
        Err(format!("Failed to publish: {}", text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn test_is_ignored_path_and_negations() {
        let patterns = vec![
            ".env".to_string(),
            ".env.*".to_string(),
            "*.secret".to_string(),
            "!public.secret".to_string(),
            "private/*".to_string(),
            "/root_only".to_string(),
            "target".to_string(),
            "docs/*.draft".to_string(),
        ];

        assert!(is_ignored_path(".env", Path::new(".env"), &patterns));
        assert!(is_ignored_path(
            ".env.local",
            Path::new(".env.local"),
            &patterns
        ));
        assert!(is_ignored_path(
            "keys.secret",
            Path::new("config/keys.secret"),
            &patterns
        ));
        assert!(!is_ignored_path(
            "public.secret",
            Path::new("public.secret"),
            &patterns
        ));
        assert!(is_ignored_path(
            "auth.pace",
            Path::new("private/auth.pace"),
            &patterns
        ));
        assert!(is_ignored_path(
            "intro.draft",
            Path::new("docs/intro.draft"),
            &patterns
        ));
        assert!(!is_ignored_path(
            "private_notes.txt",
            Path::new("private_notes.txt"),
            &patterns
        ));
        assert!(is_ignored_path("root_only", Path::new("root_only"), &patterns));
        assert!(!is_ignored_path(
            "root_only",
            Path::new("src/root_only"),
            &patterns
        ));
        assert!(is_ignored_path("target", Path::new("target"), &patterns));

        assert!(!is_ignored_path(
            "main.pace",
            Path::new("src/main.pace"),
            &patterns
        ));
        assert!(!is_ignored_path(
            "pace.toml",
            Path::new("pace.toml"),
            &patterns
        ));
    }

    #[test]
    fn test_changelog_has_version() {
        let log = "# Changelog\n\n## [0.2.0] - 2026-11-29\n- Added feature\n## v0.1.0\n";
        assert!(changelog_has_version(log, "0.2.0"));
        assert!(changelog_has_version(log, "0.1.0"));
        assert!(!changelog_has_version("## [0.2.0-rc.1]\n", "0.2.0"));
        assert!(!changelog_has_version("## [10.2.0]\n", "0.2.0"));
    }

    #[test]
    fn test_update_detailed_dependency_preserves_table() {
        let raw = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\nfoo = { version = \"^0.1.0\", path = \"../foo\" }\n";
        let mut doc = raw.parse::<DocumentMut>().unwrap();
        upsert_dep_in_doc(&mut doc, "dependencies", "foo", Some("^0.2.0"), Some("../foo")).unwrap();
        let parsed: crate::PaceToml = toml::from_str(&doc.to_string()).unwrap();
        match &parsed.dependencies["foo"] {
            crate::Dependency::Detailed { version, path } => {
                assert_eq!(version.as_deref(), Some("^0.2.0"));
                assert_eq!(path.as_deref(), Some("../foo"));
            }
            _ => panic!("Expected detailed dependency table to be preserved"),
        }
    }

    #[test]
    fn test_remove_dep_cleans_empty_table() {
        let raw = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\nfoo = \"^0.1.0\"\n";
        let mut doc = raw.parse::<DocumentMut>().unwrap();
        assert!(remove_dep_from_doc(&mut doc, "dependencies", "foo"));
        assert!(!doc.contains_key("dependencies"));
    }

    #[test]
    fn test_login_rejects_empty_token() {
        assert!(login("").is_err());
        assert!(login("   ").is_err());
    }
}
