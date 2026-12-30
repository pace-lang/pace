mod solver;
#[cfg(test)]
mod tests;

pub(crate) use reqwest::Client;
pub(crate) use semver::Version;
pub(crate) use serde::{Deserialize, Serialize};
pub(crate) use std::collections::{BTreeMap, HashMap, HashSet};
pub(crate) use std::env;
pub(crate) use std::fs;
pub(crate) use std::future::Future;
pub(crate) use std::path::{Component, Path, PathBuf};
pub(crate) use std::pin::Pin;
pub(crate) use std::time::Duration;

pub(crate) use crate::semver_req::VersionConstraint;
pub(crate) use crate::{PaceToml, pace_home_dir, parse_manifest, validate_package_name};

pub(crate) const MAX_SOLVER_STEPS: usize = 4096;

pub(crate) fn is_false(b: &bool) -> bool {
    !*b
}

pub const PACE_LOCK_VERSION: u32 = 1;

pub(crate) fn default_lock_version() -> u32 {
    PACE_LOCK_VERSION
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct PaceLock {
    #[serde(default = "default_lock_version")]
    pub version: u32,
    pub packages: BTreeMap<String, LockedPackage>,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct LockedPackage {
    pub version: String,
    pub source: Option<String>,
    pub checksum: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dependencies: Vec<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub dev: bool,
}

pub struct DependencyResolver {
    client: Client,
    registry_url: String,
    static_index_url: Option<String>,
    locked_hints: BTreeMap<String, LockedPackage>,
    info_cache: HashMap<String, RegistryResponse>,
    offline: bool,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Deserialize)]
pub struct RegistryResponse {
    pub latest_version: Option<String>,
    pub version_info: Vec<VersionInfo>,
}

/// Selects the highest non-yanked registry version matching `req` (if given) and `sdk_version`.
pub fn select_registry_version(
    name: &str,
    info: &RegistryResponse,
    req: Option<&str>,
    sdk_version: &semver::Version,
) -> Result<VersionInfo, String> {
    let constraint = match req {
        Some(r) => Some(crate::semver_req::VersionConstraint::parse(r)?),
        None => None,
    };
    let mut candidates: Vec<(semver::Version, &VersionInfo)> = info
        .version_info
        .iter()
        .filter(|vi| !vi.yanked)
        .filter_map(|vi| {
            let parsed = semver::Version::parse(&vi.version).ok()?;
            if let Some(ref c) = constraint
                && !c.matches(&parsed)
            {
                return None;
            }
            if !is_sdk_compatible(vi.sdk.as_deref(), sdk_version) {
                return None;
            }
            Some((parsed, vi))
        })
        .collect();
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    candidates
        .into_iter()
        .next()
        .map(|(_, vi)| vi.clone())
        .ok_or_else(|| match req {
            Some(r) => format!(
                "No compatible non-yanked version of '{}' satisfies '{}' for SDK {}",
                name, r, sdk_version
            ),
            None => format!(
                "No compatible non-yanked version of '{}' found for SDK {}",
                name, sdk_version
            ),
        })
}

#[derive(Debug, Clone, Deserialize)]
pub struct VersionInfo {
    pub version: String,
    #[serde(default)]
    pub dependencies: HashMap<String, String>,
    pub tarball_sha256: Option<String>,
    #[serde(default)]
    pub sdk: Option<String>,
    #[serde(default)]
    pub yanked: bool,
    #[serde(default)]
    pub provenance: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DepSource {
    Registry,
    Local(PathBuf),
}

pub(crate) type LocalResolvedMap = BTreeMap<String, (LockedPackage, Vec<String>)>;
type RegistrySelectedMap = BTreeMap<String, (VersionInfo, Vec<(String, VersionConstraint)>)>;

pub fn build_http_client() -> Client {
    Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap_or_else(|_| Client::new())
}

/// Returns the installed Pace compiler/SDK SemVer version.
pub fn current_sdk_version() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or_else(|_| Version::new(0, 4, 0))
}

/// Returns the default `[environment].sdk` constraint for newly created projects (`>=X.Y.Z`).
pub fn default_sdk_constraint() -> String {
    let v = current_sdk_version();
    format!(">={}.{}.{}", v.major, v.minor, v.patch)
}

pub fn is_sdk_compatible(sdk_req: Option<&str>, sdk_version: &Version) -> bool {
    let Some(req_str) = sdk_req.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    let effective = Version::new(sdk_version.major, sdk_version.minor, sdk_version.patch);
    match VersionConstraint::parse(req_str) {
        Ok(req) => req.matches(&effective),
        Err(_) => false,
    }
}

pub fn version_req_allows_prerelease(req: Option<&VersionConstraint>) -> bool {
    req.is_some_and(VersionConstraint::allows_prerelease)
}

pub(crate) fn minimum_constraint_version(req: &VersionConstraint) -> Version {
    req.minimum_version()
}

pub fn ensure_dep_sdk_compatible(
    pkg_name: &str,
    version: &str,
    dep_sdk: Option<&str>,
    project_sdk: &str,
) -> Result<(), String> {
    let Some(dep_sdk_str) = dep_sdk.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(());
    };
    if dep_sdk_str == project_sdk.trim() {
        return Ok(());
    }
    let Ok(dep_req) = VersionConstraint::parse(dep_sdk_str) else {
        return Ok(());
    };
    let Ok(proj_req) = VersionConstraint::parse(project_sdk.trim()) else {
        return Ok(());
    };
    let proj_min = minimum_constraint_version(&proj_req);
    if !dep_req.matches(&proj_min) {
        return Err(format!(
            "{} v{} requires Pace SDK {}, which is stricter than this project's [environment].sdk ({}). Update [environment].sdk in pace.toml to pub(crate) use it.",
            pkg_name, version, dep_sdk_str, project_sdk
        ));
    }
    Ok(())
}

pub(crate) fn relative_path_between(from: &Path, to: &Path) -> Option<PathBuf> {
    let from_comps: Vec<Component<'_>> = from.components().collect();
    let to_comps: Vec<Component<'_>> = to.components().collect();

    let mut common = 0;
    while common < from_comps.len()
        && common < to_comps.len()
        && from_comps[common] == to_comps[common]
    {
        common += 1;
    }

    if common == 0 && cfg!(windows) {
        return None;
    }

    let mut rel = PathBuf::new();
    for comp in &from_comps[common..] {
        if matches!(comp, Component::Normal(_)) {
            rel.push("..");
        }
    }
    for comp in &to_comps[common..] {
        rel.push(comp.as_os_str());
    }
    if rel.as_os_str().is_empty() {
        rel.push(".");
    }
    Some(rel)
}

/// Computes a deterministic SHA-256 hex digest over a local package's `pace.toml`
/// and sorted `src/**/*.pace` files so `local+` lockfile entries detect edits.
pub fn compute_local_package_checksum(pkg_dir: &Path) -> Option<String> {
    pub(crate) use sha2::{Digest, Sha256};

    let manifest_path = pkg_dir.join("pace.toml");
    let manifest_bytes = fs::read(&manifest_path).ok()?;
    let mut hasher = Sha256::new();
    hasher.update(b"pace.toml\0");
    hasher.update((manifest_bytes.len() as u64).to_le_bytes());
    hasher.update(&manifest_bytes);

    let src_dir = pkg_dir.join("src");
    if src_dir.is_dir() {
        let mut files: Vec<(String, PathBuf)> = Vec::new();
        let mut stack = vec![src_dir];
        while let Some(dir) = stack.pop() {
            let entries = fs::read_dir(&dir).ok()?;
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    let name = entry.file_name();
                    if name != ".git" && name != ".pace" && name != "build" && name != "target" {
                        stack.push(path);
                    }
                } else if path.extension().and_then(|e| e.to_str()) == Some("pace")
                    && let Ok(rel) = path.strip_prefix(pkg_dir)
                {
                    files.push((rel.to_string_lossy().replace('\\', "/"), path));
                }
            }
        }
        files.sort_by(|a, b| a.0.cmp(&b.0));
        for (rel, path) in files {
            let data = fs::read(&path).ok()?;
            hasher.update(rel.as_bytes());
            hasher.update(b"\0");
            hasher.update((data.len() as u64).to_le_bytes());
            hasher.update(&data);
        }
    }

    let digest = hasher.finalize();
    Some(digest.iter().map(|b| format!("{:02x}", b)).collect())
}

pub(crate) fn format_local_source(
    root_dir: Option<&Path>,
    local_canon: &Path,
    raw_fallback: &str,
) -> String {
    if let Some(root) = root_dir {
        let root_canon = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        if let Some(rel) = relative_path_between(&root_canon, local_canon) {
            return format!("local+{}", rel.to_string_lossy().replace('\\', "/"));
        }
    }
    format!("local+{}", raw_fallback)
}

pub(crate) fn read_cached_version_from_dir(
    cache_dir: &Path,
    name: &str,
    version: &str,
    hint_checksum: Option<String>,
) -> Option<VersionInfo> {
    if Version::parse(version).is_err() {
        return None;
    }
    let pkg_dir = cache_dir.join(format!("{}-{}", name, version));
    let manifest_path = pkg_dir.join("pace.toml");
    if !pkg_dir.is_dir() || !manifest_path.is_file() {
        return None;
    }
    let manifest = parse_manifest(&manifest_path).ok()?;
    let mut deps = HashMap::new();
    for (dname, dep) in manifest.dependencies {
        if let Some(v) = dep.version() {
            deps.insert(dname, v.to_string());
        }
    }
    Some(VersionInfo {
        version: version.to_string(),
        dependencies: deps,
        tarball_sha256: hint_checksum,
        sdk: Some(manifest.environment.sdk),
        yanked: false,
        provenance: None,
    })
}

pub(crate) fn collect_transitive_constraints(
    prod_roots: &[String],
    local_packages: &LocalResolvedMap,
    registry_selected: &RegistrySelectedMap,
) -> HashSet<String> {
    let mut visited = HashSet::new();
    let mut stack: Vec<String> = prod_roots.to_vec();
    while let Some(name) = stack.pop() {
        if !visited.insert(name.clone()) {
            continue;
        }
        if let Some((_, sub_deps)) = local_packages.get(&name) {
            stack.extend(sub_deps.iter().cloned());
        } else if let Some((_, sub_deps)) = registry_selected.get(&name) {
            for (dep_name, _) in sub_deps {
                stack.push(dep_name.clone());
            }
        }
    }
    visited
}

pub(crate) fn add_constraint(
    map: &mut HashMap<String, Vec<VersionConstraint>>,
    name: &str,
    req: VersionConstraint,
) {
    let list = map.entry(name.to_string()).or_default();
    if !list.contains(&req) {
        list.push(req);
    }
}

pub(crate) fn format_reqs(reqs: &[VersionConstraint]) -> String {
    let parts: Vec<String> = reqs.iter().map(ToString::to_string).collect();
    parts.join(" && ")
}

pub(crate) fn detect_local_cycles(local_packages: &LocalResolvedMap) -> Result<(), String> {
    fn dfs(
        node: &str,
        local_packages: &LocalResolvedMap,
        state: &mut HashMap<String, u8>,
        stack: &mut Vec<String>,
    ) -> Result<(), String> {
        state.insert(node.to_string(), 1);
        stack.push(node.to_string());
        if let Some((_, deps)) = local_packages.get(node) {
            for dep in deps {
                if !local_packages.contains_key(dep) {
                    continue;
                }
                match state.get(dep).copied().unwrap_or(0) {
                    1 => {
                        let start = stack.iter().position(|n| n == dep).unwrap_or(0);
                        let mut cycle = stack[start..].to_vec();
                        cycle.push(dep.clone());
                        return Err(format!(
                            "Circular local dependency detected: {}",
                            cycle.join(" -> ")
                        ));
                    }
                    0 => dfs(dep, local_packages, state, stack)?,
                    _ => {}
                }
            }
        }
        stack.pop();
        state.insert(node.to_string(), 2);
        Ok(())
    }

    let mut state: HashMap<String, u8> = HashMap::new();
    let mut stack = Vec::new();
    for name in local_packages.keys() {
        if state.get(name).copied().unwrap_or(0) == 0 {
            dfs(name, local_packages, &mut state, &mut stack)?;
        }
    }
    Ok(())
}

/// Fast-path verification: returns `Some(old_lock.clone())` when `old_lock` is already
/// up-to-date with `toml`, all `local+` manifests, and cached registry tarballs.
pub fn try_fast_path_lock(
    toml: &PaceToml,
    root_dir: &Path,
    old_lock: &PaceLock,
    cache: &crate::cache::CacheManager,
) -> Option<PaceLock> {
    if old_lock.version != PACE_LOCK_VERSION {
        return None;
    }
    let sdk_version = current_sdk_version();
    if !is_sdk_compatible(Some(&toml.environment.sdk), &sdk_version) {
        return None;
    }

    let mut prod_roots = Vec::new();
    let mut root_deps: BTreeMap<String, crate::Dependency> = BTreeMap::new();
    for (name, dep) in &toml.dependencies {
        if name == &toml.package.name {
            return None;
        }
        prod_roots.push(name.clone());
        root_deps.insert(name.clone(), dep.clone());
    }
    for (name, dep) in &toml.dev_dependencies {
        if name == &toml.package.name {
            return None;
        }
        root_deps.entry(name.clone()).or_insert_with(|| dep.clone());
    }

    // Verify all direct root dependencies against old_lock
    for (name, dep) in &root_deps {
        let locked = old_lock.packages.get(name)?;
        let ver = Version::parse(&locked.version).ok()?;
        if let Some(req_str) = dep.version() {
            let req = VersionConstraint::parse(req_str).ok()?;
            if !req.matches(&ver) {
                return None;
            }
        }
        match dep.path() {
            Some(raw_path) => {
                let locked_rel = locked.source.as_deref()?.strip_prefix("local+")?;
                let expected_canon = root_dir.join(raw_path).canonicalize().ok()?;
                let locked_canon = root_dir.join(locked_rel).canonicalize().ok()?;
                if expected_canon != locked_canon {
                    return None;
                }
            }
            None => {
                if locked.source.as_deref() != Some("registry") {
                    return None;
                }
            }
        }
    }

    // Compute reachable production vs total packages from old_lock
    let collect_reach = |roots: &[String]| -> Option<HashSet<String>> {
        let mut seen = HashSet::new();
        let mut stack = roots.to_vec();
        while let Some(curr) = stack.pop() {
            if !seen.insert(curr.clone()) {
                continue;
            }
            let locked = old_lock.packages.get(&curr)?;
            for dep in &locked.dependencies {
                stack.push(dep.clone());
            }
        }
        Some(seen)
    };

    let prod_reachable = collect_reach(&prod_roots)?;
    let all_roots: Vec<String> = root_deps.keys().cloned().collect();
    let all_reachable = collect_reach(&all_roots)?;
    if all_reachable.len() != old_lock.packages.len() {
        return None;
    }

    // Verify every locked package's dev flag, local manifest, or cached tarball
    for (name, locked) in &old_lock.packages {
        if locked.dev != !prod_reachable.contains(name) {
            return None;
        }
        if let Some(local_rel) = locked
            .source
            .as_deref()
            .and_then(|s| s.strip_prefix("local+"))
        {
            let local_root = root_dir.join(local_rel);
            let local_toml = parse_manifest(&local_root.join("pace.toml")).ok()?;
            if local_toml.package.name != *name || local_toml.package.version != locked.version {
                return None;
            }
            if !is_sdk_compatible(Some(&local_toml.environment.sdk), &sdk_version) {
                return None;
            }
            let expected_checksum = compute_local_package_checksum(&local_root)?;
            if locked.checksum.as_deref() != Some(expected_checksum.as_str()) {
                return None;
            }
            let mut expected_subs: Vec<String> = local_toml.dependencies.keys().cloned().collect();
            expected_subs.sort();
            let mut locked_subs = locked.dependencies.clone();
            locked_subs.sort();
            if expected_subs != locked_subs {
                return None;
            }
            for (dname, dspec) in &local_toml.dependencies {
                let d_locked = old_lock.packages.get(dname)?;
                let d_ver = Version::parse(&d_locked.version).ok()?;
                if let Some(req_str) = dspec.version() {
                    let req = VersionConstraint::parse(req_str).ok()?;
                    if !req.matches(&d_ver) {
                        return None;
                    }
                }
                match dspec.path() {
                    Some(sub_raw) => {
                        let sub_rel = d_locked.source.as_deref()?.strip_prefix("local+")?;
                        let expected_canon = local_root.join(sub_raw).canonicalize().ok()?;
                        let locked_canon = root_dir.join(sub_rel).canonicalize().ok()?;
                        if expected_canon != locked_canon {
                            return None;
                        }
                    }
                    None => {
                        if d_locked.source.as_deref() != Some("registry") {
                            return None;
                        }
                    }
                }
            }
        } else {
            let Some(checksum) = locked.checksum.as_deref().filter(|c| !c.is_empty()) else {
                // Force re-resolution when a locked registry entry is missing a checksum
                return None;
            };
            if !cache.is_package_cached(name, &locked.version, checksum) {
                return None;
            }
        }
    }

    Some(old_lock.clone())
}

pub(crate) fn static_index_key(name: &str) -> String {
    let lower = name.trim().to_ascii_lowercase();
    match lower.len() {
        1 => format!("index/1/{}.json", lower),
        2 => format!("index/2/{}.json", lower),
        3 => format!("index/3/{}/{}.json", &lower[..1], lower),
        _ => format!("index/{}/{}/{}.json", &lower[..2], &lower[2..4], lower),
    }
}
