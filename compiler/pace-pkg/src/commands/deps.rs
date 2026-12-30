use crate::{
    cache::CacheManager,
    find_manifest, pace_home_dir, parse_manifest,
    resolve::{
        DependencyResolver, PaceLock, current_sdk_version, ensure_dep_sdk_compatible,
        is_sdk_compatible,
    },
    semver_req::VersionConstraint,
    validate_package_name,
};
use std::collections::HashMap;
use std::env;
use std::fs;
use tokio::task::JoinSet;
use toml_edit::{DocumentMut, InlineTable, Item, Value, value};

fn set_dep_version_in_table(table: &mut dyn toml_edit::TableLike, pkg_name: &str, new_ver: &str) {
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

    Err(format!(
        "Either a version or --path is required for '{}'",
        name
    ))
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
        join_set.spawn(async move { cache.download_and_extract(&name, &version, &checksum).await });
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
    install_dependencies_with_options(locked, frozen, offline, false).await
}

/// Installs dependencies respecting `pace.lock` (`--locked`, `--frozen`, `--offline`, `--no-dev`).
pub async fn install_dependencies_with_options(
    locked: bool,
    frozen: bool,
    offline: bool,
    no_dev: bool,
) -> Result<(), String> {
    let started = std::time::Instant::now();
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
    if !no_dev
        && let Some(ref existing) = old_lock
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

    let lock = resolver.resolve_from_dir(&toml, root, !no_dev).await?;
    if require_lock
        && !no_dev
        && let Some(ref existing) = old_lock
        && existing != &lock
    {
        return Err(
            "pace.lock is out of date with pace.toml; run `pace install` or `pace update` without --locked/--frozen"
                .to_string(),
        );
    }

    download_lock_packages_with_options(&cache, &lock, is_offline).await?;

    if !require_lock && !no_dev {
        resolver.write_lockfile(&lockfile_path, &lock)?;
    }

    let changed = print_lock_changes(old_lock.as_ref(), &lock);
    let elapsed = started.elapsed().as_secs_f64();
    if changed {
        println!(
            "Done: {} package(s) resolved in {:.2}s.",
            lock.packages.len(),
            elapsed
        );
    } else {
        println!("Dependencies are up to date ({:.2}s).", elapsed);
    }
    Ok(())
}

fn looks_like_version_constraint(s: &str) -> bool {
    let trimmed = s.trim();
    trimmed == "*"
        || trimmed
            .starts_with(|c: char| c.is_ascii_digit() || matches!(c, '^' | '~' | '=' | '<' | '>'))
}

pub fn parse_add_targets(inputs: &[String]) -> Result<Vec<(String, Option<String>)>, String> {
    if inputs.is_empty() {
        return Err("Specify at least one package name to add".to_string());
    }
    if inputs.len() == 2
        && !inputs[0].contains('@')
        && !inputs[1].contains('@')
        && looks_like_version_constraint(&inputs[1])
    {
        return Ok(vec![(inputs[0].clone(), Some(inputs[1].clone()))]);
    }
    let mut out = Vec::with_capacity(inputs.len());
    for item in inputs {
        if let Some((pkg, ver)) = item.split_once('@') {
            if pkg.is_empty() || ver.is_empty() {
                return Err(format!("Invalid package specifier '{}'", item));
            }
            out.push((pkg.to_string(), Some(ver.to_string())));
        } else {
            out.push((item.clone(), None));
        }
    }
    Ok(out)
}

pub async fn add_dependencies_with_options(
    inputs: &[String],
    path: Option<&str>,
    dev: bool,
    offline: bool,
) -> Result<(), String> {
    let targets = parse_add_targets(inputs)?;
    if path.is_some() && targets.len() > 1 {
        return Err("--path can only be used when adding a single package".to_string());
    }
    for (name, ver) in targets {
        add_dependency_with_options(&name, ver.as_deref(), path, dev, offline).await?;
    }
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

    let project_sdk = parse_manifest(&manifest_path)?.environment.sdk;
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
        let mut project_sdk_rejected: Option<String> = None;
        for v_info in &info.version_info {
            if v_info.yanked {
                continue;
            }
            if let Ok(parsed) = semver::Version::parse(&v_info.version)
                && parsed.pre.is_empty()
            {
                if !is_sdk_compatible(v_info.sdk.as_deref(), &sdk_version) {
                    if sdk_rejected.is_none() {
                        sdk_rejected = Some((
                            v_info.version.clone(),
                            v_info.sdk.clone().unwrap_or_default(),
                        ));
                    }
                    continue;
                }
                if let Err(err) = ensure_dep_sdk_compatible(
                    name,
                    &v_info.version,
                    v_info.sdk.as_deref(),
                    &project_sdk,
                ) {
                    if project_sdk_rejected.is_none() {
                        project_sdk_rejected = Some(err);
                    }
                    continue;
                }
                if best.as_ref().is_none_or(|b| parsed > *b) {
                    best = Some(parsed);
                }
            }
        }
        if let Some(b) = best {
            Some(format!("^{}", b))
        } else if let Some(err) = project_sdk_rejected {
            return Err(err);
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
        .map_err(|e| format!("Dependency resolution failed for '{}': {}", name, e))?;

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
    remove_dependencies_with_options(names, false).await
}

pub async fn remove_dependencies_with_options(names: &[String], quiet: bool) -> Result<(), String> {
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
        let removed = remove_dep_from_doc(&mut doc, "dependencies", name)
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

    if !quiet {
        println!("Removed {}", names.join(", "));
    }
    Ok(())
}

pub fn clean(cache: bool) -> Result<(), String> {
    clean_with_options(cache, false).map(|_| ())
}

pub fn clean_with_options(cache: bool, quiet: bool) -> Result<Vec<String>, String> {
    let mut cleaned = Vec::new();
    if cache {
        let pace_dir = pace_home_dir()?;
        let cache_dir = pace_dir.join("cache");
        if cache_dir.exists() {
            fs::remove_dir_all(&cache_dir)
                .map_err(|e| format!("Failed to clean cache directory: {}", e))?;
            cleaned.push(cache_dir.display().to_string());
            if !quiet {
                println!("Cleaned global cache at {}", cache_dir.display());
            }
        } else if !quiet {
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
                cleaned.push(dir.display().to_string());
                if !quiet {
                    println!("Cleaned {} directory at {}", dir_name, dir.display());
                }
                cleaned_any = true;
            }
        }
        if !cleaned_any && !quiet {
            println!("Build directory is already empty.");
        }
    } else if !cache {
        return Err("No pace.toml found in this directory or any parent directory".to_string());
    }

    Ok(cleaned)
}

pub async fn update_dependencies(latest: bool) -> Result<(), String> {
    update_dependencies_full(None, latest, false, false).await
}

pub async fn update_dependencies_with_options(
    target_pkg: Option<&str>,
    latest: bool,
) -> Result<(), String> {
    update_dependencies_full(target_pkg, latest, false, false).await
}

pub async fn update_dependencies_full(
    target_pkg: Option<&str>,
    latest: bool,
    dry_run: bool,
    offline: bool,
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
    resolver.set_offline(offline);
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
                } else if let crate::Dependency::Detailed { version, path, .. } = dep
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

    if dry_run {
        print_lock_diff(old_lock.as_ref(), &lock);
        println!("Dry run: no files were modified.");
        return Ok(());
    }

    let cache = CacheManager::new();
    download_lock_packages_with_options(&cache, &lock, offline).await?;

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_update_detailed_dependency_preserves_table() {
        let raw = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\nfoo = { version = \"^0.1.0\", path = \"../foo\" }\n";
        let mut doc = raw.parse::<DocumentMut>().unwrap();
        upsert_dep_in_doc(
            &mut doc,
            "dependencies",
            "foo",
            Some("^0.2.0"),
            Some("../foo"),
        )
        .unwrap();
        let parsed: crate::PaceToml = toml::from_str(&doc.to_string()).unwrap();
        match &parsed.dependencies["foo"] {
            crate::Dependency::Detailed { version, path, .. } => {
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
    fn test_parse_add_targets() {
        assert_eq!(
            parse_add_targets(&["http_client".into(), "^0.1.0".into()]).unwrap(),
            vec![("http_client".into(), Some("^0.1.0".into()))]
        );
        assert_eq!(
            parse_add_targets(&["http_client@^0.1.0".into(), "json_utils".into()]).unwrap(),
            vec![
                ("http_client".into(), Some("^0.1.0".into())),
                ("json_utils".into(), None),
            ]
        );
        assert!(parse_add_targets(&["bad@".into()]).is_err());
        assert!(parse_add_targets(&["@1.0.0".into()]).is_err());
    }
}
