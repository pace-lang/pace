use crate::{
    cache::CacheManager,
    find_manifest, pace_home_dir, parse_manifest,
    resolve::{
        DependencyResolver, PaceLock, current_sdk_version, is_sdk_compatible,
        version_req_allows_prerelease,
    },
    validate_package_name,
};
use flate2::Compression;
use flate2::write::GzEncoder;
use reqwest::multipart;
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::Path;
use tokio::task::JoinSet;
use toml_edit::{DocumentMut, value};

const MAX_PUBLISH_BYTES: usize = 50 * 1024 * 1024;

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

fn insert_dep_into_doc(doc: &mut DocumentMut, table_name: &str, name: &str, ver: &str) -> Result<(), String> {
    if !doc.contains_key(table_name) {
        doc[table_name] = toml_edit::table();
    }
    let item = doc
        .get_mut(table_name)
        .ok_or_else(|| format!("Failed to access [{}]", table_name))?;
    if let Some(table) = item.as_table_like_mut() {
        table.insert(name, value(ver));
        return Ok(());
    }
    Err(format!(
        "[{}] in pace.toml is not a valid table",
        table_name
    ))
}

fn remove_dep_from_doc(doc: &mut DocumentMut, table_name: &str, name: &str) -> bool {
    if let Some(table) = doc.get_mut(table_name).and_then(|i| i.as_table_like_mut()) {
        return table.remove(name).is_some();
    }
    false
}

/// Concurrently downloads and extracts all non-local dependencies in `lock`.
pub async fn download_lock_packages(cache: &CacheManager, lock: &PaceLock) -> Result<(), String> {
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

pub async fn add_dependency(name: &str, version: Option<&str>, dev: bool) -> Result<(), String> {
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
    if lockfile_path.exists()
        && let Ok(old_lock) = DependencyResolver::read_lockfile(&lockfile_path)
    {
        resolver.load_lock(old_lock);
    }

    let sdk_version = current_sdk_version();
    let ver = if let Some(v) = version {
        semver::VersionReq::parse(v)
            .map_err(|e| format!("Invalid version constraint '{}': {}", v, e))?;
        v.to_string()
    } else {
        println!("Fetching latest compatible version of {}...", name);
        let info = resolver.get_package_info(name).await?;
        let mut best: Option<semver::Version> = None;
        for v_info in &info.version_info {
            if v_info.yanked {
                continue;
            }
            if let Ok(parsed) = semver::Version::parse(&v_info.version)
                && parsed.pre.is_empty()
                && is_sdk_compatible(v_info.sdk.as_deref(), &sdk_version)
                && best.as_ref().is_none_or(|b| parsed > *b)
            {
                best = Some(parsed);
            }
        }
        if let Some(b) = best {
            format!("^{}", b)
        } else if let Some(lv) = info.latest_version {
            format!("^{}", lv)
        } else {
            return Err(format!(
                "No compatible non-yanked versions found for {}",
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
    insert_dep_into_doc(&mut doc, table_name, name, &ver)?;

    let doc_str = doc.to_string();
    let toml: crate::PaceToml = toml::from_str(&doc_str)
        .map_err(|e| format!("Failed to parse updated pace.toml: {}", e))?;

    let lock = resolver
        .resolve_from_dir(&toml, root, true)
        .await
        .map_err(|e| format!("Dependency resolution failed with version {}: {}", ver, e))?;

    let cache = CacheManager::new();
    download_lock_packages(&cache, &lock).await?;

    fs::write(&manifest_path, doc_str).map_err(|e| format!("Failed to write pace.toml: {}", e))?;
    resolver.write_lockfile(&lockfile_path, &lock)?;

    println!("Added {} version {}", name, ver);
    Ok(())
}

pub async fn remove_dependency(name: &str) -> Result<(), String> {
    let current_dir = env::current_dir().map_err(|_| "Failed to get current directory")?;
    let manifest_path = find_manifest(&current_dir)
        .ok_or("No pace.toml found in this directory or any parent directory")?;
    let root = manifest_path.parent().ok_or("Invalid manifest path")?;

    let content = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("Failed to read pace.toml: {}", e))?;
    let mut doc = content
        .parse::<DocumentMut>()
        .map_err(|e| format!("Failed to parse pace.toml: {}", e))?;

    let removed =
        remove_dep_from_doc(&mut doc, "dependencies", name)
            | remove_dep_from_doc(&mut doc, "dev-dependencies", name);

    if !removed {
        return Err(format!("Package '{}' is not a dependency", name));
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

    println!("Removed {}", name);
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
    let current_dir = env::current_dir().map_err(|_| "Failed to get current directory")?;
    let manifest_path = find_manifest(&current_dir)
        .ok_or("No pace.toml found in this directory or any parent directory")?;
    let root = manifest_path.parent().ok_or("Invalid manifest path")?;

    let mut toml = parse_manifest(&manifest_path)?;
    let mut resolver = DependencyResolver::new();

    if latest {
        for dep in toml.dependencies.values_mut() {
            if let crate::Dependency::Version(_) = dep {
                *dep = crate::Dependency::Version("*".to_string());
            } else if let crate::Dependency::Detailed { version, path } = dep
                && path.is_none()
            {
                *version = Some("*".to_string());
            }
        }
        for dep in toml.dev_dependencies.values_mut() {
            if let crate::Dependency::Version(_) = dep {
                *dep = crate::Dependency::Version("*".to_string());
            } else if let crate::Dependency::Detailed { version, path } = dep
                && path.is_none()
            {
                *version = Some("*".to_string());
            }
        }
    }

    let lockfile_path = root.join("pace.lock");
    let old_lock = if lockfile_path.exists() {
        DependencyResolver::read_lockfile(&lockfile_path).ok()
    } else {
        None
    };

    // Always resolve fresh against the registry during `update` / `install` (`prefer_locked = false`)
    let lock = resolver.resolve_from_dir(&toml, root, false).await?;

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
                    if let Some(pkg_info) = lock.packages.get(&pkg_name) {
                        if pkg_info
                            .source
                            .as_deref()
                            .is_some_and(|s| s.starts_with("local+"))
                        {
                            continue;
                        }
                        set_dep_version_in_table(table, &pkg_name, &format!("^{}", pkg_info.version));
                    }
                }
            }
        }
        fs::write(&manifest_path, doc.to_string())
            .map_err(|e| format!("Failed to write pace.toml: {}", e))?;
    }

    resolver.write_lockfile(&lockfile_path, &lock)?;

    let mut changed = false;
    if let Some(old_lock) = old_lock {
        for (name, new_pkg) in &lock.packages {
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
            if !lock.packages.contains_key(name) {
                println!("    Removing {}", name);
                changed = true;
            }
        }
    } else {
        for (name, new_pkg) in &lock.packages {
            println!("      Adding {} v{}", name, new_pkg.version);
            changed = true;
        }
    }

    if !changed {
        println!("Dependencies are up to date.");
    }

    Ok(())
}

pub async fn list_outdated() -> Result<(), String> {
    let current_dir = env::current_dir().map_err(|_| "Failed to get current directory")?;
    let manifest_path = find_manifest(&current_dir)
        .ok_or("No pace.toml found in this directory or any parent directory")?;

    let root = manifest_path.parent().ok_or("Invalid manifest path")?;
    let lockfile_path = root.join("pace.lock");
    if !lockfile_path.exists() {
        println!("No pace.lock found. Run `pace build` or `pace update` first.");
        return Ok(());
    }

    let toml = parse_manifest(&manifest_path)?;
    let lock = DependencyResolver::read_lockfile(&lockfile_path)?;

    // Concurrent registry lookups sorted deterministically by package name
    let mut queries = BTreeMap::new();
    for (pkg_name, locked_pkg) in &lock.packages {
        if locked_pkg
            .source
            .as_deref()
            .is_some_and(|s| s.starts_with("local+"))
        {
            continue;
        }
        let required = if let Some(dep) = toml.dependencies.get(pkg_name) {
            dep.version().unwrap_or("*").to_string()
        } else if let Some(dep) = toml.dev_dependencies.get(pkg_name) {
            dep.version().unwrap_or("*").to_string()
        } else {
            String::new()
        };
        queries.insert(pkg_name.clone(), (locked_pkg.version.clone(), required));
    }

    let mut join_set = JoinSet::new();
    for (pkg_name, _) in &queries {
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
            Ok((name, Err(err))) => {
                fetch_errors.push(format!("{}: {}", name, err));
            }
            Err(e) => fetch_errors.push(e.to_string()),
        }
    }

    println!(
        "{:<20} {:<15} {:<15} {:<15}",
        "Package", "Current", "Update", "Latest"
    );
    println!("{:-<20} {:-<15} {:-<15} {:-<15}", "", "", "", "");

    let sdk_version = current_sdk_version();
    let mut found_outdated = false;

    for (pkg_name, (locked_ver_str, required)) in &queries {
        let Some(info) = fetched.get(pkg_name) else {
            continue;
        };
        let Ok(locked_ver) = semver::Version::parse(locked_ver_str) else {
            continue;
        };

        let req_parsed = if required.is_empty() {
            None
        } else {
            semver::VersionReq::parse(required).ok()
        };
        let allow_pre =
            !locked_ver.pre.is_empty() || version_req_allows_prerelease(req_parsed.as_ref());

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
            if let Some(req) = &req_parsed
                && req.matches(&ver)
                && is_sdk_compatible(v_info.sdk.as_deref(), &sdk_version)
                && highest_compatible_ver.as_ref().is_none_or(|hv| ver > *hv)
            {
                highest_compatible_ver = Some(ver);
            }
        }

        if let Some(latest_ver) = highest_ver
            && latest_ver > locked_ver
        {
            found_outdated = true;
            let update_str = match highest_compatible_ver {
                Some(ref cv) if *cv > locked_ver => cv.to_string(),
                _ => "-".to_string(),
            };
            println!(
                "{:<20} {:<15} {:<15} {:<15}",
                pkg_name, locked_ver_str, update_str, latest_ver
            );
        }
    }

    if !fetch_errors.is_empty() {
        return Err(format!(
            "Failed to check some packages:\n{}",
            fetch_errors.join("\n")
        ));
    }

    if !found_outdated {
        println!("Everything is up to date.");
    }

    Ok(())
}

pub fn login(token: &str) -> Result<(), String> {
    let pace_dir = pace_home_dir()?;
    if !pace_dir.exists() {
        fs::create_dir_all(&pace_dir)
            .map_err(|e| format!("Failed to create .pace dir: {}", e))?;
    }
    let creds_path = pace_dir.join("credentials.toml");
    let content = format!("token = \"{}\"\n", token.replace('"', "\\\""));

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

fn is_ignored_path(name: &str, relative: &Path, patterns: &[String]) -> bool {
    let rel_norm = relative.to_string_lossy().replace('\\', "/");
    for raw_pat in patterns {
        let anchored = raw_pat.starts_with('/');
        let pat = raw_pat.trim_matches('/');
        if pat.is_empty() {
            continue;
        }
        if anchored {
            if rel_norm == pat || rel_norm.starts_with(&format!("{}/", pat)) {
                return true;
            }
            continue;
        }
        if let Some(ext) = pat.strip_prefix("*.") {
            if name.ends_with(&format!(".{}", ext)) {
                return true;
            }
        } else if let Some(prefix) = pat.strip_suffix(".*") {
            if name.starts_with(&format!("{}.", prefix)) {
                return true;
            }
        } else if let Some(prefix) = pat.strip_suffix("/*") {
            if !prefix.is_empty()
                && (rel_norm == prefix || rel_norm.starts_with(&format!("{}/", prefix)))
            {
                return true;
            }
        } else if rel_norm == pat || name == pat || rel_norm.starts_with(&format!("{}/", pat)) {
            return true;
        }
    }
    false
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
    semver::VersionReq::parse(&toml.environment.sdk).map_err(|e| {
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
            semver::VersionReq::parse(ver_req).map_err(|e| {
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
            "Dry run passed for {} v{} ({} files, {:.1} KB compressed). Package has 0 warnings/errors and was NOT published.",
            toml.package.name,
            toml.package.version,
            file_count,
            tarball_bytes.len() as f64 / 1024.0
        );
        return Ok(());
    }

    let token = env::var("PACE_TOKEN").or_else(|_| {
        if let Ok(pace_dir) = pace_home_dir() {
            let creds_path = pace_dir.join("credentials.toml");
            if creds_path.exists() {
                let content = fs::read_to_string(&creds_path).unwrap_or_default();
                let doc = content
                    .parse::<toml_edit::DocumentMut>()
                    .unwrap_or_default();
                if let Some(t) = doc.get("token").and_then(|t| t.as_str()) {
                    return Ok(t.to_string());
                }
            }
        }
        Err("PACE_TOKEN environment variable is not set and no credentials found".to_string())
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
    fn test_is_ignored_path() {
        let patterns = vec![
            ".env".to_string(),
            ".env.*".to_string(),
            "*.secret".to_string(),
            "private/*".to_string(),
            "/root_only".to_string(),
            "target".to_string(),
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
        assert!(is_ignored_path(
            "auth.pace",
            Path::new("private/auth.pace"),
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
        let raw = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\nfoo = { version = \"^0.1.0\" }\n";
        let mut doc = raw.parse::<DocumentMut>().unwrap();
        let table = doc["dependencies"].as_table_like_mut().unwrap();
        set_dep_version_in_table(table, "foo", "^0.2.0");
        let parsed: crate::PaceToml = toml::from_str(&doc.to_string()).unwrap();
        match &parsed.dependencies["foo"] {
            crate::Dependency::Detailed { version, .. } => {
                assert_eq!(version.as_deref(), Some("^0.2.0"));
            }
            _ => panic!("Expected detailed dependency table to be preserved"),
        }
    }
}
