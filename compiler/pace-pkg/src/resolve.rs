use reqwest::Client;
use semver::Version;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
use std::fs;
use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::time::Duration;

use crate::semver_req::VersionConstraint;
use crate::{PaceToml, pace_home_dir, parse_manifest, validate_package_name};

const MAX_SOLVER_STEPS: usize = 4096;

fn is_false(b: &bool) -> bool {
    !*b
}

pub const PACE_LOCK_VERSION: u32 = 1;

fn default_lock_version() -> u32 {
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
enum DepSource {
    Registry,
    Local(PathBuf),
}

type LocalResolvedMap = BTreeMap<String, (LockedPackage, Vec<String>)>;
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

fn minimum_constraint_version(req: &VersionConstraint) -> Version {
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
            "{} v{} requires Pace SDK {}, which is stricter than this project's [environment].sdk ({}). Update [environment].sdk in pace.toml to use it.",
            pkg_name, version, dep_sdk_str, project_sdk
        ));
    }
    Ok(())
}

fn relative_path_between(from: &Path, to: &Path) -> Option<PathBuf> {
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
    use sha2::{Digest, Sha256};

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

fn format_local_source(root_dir: Option<&Path>, local_canon: &Path, raw_fallback: &str) -> String {
    if let Some(root) = root_dir {
        let root_canon = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        if let Some(rel) = relative_path_between(&root_canon, local_canon) {
            return format!("local+{}", rel.to_string_lossy().replace('\\', "/"));
        }
    }
    format!("local+{}", raw_fallback)
}

fn read_cached_version_from_dir(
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

fn collect_transitive_constraints(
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

fn add_constraint(
    map: &mut HashMap<String, Vec<VersionConstraint>>,
    name: &str,
    req: VersionConstraint,
) {
    let list = map.entry(name.to_string()).or_default();
    if !list.contains(&req) {
        list.push(req);
    }
}

fn format_reqs(reqs: &[VersionConstraint]) -> String {
    let parts: Vec<String> = reqs.iter().map(ToString::to_string).collect();
    parts.join(" && ")
}

struct SolveCtx<'a> {
    expected_sources: &'a HashMap<String, DepSource>,
    local_packages: &'a LocalResolvedMap,
    sdk_version: &'a Version,
    project_sdk: &'a str,
    prefer_locked: bool,
    unlocked_pkgs: Option<&'a HashSet<String>>,
}

impl Default for DependencyResolver {
    fn default() -> Self {
        Self::new()
    }
}

impl DependencyResolver {
    pub fn new() -> Self {
        let registry_url = env::var("PACE_REGISTRY_URL")
            .unwrap_or_else(|_| "https://pkg.pacelang.dev/api/packages".to_string());
        let static_index_url = env::var("PACE_INDEX_URL")
            .ok()
            .map(|v| v.trim().trim_end_matches('/').to_string())
            .filter(|v| !v.is_empty())
            .or_else(|| {
                if registry_url.trim_end_matches('/') == "https://pkg.pacelang.dev/api/packages" {
                    Some("https://cdn.pkg.pacelang.dev".to_string())
                } else {
                    None
                }
            });
        Self {
            client: build_http_client(),
            registry_url,
            static_index_url,
            locked_hints: BTreeMap::new(),
            info_cache: HashMap::new(),
            offline: false,
        }
    }

    pub fn set_offline(&mut self, offline: bool) {
        self.offline = offline;
    }

    pub fn load_lock(&mut self, lock: PaceLock) {
        self.locked_hints = lock.packages;
    }

    pub fn read_cached_package_info(&self, name: &str) -> Result<RegistryResponse, String> {
        let cache_dir = pace_home_dir()?.join("cache");
        Self::read_cached_package_info_from_dir(&cache_dir, name)
    }

    pub fn read_cached_package_info_from_dir(
        cache_dir: &Path,
        name: &str,
    ) -> Result<RegistryResponse, String> {
        let mut v_info = Vec::new();
        let prefix = format!("{}-", name);
        if let Ok(entries) = fs::read_dir(cache_dir) {
            for entry in entries.filter_map(|e| e.ok()) {
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }
                let fname = entry.file_name().to_string_lossy().to_string();
                if fname.contains(".tmp") {
                    continue;
                }
                if let Some(ver_str) = fname.strip_prefix(&prefix)
                    && let Some(info) = read_cached_version_from_dir(cache_dir, name, ver_str, None)
                {
                    v_info.push(info);
                }
            }
        }

        if v_info.is_empty() {
            return Err(format!("Failed to find package '{}' in local cache", name));
        }

        v_info.sort_by(|a, b| {
            let va = Version::parse(&a.version).ok();
            let vb = Version::parse(&b.version).ok();
            vb.cmp(&va)
        });

        Ok(RegistryResponse {
            latest_version: v_info.first().map(|v| v.version.clone()),
            version_info: v_info,
        })
    }

    pub async fn get_package_info(&mut self, name: &str) -> Result<RegistryResponse, String> {
        validate_package_name(name)?;
        if let Some(cached) = self.info_cache.get(name) {
            return Ok(cached.clone());
        }

        if self.offline {
            let cached = self.read_cached_package_info(name).map_err(|_| {
                format!(
                    "Offline mode: package '{}' metadata is not available in local cache",
                    name
                )
            })?;
            self.info_cache.insert(name.to_string(), cached.clone());
            return Ok(cached);
        }

        if let Some(index_base) = &self.static_index_url {
            let index_url = format!("{}/{}", index_base, static_index_key(name));
            if let Ok(resp) = self.client.get(&index_url).send().await
                && resp.status().is_success()
                && let Ok(info) = resp.json::<RegistryResponse>().await
            {
                self.info_cache.insert(name.to_string(), info.clone());
                return Ok(info);
            }
        }

        let url = format!("{}/{}", self.registry_url, name);
        match self.client.get(&url).send().await {
            Ok(resp) => {
                if resp.status().is_success() {
                    let info = resp.json::<RegistryResponse>().await.map_err(|e| {
                        format!("Invalid registry metadata for package '{}': {}", name, e)
                    })?;
                    self.info_cache.insert(name.to_string(), info.clone());
                    return Ok(info);
                }
                if resp.status() == reqwest::StatusCode::NOT_FOUND {
                    return Err(format!("Package '{}' not found in registry", name));
                }
                Err(format!(
                    "Registry returned HTTP {} for package '{}'",
                    resp.status(),
                    name
                ))
            }
            Err(net_err) => self.read_cached_package_info(name).map_err(|_| {
                format!(
                    "Failed to fetch package '{}' from registry ({}) and not present in local cache",
                    name, net_err
                )
            }),
        }
    }

    /// Resolves dependencies reusing locked versions when compatible.
    pub async fn resolve(&mut self, toml: &PaceToml) -> Result<PaceLock, String> {
        self.resolve_with_options(toml, None, true).await
    }

    pub async fn resolve_from_dir(
        &mut self,
        toml: &PaceToml,
        root_dir: &Path,
        prefer_locked: bool,
    ) -> Result<PaceLock, String> {
        self.resolve_with_options(toml, Some(root_dir), prefer_locked)
            .await
    }

    /// Resolves dependencies while keeping packages other than `target_pkg` pinned to the loaded lockfile.
    pub async fn resolve_for_update(
        &mut self,
        toml: &PaceToml,
        root_dir: &Path,
        target_pkg: Option<&str>,
    ) -> Result<PaceLock, String> {
        match target_pkg {
            Some(target) => {
                let mut unlocked = HashSet::new();
                unlocked.insert(target.to_string());
                self.resolve_inner(toml, Some(root_dir), true, Some(&unlocked))
                    .await
            }
            None => self.resolve_inner(toml, Some(root_dir), false, None).await,
        }
    }

    pub async fn resolve_with_options(
        &mut self,
        toml: &PaceToml,
        root_dir: Option<&Path>,
        prefer_locked: bool,
    ) -> Result<PaceLock, String> {
        self.resolve_inner(toml, root_dir, prefer_locked, None)
            .await
    }

    async fn resolve_inner(
        &mut self,
        toml: &PaceToml,
        root_dir: Option<&Path>,
        prefer_locked: bool,
        unlocked_pkgs: Option<&HashSet<String>>,
    ) -> Result<PaceLock, String> {
        let sdk_version = current_sdk_version();

        let mut expected_sources: HashMap<String, DepSource> = HashMap::new();
        let mut constraints: HashMap<String, Vec<VersionConstraint>> = HashMap::new();
        let mut local_packages: LocalResolvedMap = BTreeMap::new();
        type LocalQueueItem = (String, Option<String>, Option<String>, Option<PathBuf>);
        let mut local_queue: Vec<LocalQueueItem> = Vec::new();
        let mut prod_roots = Vec::new();

        let mut root_deps: BTreeMap<String, crate::Dependency> = BTreeMap::new();
        for (name, dep) in &toml.dependencies {
            prod_roots.push(name.clone());
            root_deps.insert(name.clone(), dep.clone());
        }
        for (name, dep) in &toml.dev_dependencies {
            root_deps.entry(name.clone()).or_insert_with(|| dep.clone());
        }

        for (name, dep) in root_deps {
            if name == toml.package.name {
                return Err(format!(
                    "Package '{}' cannot depend on itself",
                    toml.package.name
                ));
            }
            local_queue.push((
                name,
                dep.version().map(|s| s.to_string()),
                dep.path().map(|s| s.to_string()),
                root_dir.map(|p| p.to_path_buf()),
            ));
        }

        let mut idx = 0;
        while idx < local_queue.len() {
            let (name, version_req_str, path_opt, base_dir) = local_queue[idx].clone();
            idx += 1;

            let req = version_req_str
                .as_deref()
                .map(|s| {
                    VersionConstraint::parse(s).map_err(|e| {
                        format!("Invalid version constraint '{}' for {}: {}", s, name, e)
                    })
                })
                .transpose()?;

            let desired_source = match &path_opt {
                Some(p) => {
                    let joined = match &base_dir {
                        Some(dir) => dir.join(p),
                        None => PathBuf::from(p),
                    };
                    let canon = joined.canonicalize().unwrap_or(joined);
                    DepSource::Local(canon)
                }
                None => DepSource::Registry,
            };

            if let Some(prev_src) = expected_sources.get(&name) {
                if *prev_src != desired_source {
                    return Err(format!(
                        "Conflicting sources for dependency '{}': {:?} vs {:?}",
                        name, prev_src, desired_source
                    ));
                }
            } else {
                expected_sources.insert(name.clone(), desired_source.clone());
            }

            if let Some(r) = req {
                add_constraint(&mut constraints, &name, r);
            }

            let Some(raw_path) = path_opt else {
                continue;
            };

            if let Some((existing, _)) = local_packages.get(&name) {
                if let Ok(ver) = Version::parse(&existing.version)
                    && let Some(reqs) = constraints.get(&name)
                    && !reqs.iter().all(|r| r.matches(&ver))
                {
                    return Err(format!(
                        "Local dependency '{}' v{} does not satisfy required constraint [{}]",
                        name,
                        existing.version,
                        format_reqs(reqs)
                    ));
                }
                continue;
            }

            let local_root = match base_dir {
                Some(dir) => dir.join(&raw_path),
                None => PathBuf::from(&raw_path),
            };
            let local_canon = local_root
                .canonicalize()
                .unwrap_or_else(|_| local_root.clone());
            let manifest_path = local_root.join("pace.toml");
            if !local_root.exists() || !manifest_path.exists() {
                return Err(format!(
                    "Local path dependency '{}' not found at {}",
                    name,
                    local_root.display()
                ));
            }

            let local_toml = parse_manifest(&manifest_path)?;
            if local_toml.package.name != name {
                return Err(format!(
                    "Local dependency '{}' points to package '{}' at {} (package name must match dependency key)",
                    name,
                    local_toml.package.name,
                    local_root.display()
                ));
            }
            let local_ver = Version::parse(&local_toml.package.version).map_err(|e| {
                format!(
                    "Local dependency '{}' has invalid version '{}': {}",
                    name, local_toml.package.version, e
                )
            })?;

            if let Some(reqs) = constraints.get(&name)
                && !reqs.iter().all(|r| r.matches(&local_ver))
            {
                return Err(format!(
                    "Local dependency '{}' v{} does not satisfy constraint [{}]",
                    name,
                    local_toml.package.version,
                    format_reqs(reqs)
                ));
            }

            if !is_sdk_compatible(Some(&local_toml.environment.sdk), &sdk_version) {
                return Err(format!(
                    "Local dependency '{}' v{} requires Pace SDK {}, but current SDK is {}",
                    name, local_toml.package.version, local_toml.environment.sdk, sdk_version
                ));
            }
            ensure_dep_sdk_compatible(
                &name,
                &local_toml.package.version,
                Some(&local_toml.environment.sdk),
                &toml.environment.sdk,
            )?;

            let mut sub_names: Vec<String> = local_toml.dependencies.keys().cloned().collect();
            sub_names.sort();
            for dname in &sub_names {
                if dname == &toml.package.name {
                    return Err(format!(
                        "Circular local dependency detected: {} -> {} -> {}",
                        toml.package.name, name, dname
                    ));
                }
                if dname == &name {
                    return Err(format!(
                        "Local dependency '{}' cannot depend on itself",
                        name
                    ));
                }
            }
            local_packages.insert(
                name.clone(),
                (
                    LockedPackage {
                        version: local_toml.package.version.clone(),
                        source: Some(format_local_source(root_dir, &local_canon, &raw_path)),
                        checksum: compute_local_package_checksum(&local_canon),
                        dependencies: sub_names.clone(),
                        dev: false,
                    },
                    sub_names,
                ),
            );

            let ordered_sub: BTreeMap<_, _> = local_toml.dependencies.into_iter().collect();
            for (dname, dspec) in ordered_sub {
                local_queue.push((
                    dname,
                    dspec.version().map(|s| s.to_string()),
                    dspec.path().map(|s| s.to_string()),
                    Some(local_root.clone()),
                ));
            }
        }

        // Detect circular dependencies among local path packages
        detect_local_cycles(&local_packages)?;

        // Ensure `constraints` contains entries for all registry roots (even unconstrained)
        for name in expected_sources.keys() {
            if !local_packages.contains_key(name) {
                constraints.entry(name.clone()).or_default();
            }
        }

        let mut selected: RegistrySelectedMap = BTreeMap::new();
        let mut solver_steps = 0usize;
        let solve_ctx = SolveCtx {
            expected_sources: &expected_sources,
            local_packages: &local_packages,
            sdk_version: &sdk_version,
            project_sdk: &toml.environment.sdk,
            prefer_locked,
            unlocked_pkgs,
        };
        let registry_selected = self
            .backtrack_solve(&constraints, &solve_ctx, &mut selected, &mut solver_steps)
            .await?;

        let prod_reachable =
            collect_transitive_constraints(&prod_roots, &local_packages, &registry_selected);

        let mut resolved = BTreeMap::new();
        for (name, (mut pkg, _)) in local_packages {
            pkg.dev = !prod_reachable.contains(&name);
            resolved.insert(name, pkg);
        }
        for (name, (v_info, _)) in registry_selected {
            ensure_dep_sdk_compatible(
                &name,
                &v_info.version,
                v_info.sdk.as_deref(),
                &toml.environment.sdk,
            )?;
            let mut dep_names: Vec<String> = v_info.dependencies.keys().cloned().collect();
            dep_names.sort();
            resolved.insert(
                name.clone(),
                LockedPackage {
                    version: v_info.version,
                    source: Some("registry".to_string()),
                    checksum: v_info.tarball_sha256,
                    dependencies: dep_names,
                    dev: !prod_reachable.contains(&name),
                },
            );
        }

        Ok(PaceLock {
            version: PACE_LOCK_VERSION,
            packages: resolved,
        })
    }

    async fn build_candidate_list(
        &mut self,
        name: &str,
        reqs: &[VersionConstraint],
        prefer_locked: bool,
        unlocked_pkgs: Option<&HashSet<String>>,
        sdk_version: &Version,
        project_sdk: &str,
    ) -> Result<Vec<VersionInfo>, String> {
        let should_pin = prefer_locked && unlocked_pkgs.is_none_or(|s| !s.contains(name));
        let allow_prerelease = reqs.iter().any(|r| version_req_allows_prerelease(Some(r)));

        let mut candidates = Vec::new();
        let mut seen_versions = HashSet::new();
        let mut sdk_incompatible: Option<(String, String)> = None;
        let mut project_sdk_incompatible: Option<String> = None;

        let mut fetched_registry = self.info_cache.contains_key(name);

        if should_pin
            && let Some(hint) = self.locked_hints.get(name).cloned()
            && hint.source.as_deref() == Some("registry")
            && let Ok(hint_ver) = Version::parse(&hint.version)
            && (hint_ver.pre.is_empty() || allow_prerelease)
            && reqs.iter().all(|r| r.matches(&hint_ver))
        {
            if let Ok(pace_dir) = pace_home_dir() {
                let cache_dir = pace_dir.join("cache");
                if let Some(cached) = read_cached_version_from_dir(
                    &cache_dir,
                    name,
                    &hint.version,
                    hint.checksum.clone(),
                ) && is_sdk_compatible(cached.sdk.as_deref(), sdk_version)
                    && ensure_dep_sdk_compatible(
                        name,
                        &cached.version,
                        cached.sdk.as_deref(),
                        project_sdk,
                    )
                    .is_ok()
                {
                    seen_versions.insert(cached.version.clone());
                    candidates.push(cached);
                }
            }
            if candidates.is_empty() && !self.offline {
                fetched_registry = true;
                let info = self.get_package_info(name).await?;
                if let Some(matched) = info
                    .version_info
                    .iter()
                    .find(|v| !v.yanked && v.version == hint.version)
                    && is_sdk_compatible(matched.sdk.as_deref(), sdk_version)
                    && ensure_dep_sdk_compatible(
                        name,
                        &matched.version,
                        matched.sdk.as_deref(),
                        project_sdk,
                    )
                    .is_ok()
                {
                    seen_versions.insert(matched.version.clone());
                    candidates.push(matched.clone());
                }
            }
        }

        // If a locked candidate matched solely from O(1) cache, skip hitting registry unless needed later.
        if candidates.is_empty() || !should_pin || fetched_registry {
            let info = self.get_package_info(name).await?;
            let mut extra: Vec<(Version, VersionInfo)> = Vec::new();
            for v_info in &info.version_info {
                if v_info.yanked || seen_versions.contains(&v_info.version) {
                    continue;
                }
                let Ok(ver) = Version::parse(&v_info.version) else {
                    continue;
                };
                if !ver.pre.is_empty() && !allow_prerelease {
                    continue;
                }
                if !reqs.iter().all(|r| r.matches(&ver)) {
                    continue;
                }
                if !is_sdk_compatible(v_info.sdk.as_deref(), sdk_version) {
                    if sdk_incompatible.is_none() {
                        sdk_incompatible = Some((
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
                    project_sdk,
                ) {
                    if project_sdk_incompatible.is_none() {
                        project_sdk_incompatible = Some(err);
                    }
                    continue;
                }
                extra.push((ver, v_info.clone()));
            }
            extra.sort_by(|a, b| b.0.cmp(&a.0));
            for (_, v_info) in extra {
                seen_versions.insert(v_info.version.clone());
                candidates.push(v_info);
            }
        }

        if candidates.is_empty() {
            if let Some(err) = project_sdk_incompatible {
                return Err(err);
            }
            if let Some((ver, req_sdk)) = sdk_incompatible {
                return Err(format!(
                    "No compatible versions found for '{}' satisfying [{}]: v{} requires Pace SDK {}, but current SDK is {}",
                    name,
                    format_reqs(reqs),
                    ver,
                    req_sdk,
                    sdk_version
                ));
            }
            return Err(format!(
                "Version conflict or missing release: no version of '{}' satisfies constraints [{}]",
                name,
                format_reqs(reqs)
            ));
        }

        Ok(candidates)
    }

    fn backtrack_solve<'a>(
        &'a mut self,
        constraints: &'a HashMap<String, Vec<VersionConstraint>>,
        ctx: &'a SolveCtx<'a>,
        selected: &'a mut RegistrySelectedMap,
        steps: &'a mut usize,
    ) -> Pin<Box<dyn Future<Output = Result<RegistrySelectedMap, String>> + Send + 'a>> {
        let SolveCtx {
            expected_sources,
            local_packages,
            sdk_version,
            project_sdk,
            prefer_locked,
            unlocked_pkgs,
        } = *ctx;
        Box::pin(async move {
            *steps += 1;
            if *steps > MAX_SOLVER_STEPS {
                return Err(
                    "Cyclic or overly complex dependency version constraint graph exceeded solver step limit"
                        .to_string(),
                );
            }

            let next_pkg = constraints
                .keys()
                .filter(|name| !local_packages.contains_key(*name) && !selected.contains_key(*name))
                .min()
                .cloned();

            let Some(name) = next_pkg else {
                return Ok(selected.clone());
            };

            let reqs = constraints.get(&name).cloned().unwrap_or_default();
            let mut candidates = self
                .build_candidate_list(
                    &name,
                    &reqs,
                    prefer_locked,
                    unlocked_pkgs,
                    sdk_version,
                    project_sdk,
                )
                .await?;

            // If only a fast-path locked candidate was tried initially and failed, allow fallback to full registry list
            let had_single_locked = prefer_locked
                && unlocked_pkgs.is_none_or(|s| !s.contains(&name))
                && candidates.len() == 1
                && !self.info_cache.contains_key(&name);

            let mut tried_idx = 0usize;
            let mut last_err: Option<String> = None;

            loop {
                if tried_idx >= candidates.len() {
                    if had_single_locked && !self.offline {
                        // Fetch full registry metadata for fallback candidates
                        if let Ok(info) = self.get_package_info(&name).await {
                            let allow_pre =
                                reqs.iter().any(|r| version_req_allows_prerelease(Some(r)));
                            let first_ver = candidates[0].version.clone();
                            let mut extra: Vec<(Version, VersionInfo)> = info
                                .version_info
                                .into_iter()
                                .filter(|v| !v.yanked && v.version != first_ver)
                                .filter_map(|v| {
                                    let ver = Version::parse(&v.version).ok()?;
                                    if (!ver.pre.is_empty() && !allow_pre)
                                        || !reqs.iter().all(|r| r.matches(&ver))
                                        || !is_sdk_compatible(v.sdk.as_deref(), sdk_version)
                                        || ensure_dep_sdk_compatible(
                                            &name,
                                            &v.version,
                                            v.sdk.as_deref(),
                                            project_sdk,
                                        )
                                        .is_err()
                                    {
                                        return None;
                                    }
                                    Some((ver, v))
                                })
                                .collect();
                            extra.sort_by(|a, b| b.0.cmp(&a.0));
                            if !extra.is_empty() {
                                for (_, v) in extra {
                                    candidates.push(v);
                                }
                                continue;
                            }
                        }
                    }
                    break;
                }

                let cand = candidates[tried_idx].clone();
                tried_idx += 1;

                // Parse dependencies of this candidate and check for immediate compatibility conflicts
                let mut parsed_sub_deps: Vec<(String, VersionConstraint)> = Vec::new();
                let mut sub_conflict: Option<String> = None;
                let mut sorted_deps: BTreeMap<String, String> = BTreeMap::new();
                for (dep_name, dep_ver) in &cand.dependencies {
                    sorted_deps.insert(dep_name.clone(), dep_ver.clone());
                }

                for (dep_name, dep_ver_str) in sorted_deps {
                    let dep_req = match VersionConstraint::parse(&dep_ver_str) {
                        Ok(r) => r,
                        Err(e) => {
                            sub_conflict = Some(format!(
                                "Package '{}' v{} declares invalid version constraint '{}' for '{}': {}",
                                name, cand.version, dep_ver_str, dep_name, e
                            ));
                            break;
                        }
                    };

                    if let Some(DepSource::Local(_)) = expected_sources.get(&dep_name) {
                        if let Some((local_pkg, _)) = local_packages.get(&dep_name)
                            && let Ok(lver) = Version::parse(&local_pkg.version)
                            && !dep_req.matches(&lver)
                        {
                            sub_conflict = Some(format!(
                                "Dependency conflict on local package '{}': v{} does not satisfy '{}' required by '{}' v{}",
                                dep_name, local_pkg.version, dep_ver_str, name, cand.version
                            ));
                            break;
                        }
                    } else if let Some((already_sel, _)) = selected.get(&dep_name)
                        && let Ok(sel_ver) = Version::parse(&already_sel.version)
                        && !dep_req.matches(&sel_ver)
                    {
                        sub_conflict = Some(format!(
                            "Dependency conflict on '{}': '{}' v{} requires '{}', incompatible with selected v{}",
                            dep_name, name, cand.version, dep_ver_str, already_sel.version
                        ));
                        break;
                    }
                    parsed_sub_deps.push((dep_name, dep_req));
                }

                if let Some(err) = sub_conflict {
                    if last_err.is_none() {
                        last_err = Some(err);
                    }
                    continue;
                }

                let mut next_constraints = constraints.clone();
                for (dep_name, dep_req) in &parsed_sub_deps {
                    add_constraint(&mut next_constraints, dep_name, dep_req.clone());
                }
                selected.insert(name.clone(), (cand, parsed_sub_deps));

                match self
                    .backtrack_solve(&next_constraints, ctx, selected, steps)
                    .await
                {
                    Ok(sol) => return Ok(sol),
                    Err(e) => {
                        selected.remove(&name);
                        if last_err.is_none() {
                            last_err = Some(e);
                        }
                    }
                }
            }

            Err(last_err.unwrap_or_else(|| {
                format!(
                    "Version conflict involving '{}' with constraints [{}]",
                    name,
                    format_reqs(&reqs)
                )
            }))
        })
    }

    pub fn write_lockfile(&self, path: &Path, lock: &PaceLock) -> Result<(), String> {
        let toml_str = toml::to_string(lock).map_err(|e| e.to_string())?;
        if let Ok(existing) = fs::read_to_string(path)
            && existing == toml_str
        {
            return Ok(());
        }
        fs::write(path, toml_str).map_err(|e| e.to_string())
    }

    pub fn read_lockfile(path: &Path) -> Result<PaceLock, String> {
        let content = fs::read_to_string(path).map_err(|e| e.to_string())?;
        toml::from_str(&content).map_err(|e| e.to_string())
    }
}

fn detect_local_cycles(local_packages: &LocalResolvedMap) -> Result<(), String> {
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

fn static_index_key(name: &str) -> String {
    let lower = name.trim().to_ascii_lowercase();
    match lower.len() {
        1 => format!("index/1/{}.json", lower),
        2 => format!("index/2/{}.json", lower),
        3 => format!("index/3/{}/{}.json", &lower[..1], lower),
        _ => format!("index/{}/{}/{}.json", &lower[..2], &lower[2..4], lower),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sdk_compatibility() {
        let sdk = Version::new(0, 1, 0);
        assert!(is_sdk_compatible(None, &sdk));
        assert!(is_sdk_compatible(Some(">=0.1.0"), &sdk));
        assert!(is_sdk_compatible(Some(">=0.1.0 <1.0.0"), &sdk));
        assert!(is_sdk_compatible(Some("^0.1.0"), &sdk));
        assert!(!is_sdk_compatible(Some(">=0.2.0"), &sdk));
        assert!(!is_sdk_compatible(Some("not-a-semver"), &sdk));
    }

    #[test]
    fn test_minimum_constraint_no_false_positive_on_greater() {
        let gt_req = VersionConstraint::parse(">0.5.0").unwrap();
        let min_v = minimum_constraint_version(&gt_req);
        assert!(gt_req.matches(&min_v));

        let wildcard_req = VersionConstraint::parse("*").unwrap();
        let dep_req = VersionConstraint::parse(">=0.5.0").unwrap();
        assert!(!dep_req.matches(&minimum_constraint_version(&wildcard_req)));
    }

    #[test]
    fn test_ensure_dep_sdk_compatible_rejects_stricter_dep() {
        assert!(ensure_dep_sdk_compatible("semver", "0.1.0", Some(">=0.1.0"), ">=0.1.0").is_ok());
        assert!(ensure_dep_sdk_compatible("semver", "0.1.0", Some(">=0.1.0"), ">=0.2.0").is_ok());
        let err =
            ensure_dep_sdk_compatible("semver", "0.1.0", Some(">=0.2.0"), ">=0.1.0").unwrap_err();
        assert!(err.contains("stricter than this project's [environment].sdk"));
    }

    #[test]
    fn test_cached_info_ignores_tmp_and_files() {
        let dir = std::env::temp_dir().join(format!("pace_cache_scan_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("my_pkg-0.2.0")).unwrap();
        fs::write(
            dir.join("my_pkg-0.2.0/pace.toml"),
            "[package]\nname = \"my_pkg\"\nversion = \"0.2.0\"\n\n[environment]\nsdk = \">=0.5.0 <1.0.0\"\n",
        )
        .unwrap();
        fs::create_dir_all(dir.join("my_pkg-0.3.0-alpha.tmp")).unwrap();
        fs::write(dir.join("my_pkg-0.9.0"), "not a directory").unwrap();

        let info = DependencyResolver::read_cached_package_info_from_dir(&dir, "my_pkg").unwrap();
        let _ = fs::remove_dir_all(&dir);

        assert_eq!(info.version_info.len(), 1);
        assert_eq!(info.version_info[0].version, "0.2.0");
        assert_eq!(info.version_info[0].sdk.as_deref(), Some(">=0.5.0 <1.0.0"));
    }

    #[tokio::test]
    async fn test_resolve_prunes_stale_lock_and_follows_local_transitive_deps() {
        let base = std::env::temp_dir().join(format!("pace_local_res_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let app_dir = base.join("app");
        let lib_a = base.join("lib_a");
        let lib_b = base.join("lib_b");
        fs::create_dir_all(&app_dir).unwrap();
        fs::create_dir_all(&lib_a).unwrap();
        fs::create_dir_all(&lib_b).unwrap();

        fs::write(
            lib_b.join("pace.toml"),
            "[package]\nname = \"lib_b\"\nversion = \"0.2.1\"\n\n[environment]\nsdk = \">=0.1.0\"\n",
        )
        .unwrap();
        fs::write(
            lib_a.join("pace.toml"),
            "[package]\nname = \"lib_a\"\nversion = \"0.4.2\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\nlib_b = { path = \"../lib_b\" }\n",
        )
        .unwrap();
        let app_manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\nlib_a = { version = \"^0.4.0\", path = \"../lib_a\" }\n";
        fs::write(app_dir.join("pace.toml"), app_manifest).unwrap();

        let toml = parse_manifest(&app_dir.join("pace.toml")).unwrap();
        let mut stale = BTreeMap::new();
        stale.insert(
            "removed_pkg".to_string(),
            LockedPackage {
                version: "1.0.0".to_string(),
                source: Some("registry".to_string()),
                checksum: None,
                dependencies: Vec::new(),
                dev: false,
            },
        );

        let mut resolver = DependencyResolver::new();
        resolver.load_lock(PaceLock {
            version: PACE_LOCK_VERSION,
            packages: stale,
        });
        let lock = resolver
            .resolve_from_dir(&toml, &app_dir, true)
            .await
            .unwrap();
        let _ = fs::remove_dir_all(&base);

        assert!(!lock.packages.contains_key("removed_pkg"));
        assert_eq!(lock.packages["lib_a"].version, "0.4.2");
        assert_eq!(lock.packages["lib_b"].version, "0.2.1");
        assert!(!lock.packages["lib_a"].dev);
    }

    #[tokio::test]
    async fn test_resolve_update_refreshes_stale_registry_hint() {
        let mut hints = BTreeMap::new();
        hints.insert(
            "demo_pkg".to_string(),
            LockedPackage {
                version: "0.1.0".to_string(),
                source: Some("registry".to_string()),
                checksum: Some("oldsum".to_string()),
                dependencies: Vec::new(),
                dev: false,
            },
        );

        let mut resolver = DependencyResolver::new();
        resolver.load_lock(PaceLock {
            version: PACE_LOCK_VERSION,
            packages: hints,
        });
        resolver.info_cache.insert(
            "demo_pkg".to_string(),
            RegistryResponse {
                latest_version: Some("0.2.0".to_string()),
                version_info: vec![
                    VersionInfo {
                        version: "0.2.0".to_string(),
                        dependencies: HashMap::new(),
                        tarball_sha256: Some("breaking".to_string()),
                        sdk: Some(">=0.1.0".to_string()),
                        yanked: false,
                        provenance: None,
                    },
                    VersionInfo {
                        version: "0.1.5".to_string(),
                        dependencies: HashMap::new(),
                        tarball_sha256: Some("newsum".to_string()),
                        sdk: Some(">=0.1.0".to_string()),
                        yanked: false,
                        provenance: None,
                    },
                    VersionInfo {
                        version: "0.1.0".to_string(),
                        dependencies: HashMap::new(),
                        tarball_sha256: Some("oldsum".to_string()),
                        sdk: Some(">=0.1.0".to_string()),
                        yanked: false,
                        provenance: None,
                    },
                ],
            },
        );

        let toml: PaceToml = toml::from_str(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\ndemo_pkg = \"^0.1.0\"\n",
        )
        .unwrap();

        let pinned = resolver
            .resolve_with_options(&toml, None, true)
            .await
            .unwrap();
        assert_eq!(pinned.packages["demo_pkg"].version, "0.1.0");

        let updated = resolver
            .resolve_with_options(&toml, None, false)
            .await
            .unwrap();
        assert_eq!(updated.packages["demo_pkg"].version, "0.1.5");
        assert_eq!(
            updated.packages["demo_pkg"].checksum.as_deref(),
            Some("newsum")
        );
    }

    #[tokio::test]
    async fn test_backtracking_diamond_and_no_orphans() {
        let mut resolver = DependencyResolver::new();
        // `pkg_a` allows `^1.0.0` of `shared`.
        // `shared 1.5.0` pulls in `orphan_dep`, while `shared 1.3.0` does not.
        // `pkg_b` requires `>=1.0.0 <1.4.0` of `shared`.
        resolver.info_cache.insert(
            "pkg_a".to_string(),
            RegistryResponse {
                latest_version: Some("1.0.0".to_string()),
                version_info: vec![VersionInfo {
                    version: "1.0.0".to_string(),
                    dependencies: HashMap::from([("shared".to_string(), "^1.0.0".to_string())]),
                    tarball_sha256: None,
                    sdk: None,
                    yanked: false,
                    provenance: None,
                }],
            },
        );
        resolver.info_cache.insert(
            "pkg_b".to_string(),
            RegistryResponse {
                latest_version: Some("1.0.0".to_string()),
                version_info: vec![VersionInfo {
                    version: "1.0.0".to_string(),
                    dependencies: HashMap::from([(
                        "shared".to_string(),
                        ">=1.0.0 <1.4.0".to_string(),
                    )]),
                    tarball_sha256: None,
                    sdk: None,
                    yanked: false,
                    provenance: None,
                }],
            },
        );
        resolver.info_cache.insert(
            "shared".to_string(),
            RegistryResponse {
                latest_version: Some("1.5.0".to_string()),
                version_info: vec![
                    VersionInfo {
                        version: "1.5.0".to_string(),
                        dependencies: HashMap::from([(
                            "orphan_dep".to_string(),
                            "1.0.0".to_string(),
                        )]),
                        tarball_sha256: None,
                        sdk: None,
                        yanked: false,
                        provenance: None,
                    },
                    VersionInfo {
                        version: "1.3.0".to_string(),
                        dependencies: HashMap::new(),
                        tarball_sha256: None,
                        sdk: None,
                        yanked: false,
                        provenance: None,
                    },
                ],
            },
        );
        resolver.info_cache.insert(
            "orphan_dep".to_string(),
            RegistryResponse {
                latest_version: Some("1.0.0".to_string()),
                version_info: vec![VersionInfo {
                    version: "1.0.0".to_string(),
                    dependencies: HashMap::new(),
                    tarball_sha256: None,
                    sdk: None,
                    yanked: false,
                    provenance: None,
                }],
            },
        );

        let toml: PaceToml = toml::from_str(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0 <1.0.0\"\n\n[dependencies]\npkg_a = \"1.0.0\"\npkg_b = \"^1.0.0\"\n",
        )
        .unwrap();

        let lock = resolver
            .resolve_with_options(&toml, None, false)
            .await
            .unwrap();
        assert_eq!(lock.packages["shared"].version, "1.3.0");
        assert!(
            !lock.packages.contains_key("orphan_dep"),
            "Backtracking must not leave orphaned sub-deps of rejected shared 1.5.0"
        );
    }

    #[tokio::test]
    async fn test_diamond_conflict_detected() {
        let mut resolver = DependencyResolver::new();
        resolver.info_cache.insert(
            "pkg_a".to_string(),
            RegistryResponse {
                latest_version: Some("1.0.0".to_string()),
                version_info: vec![VersionInfo {
                    version: "1.0.0".to_string(),
                    dependencies: HashMap::from([("shared".to_string(), "^1.0.0".to_string())]),
                    tarball_sha256: None,
                    sdk: None,
                    yanked: false,
                    provenance: None,
                }],
            },
        );
        resolver.info_cache.insert(
            "pkg_b".to_string(),
            RegistryResponse {
                latest_version: Some("1.0.0".to_string()),
                version_info: vec![VersionInfo {
                    version: "1.0.0".to_string(),
                    dependencies: HashMap::from([("shared".to_string(), "^2.0.0".to_string())]),
                    tarball_sha256: None,
                    sdk: None,
                    yanked: false,
                    provenance: None,
                }],
            },
        );
        resolver.info_cache.insert(
            "shared".to_string(),
            RegistryResponse {
                latest_version: Some("2.0.0".to_string()),
                version_info: vec![
                    VersionInfo {
                        version: "2.0.0".to_string(),
                        dependencies: HashMap::new(),
                        tarball_sha256: None,
                        sdk: None,
                        yanked: false,
                        provenance: None,
                    },
                    VersionInfo {
                        version: "1.0.0".to_string(),
                        dependencies: HashMap::new(),
                        tarball_sha256: None,
                        sdk: None,
                        yanked: false,
                        provenance: None,
                    },
                ],
            },
        );

        let toml: PaceToml = toml::from_str(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\npkg_a = \"^1.0.0\"\npkg_b = \"^1.0.0\"\n",
        )
        .unwrap();

        let res = resolver.resolve_with_options(&toml, None, false).await;
        assert!(res.is_err());
        assert!(res.unwrap_err().contains("shared"));
    }

    #[tokio::test]
    async fn test_dev_dependencies_flagged_and_shared_dep_stays_non_dev() {
        let mut resolver = DependencyResolver::new();
        resolver.info_cache.insert(
            "runtime_pkg".to_string(),
            RegistryResponse {
                latest_version: Some("1.0.0".to_string()),
                version_info: vec![VersionInfo {
                    version: "1.0.0".to_string(),
                    dependencies: HashMap::from([("shared".to_string(), "^1.0.0".to_string())]),
                    tarball_sha256: None,
                    sdk: None,
                    yanked: false,
                    provenance: None,
                }],
            },
        );
        resolver.info_cache.insert(
            "test_helper".to_string(),
            RegistryResponse {
                latest_version: Some("1.0.0".to_string()),
                version_info: vec![VersionInfo {
                    version: "1.0.0".to_string(),
                    dependencies: HashMap::from([
                        ("shared".to_string(), "^1.0.0".to_string()),
                        ("dev_only_sub".to_string(), "^1.0.0".to_string()),
                    ]),
                    tarball_sha256: None,
                    sdk: None,
                    yanked: false,
                    provenance: None,
                }],
            },
        );
        for pkg in ["shared", "dev_only_sub"] {
            resolver.info_cache.insert(
                pkg.to_string(),
                RegistryResponse {
                    latest_version: Some("1.0.0".to_string()),
                    version_info: vec![VersionInfo {
                        version: "1.0.0".to_string(),
                        dependencies: HashMap::new(),
                        tarball_sha256: None,
                        sdk: None,
                        yanked: false,
                        provenance: None,
                    }],
                },
            );
        }

        let toml: PaceToml = toml::from_str(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\nruntime_pkg = \"^1.0.0\"\n\n[dev-dependencies]\ntest_helper = \"^1.0.0\"\n",
        )
        .unwrap();

        let lock = resolver
            .resolve_with_options(&toml, None, false)
            .await
            .unwrap();
        assert!(!lock.packages["runtime_pkg"].dev);
        assert!(!lock.packages["shared"].dev);
        assert!(lock.packages["test_helper"].dev);
        assert!(lock.packages["dev_only_sub"].dev);
    }

    #[tokio::test]
    async fn test_resolve_for_single_pkg_update_keeps_others_pinned() {
        let mut hints = BTreeMap::new();
        hints.insert(
            "pkg_a".to_string(),
            LockedPackage {
                version: "1.0.0".to_string(),
                source: Some("registry".to_string()),
                checksum: None,
                dependencies: Vec::new(),
                dev: false,
            },
        );
        hints.insert(
            "pkg_b".to_string(),
            LockedPackage {
                version: "1.0.0".to_string(),
                source: Some("registry".to_string()),
                checksum: None,
                dependencies: Vec::new(),
                dev: false,
            },
        );

        let mut resolver = DependencyResolver::new();
        resolver.load_lock(PaceLock {
            version: PACE_LOCK_VERSION,
            packages: hints,
        });
        for pkg in ["pkg_a", "pkg_b"] {
            resolver.info_cache.insert(
                pkg.to_string(),
                RegistryResponse {
                    latest_version: Some("1.2.0".to_string()),
                    version_info: vec![
                        VersionInfo {
                            version: "1.2.0".to_string(),
                            dependencies: HashMap::new(),
                            tarball_sha256: None,
                            sdk: None,
                            yanked: false,
                            provenance: None,
                        },
                        VersionInfo {
                            version: "1.0.0".to_string(),
                            dependencies: HashMap::new(),
                            tarball_sha256: None,
                            sdk: None,
                            yanked: false,
                            provenance: None,
                        },
                    ],
                },
            );
        }

        let toml: PaceToml = toml::from_str(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\npkg_a = \"^1.0.0\"\npkg_b = \"^1.0.0\"\n",
        )
        .unwrap();

        let lock = resolver
            .resolve_for_update(&toml, Path::new("."), Some("pkg_a"))
            .await
            .unwrap();
        assert_eq!(lock.packages["pkg_a"].version, "1.2.0");
        assert_eq!(lock.packages["pkg_b"].version, "1.0.0");
    }

    #[tokio::test]
    async fn test_nested_local_path_rebasing_and_canonical_dedup() {
        let base = std::env::temp_dir().join(format!("pace_local_rebase_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let app_dir = base.join("app");
        let libs_a = base.join("libs/a");
        let libs_b = base.join("libs/b");
        fs::create_dir_all(&app_dir).unwrap();
        fs::create_dir_all(&libs_a).unwrap();
        fs::create_dir_all(&libs_b).unwrap();

        fs::write(
            libs_b.join("pace.toml"),
            "[package]\nname = \"pkg_b\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n",
        )
        .unwrap();
        fs::write(
            libs_a.join("pace.toml"),
            "[package]\nname = \"pkg_a\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\npkg_b = { path = \"../b\" }\n",
        )
        .unwrap();
        fs::write(
            app_dir.join("pace.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\npkg_a = { path = \"../libs/a\" }\npkg_b = { path = \"./../libs/b\" }\n",
        )
        .unwrap();

        let toml = parse_manifest(&app_dir.join("pace.toml")).unwrap();
        let mut resolver = DependencyResolver::new();
        let lock = resolver
            .resolve_from_dir(&toml, &app_dir, true)
            .await
            .unwrap();
        assert_eq!(
            lock.packages["pkg_b"].source.as_deref(),
            Some("local+../libs/b")
        );
        assert!(lock.packages.contains_key("pkg_a"));
        assert_eq!(
            app_dir.join("../libs/b").canonicalize().unwrap(),
            libs_b.canonicalize().unwrap()
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn test_local_cycle_name_mismatch_and_fast_path() {
        let base = std::env::temp_dir().join(format!("pace_local_cycle_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let app_dir = base.join("app");
        let lib_a = base.join("lib_a");
        let lib_b = base.join("lib_b");
        fs::create_dir_all(&app_dir).unwrap();
        fs::create_dir_all(&lib_a).unwrap();
        fs::create_dir_all(&lib_b).unwrap();

        // 1. Cycle: app -> lib_a -> lib_b -> lib_a
        fs::write(
            lib_a.join("pace.toml"),
            "[package]\nname = \"lib_a\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\nlib_b = { path = \"../lib_b\" }\n",
        )
        .unwrap();
        fs::write(
            lib_b.join("pace.toml"),
            "[package]\nname = \"lib_b\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\nlib_a = { path = \"../lib_a\" }\n",
        )
        .unwrap();
        fs::write(
            app_dir.join("pace.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\nlib_a = { path = \"../lib_a\" }\n",
        )
        .unwrap();

        let toml = parse_manifest(&app_dir.join("pace.toml")).unwrap();
        let mut resolver = DependencyResolver::new();
        let cycle_err = resolver
            .resolve_from_dir(&toml, &app_dir, true)
            .await
            .unwrap_err();
        assert!(
            cycle_err.contains("Circular local dependency"),
            "{}",
            cycle_err
        );

        // 2. Break cycle and test fast-path hit + invalidation on local manifest edit
        fs::write(
            lib_b.join("pace.toml"),
            "[package]\nname = \"lib_b\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n",
        )
        .unwrap();
        let lock = resolver
            .resolve_from_dir(&toml, &app_dir, true)
            .await
            .unwrap();
        assert_eq!(lock.version, PACE_LOCK_VERSION);
        assert_eq!(
            lock.packages["lib_a"].dependencies,
            vec!["lib_b".to_string()]
        );

        let cache = crate::cache::CacheManager::new();
        assert!(try_fast_path_lock(&toml, &app_dir, &lock, &cache).is_some());

        // Bump lib_b version -> fast-path must invalidate
        fs::write(
            lib_b.join("pace.toml"),
            "[package]\nname = \"lib_b\"\nversion = \"0.2.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n",
        )
        .unwrap();
        assert!(try_fast_path_lock(&toml, &app_dir, &lock, &cache).is_none());

        // 3. Mismatched dep key vs package.name must fail
        fs::write(
            app_dir.join("pace.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\nwrong_key = { path = \"../lib_b\" }\n",
        )
        .unwrap();
        let bad_toml = parse_manifest(&app_dir.join("pace.toml")).unwrap();
        let mismatch_err = resolver
            .resolve_from_dir(&bad_toml, &app_dir, true)
            .await
            .unwrap_err();
        assert!(
            mismatch_err.contains("package name must match dependency key"),
            "{}",
            mismatch_err
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn static_index_key_shards_like_crates_io() {
        assert_eq!(static_index_key("a"), "index/1/a.json");
        assert_eq!(static_index_key("io"), "index/2/io.json");
        assert_eq!(static_index_key("jwt"), "index/3/j/jwt.json");
        assert_eq!(static_index_key("semver"), "index/se/mv/semver.json");
        assert_eq!(static_index_key("Pace_HTTP"), "index/pa/ce/pace_http.json");
    }
}
