use reqwest::Client;
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::{PaceToml, pace_home_dir, parse_manifest, validate_package_name};

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct PaceLock {
    pub packages: BTreeMap<String, LockedPackage>,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct LockedPackage {
    pub version: String,
    pub source: Option<String>,
    pub checksum: Option<String>,
}

pub struct DependencyResolver {
    client: Client,
    registry_url: String,
    locked_hints: BTreeMap<String, LockedPackage>,
    info_cache: HashMap<String, RegistryResponse>,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Deserialize)]
pub struct RegistryResponse {
    pub latest_version: Option<String>,
    pub version_info: Vec<VersionInfo>,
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DepSource {
    Registry,
    Local(String),
}

pub fn build_http_client() -> Client {
    Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap_or_else(|_| Client::new())
}

pub fn current_sdk_version() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or_else(|_| Version::new(0, 5, 0))
}

pub fn is_sdk_compatible(sdk_req: Option<&str>, sdk_version: &Version) -> bool {
    let Some(req_str) = sdk_req.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    match VersionReq::parse(req_str) {
        Ok(req) => req.matches(sdk_version),
        Err(_) => false,
    }
}

pub fn version_req_allows_prerelease(req: Option<&VersionReq>) -> bool {
    match req {
        Some(r) => r.comparators.iter().any(|c| !c.pre.is_empty()),
        None => false,
    }
}

fn minimum_comparator_version(req: &VersionReq) -> Version {
    req.comparators
        .iter()
        .filter_map(|c| match c.op {
            semver::Op::Wildcard => Some(Version::new(0, 0, 0)),
            semver::Op::Greater => {
                let mut v = Version::new(c.major, c.minor.unwrap_or(0), c.patch.unwrap_or(0));
                // Increment patch slightly so `>0.5.0` produces a representative sample >0.5.0
                v.patch = v.patch.saturating_add(1);
                Some(v)
            }
            semver::Op::GreaterEq | semver::Op::Caret | semver::Op::Tilde | semver::Op::Exact => {
                let mut v = Version::new(c.major, c.minor.unwrap_or(0), c.patch.unwrap_or(0));
                v.pre = c.pre.clone();
                Some(v)
            }
            _ => None,
        })
        .min()
        .unwrap_or_else(|| Version::new(0, 0, 0))
}

fn warn_if_stricter_sdk(pkg_name: &str, version: &str, dep_sdk: Option<&str>, project_sdk: &str) {
    let Some(dep_sdk_str) = dep_sdk.map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    if dep_sdk_str == project_sdk.trim() {
        return;
    }
    let Ok(dep_req) = VersionReq::parse(dep_sdk_str) else {
        return;
    };
    let Ok(proj_req) = VersionReq::parse(project_sdk.trim()) else {
        return;
    };
    let proj_min = minimum_comparator_version(&proj_req);
    if !dep_req.matches(&proj_min) {
        eprintln!(
            "warning: {} v{} requires Pace SDK {}, which is stricter than this project's sdk constraint ({})",
            pkg_name, version, dep_sdk_str, project_sdk
        );
    }
}

impl Default for DependencyResolver {
    fn default() -> Self {
        Self::new()
    }
}

impl DependencyResolver {
    pub fn new() -> Self {
        Self {
            client: build_http_client(),
            registry_url: env::var("PACE_REGISTRY_URL")
                .unwrap_or_else(|_| "https://pace-registry.pace-lang.workers.dev/api/packages".to_string()),
            locked_hints: BTreeMap::new(),
            info_cache: HashMap::new(),
        }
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
                    && Version::parse(ver_str).is_ok()
                {
                    let mut deps = HashMap::new();
                    let mut dep_sdk = None;
                    if let Ok(manifest) = parse_manifest(&path.join("pace.toml")) {
                        dep_sdk = Some(manifest.environment.sdk);
                        for (dname, dep) in manifest.dependencies {
                            if let Some(v) = dep.version() {
                                deps.insert(dname, v.to_string());
                            }
                        }
                    }
                    v_info.push(VersionInfo {
                        version: ver_str.to_string(),
                        dependencies: deps,
                        tarball_sha256: None,
                        sdk: dep_sdk,
                        yanked: false,
                    });
                }
            }
        }

        if v_info.is_empty() {
            return Err(format!(
                "Failed to find package '{}' in local cache",
                name
            ));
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
            Err(net_err) => {
                // Only fall back to local cache when the registry cannot be reached (offline)
                self.read_cached_package_info(name).map_err(|_| {
                    format!(
                        "Failed to fetch package '{}' from registry ({}) and not present in local cache",
                        name, net_err
                    )
                })
            }
        }
    }

    /// Resolves dependencies, reusing locked versions when compatible unless `refresh_locked` is true.
    pub async fn resolve(&mut self, toml: &PaceToml) -> Result<PaceLock, String> {
        self.resolve_with_options(toml, None, true).await
    }

    pub async fn resolve_from_dir(
        &mut self,
        toml: &PaceToml,
        root_dir: &Path,
        prefer_locked: bool,
    ) -> Result<PaceLock, String> {
        self.resolve_with_options(toml, Some(root_dir), prefer_locked).await
    }

    async fn resolve_with_options(
        &mut self,
        toml: &PaceToml,
        root_dir: Option<&Path>,
        prefer_locked: bool,
    ) -> Result<PaceLock, String> {
        let sdk_version = current_sdk_version();

        // Ordered deterministic queue of (name, req_str_opt, local_path_opt, base_dir_for_rel_path)
        let mut pending: Vec<(String, Option<String>, Option<String>, Option<PathBuf>)> = Vec::new();
        let mut root_deps: BTreeMap<String, _> = BTreeMap::new();
        for (name, dep) in &toml.dependencies {
            root_deps.insert(name.clone(), dep.clone());
        }
        for (name, dep) in &toml.dev_dependencies {
            root_deps.entry(name.clone()).or_insert_with(|| dep.clone());
        }

        for (name, dep) in root_deps {
            pending.push((
                name,
                dep.version().map(|s| s.to_string()),
                dep.path().map(|s| s.to_string()),
                root_dir.map(|p| p.to_path_buf()),
            ));
        }

        let mut constraints: HashMap<String, Vec<VersionReq>> = HashMap::new();
        let mut expected_sources: HashMap<String, DepSource> = HashMap::new();
        let mut resolved: BTreeMap<String, LockedPackage> = BTreeMap::new();
        let mut expanded_edges: HashSet<(String, String)> = HashSet::new();
        let mut selection_counts: HashMap<String, usize> = HashMap::new();

        // Simple FIFO processing (reverse or index cursor) so order is deterministic
        let mut idx = 0;
        while idx < pending.len() {
            let (name, version_req_str, path_opt, base_dir) = pending[idx].clone();
            idx += 1;

            let req = version_req_str
                .as_deref()
                .map(|s| {
                    VersionReq::parse(s).map_err(|e| {
                        format!("Invalid version requirement '{}' for {}: {}", s, name, e)
                    })
                })
                .transpose()?;

            let desired_source = match &path_opt {
                Some(p) => DepSource::Local(p.clone()),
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

            if let Some(r) = req.clone() {
                let list = constraints.entry(name.clone()).or_default();
                if !list.iter().any(|existing| existing == &r) {
                    list.push(r);
                }
            }

            // Local path dependency
            if let Some(raw_path) = path_opt {
                if resolved.contains_key(&name) {
                    if let Some(existing) = resolved.get(&name)
                        && let Ok(ver) = Version::parse(&existing.version)
                        && let Some(reqs) = constraints.get(&name)
                        && !reqs.iter().all(|r| r.matches(&ver))
                    {
                        return Err(format!(
                            "Local dependency '{}' v{} does not satisfy required constraint {:?}",
                            name, existing.version, reqs
                        ));
                    }
                    continue;
                }

                let local_root = match base_dir {
                    Some(dir) => dir.join(&raw_path),
                    None => PathBuf::from(&raw_path),
                };
                let manifest_path = local_root.join("pace.toml");
                if !local_root.exists() || !manifest_path.exists() {
                    return Err(format!(
                        "Local path dependency '{}' not found at {}",
                        name,
                        local_root.display()
                    ));
                }

                let local_toml = parse_manifest(&manifest_path)?;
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
                        "Local dependency '{}' v{} does not satisfy constraint {:?}",
                        name, local_toml.package.version, reqs
                    ));
                }

                if !is_sdk_compatible(Some(&local_toml.environment.sdk), &sdk_version) {
                    return Err(format!(
                        "Local dependency '{}' v{} requires Pace SDK {}, but current SDK is {}",
                        name, local_toml.package.version, local_toml.environment.sdk, sdk_version
                    ));
                }
                warn_if_stricter_sdk(
                    &name,
                    &local_toml.package.version,
                    Some(&local_toml.environment.sdk),
                    &toml.environment.sdk,
                );

                resolved.insert(
                    name.clone(),
                    LockedPackage {
                        version: local_toml.package.version.clone(),
                        source: Some(format!("local+{}", raw_path)),
                        checksum: None,
                    },
                );

                if expanded_edges.insert((name.clone(), local_toml.package.version.clone())) {
                    let mut sub_deps: BTreeMap<String, _> = BTreeMap::new();
                    for (dname, dspec) in local_toml.dependencies {
                        sub_deps.insert(dname, dspec);
                    }
                    for (dname, dspec) in sub_deps {
                        pending.push((
                            dname,
                            dspec.version().map(|s| s.to_string()),
                            dspec.path().map(|s| s.to_string()),
                            Some(local_root.clone()),
                        ));
                    }
                }
                continue;
            }

            // Registry dependency: check if already selected & satisfies all accumulated constraints
            let all_reqs = constraints.get(&name).cloned().unwrap_or_default();
            if let Some(existing) = resolved.get(&name)
                && existing.source.as_deref() == Some("registry")
                && let Ok(existing_ver) = Version::parse(&existing.version)
                && all_reqs.iter().all(|r| r.matches(&existing_ver))
            {
                continue;
            }

            // Check locked hint in local cache first when `prefer_locked` (fast, zero-network pinned builds)
            let mut chosen: Option<VersionInfo> = None;
            if prefer_locked
                && let Some(hint) = self.locked_hints.get(&name)
                && hint.source.as_deref() == Some("registry")
                && let Ok(hint_ver) = Version::parse(&hint.version)
                && all_reqs.iter().all(|r| r.matches(&hint_ver))
                && let Ok(cached_info) = self.read_cached_package_info(&name)
                && let Some(matched) = cached_info
                    .version_info
                    .into_iter()
                    .find(|v| v.version == hint.version)
                && is_sdk_compatible(matched.sdk.as_deref(), &sdk_version)
            {
                chosen = Some(VersionInfo {
                    version: matched.version,
                    dependencies: matched.dependencies,
                    tarball_sha256: hint.checksum.clone(),
                    sdk: matched.sdk,
                    yanked: false,
                });
            }

            let mut registry_versions_count = 16usize;
            if chosen.is_none() {
                let info = self.get_package_info(&name).await?;
                registry_versions_count = info.version_info.len();

                if prefer_locked
                    && let Some(hint) = self.locked_hints.get(&name)
                    && hint.source.as_deref() == Some("registry")
                    && let Ok(hint_ver) = Version::parse(&hint.version)
                    && all_reqs.iter().all(|r| r.matches(&hint_ver))
                    && let Some(matched) = info
                        .version_info
                        .iter()
                        .find(|v| !v.yanked && v.version == hint.version)
                    && is_sdk_compatible(matched.sdk.as_deref(), &sdk_version)
                {
                    chosen = Some(matched.clone());
                }

                if chosen.is_none() {
                    let allow_prerelease = all_reqs
                        .iter()
                        .any(|r| version_req_allows_prerelease(Some(r)));
                    let mut highest_ver: Option<Version> = None;
                    let mut sdk_incompatible: Option<(String, String)> = None;

                    for v_info in &info.version_info {
                        if v_info.yanked {
                            continue;
                        }
                        let ver = match Version::parse(&v_info.version) {
                            Ok(v) => v,
                            Err(_) => continue,
                        };
                        if !ver.pre.is_empty() && !allow_prerelease {
                            continue;
                        }
                        if !all_reqs.iter().all(|r| r.matches(&ver)) {
                            continue;
                        }
                        if !is_sdk_compatible(v_info.sdk.as_deref(), &sdk_version) {
                            if sdk_incompatible.is_none() {
                                sdk_incompatible = Some((
                                    v_info.version.clone(),
                                    v_info.sdk.clone().unwrap_or_default(),
                                ));
                            }
                            continue;
                        }
                        if highest_ver.as_ref().is_none_or(|hv| ver > *hv) {
                            highest_ver = Some(ver);
                            chosen = Some(v_info.clone());
                        }
                    }

                    if chosen.is_none() {
                        if let Some((ver, req_sdk)) = sdk_incompatible {
                            return Err(format!(
                                "No compatible versions found for '{}' satisfying {:?}: v{} requires Pace SDK {}, but current SDK is {}",
                                name, all_reqs, ver, req_sdk, sdk_version
                            ));
                        }
                        return Err(format!(
                            "Version conflict or missing release: no version of '{}' satisfies constraints {:?}",
                            name, all_reqs
                        ));
                    }
                }
            }

            let best_match = chosen.expect("checked Some above");
            let count = selection_counts.entry(name.clone()).or_insert(0);
            *count += 1;
            if *count > registry_versions_count.saturating_mul(2).max(16) {
                return Err(format!(
                    "Cyclic or irreconcilable dependency version conflict involving '{}'",
                    name
                ));
            }

            warn_if_stricter_sdk(
                &name,
                &best_match.version,
                best_match.sdk.as_deref(),
                &toml.environment.sdk,
            );

            resolved.insert(
                name.clone(),
                LockedPackage {
                    version: best_match.version.clone(),
                    source: Some("registry".to_string()),
                    checksum: best_match.tarball_sha256.clone(),
                },
            );

            if expanded_edges.insert((name.clone(), best_match.version.clone())) {
                let mut sub_deps: BTreeMap<String, String> = BTreeMap::new();
                for (dep_name, dep_ver) in best_match.dependencies {
                    sub_deps.insert(dep_name, dep_ver);
                }
                for (dep_name, dep_ver) in sub_deps {
                    pending.push((dep_name, Some(dep_ver), None, None));
                }
            }
        }

        Ok(PaceLock { packages: resolved })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sdk_compatibility() {
        let sdk = Version::new(0, 5, 0);
        assert!(is_sdk_compatible(None, &sdk));
        assert!(is_sdk_compatible(Some(">=0.1.0"), &sdk));
        assert!(is_sdk_compatible(Some(">=0.5.0"), &sdk));
        assert!(!is_sdk_compatible(Some(">=0.6.0"), &sdk));
        assert!(!is_sdk_compatible(Some("not-a-semver"), &sdk));
    }

    #[test]
    fn test_minimum_comparator_no_false_positive_on_greater() {
        let gt_req = VersionReq::parse(">0.5.0").unwrap();
        let min_v = minimum_comparator_version(&gt_req);
        assert!(gt_req.matches(&min_v));

        let wildcard_req = VersionReq::parse("*").unwrap();
        let dep_req = VersionReq::parse(">=0.5.0").unwrap();
        assert!(!dep_req.matches(&minimum_comparator_version(&wildcard_req)));
    }

    #[test]
    fn test_cached_info_ignores_tmp_and_files() {
        let dir = std::env::temp_dir().join(format!("pace_cache_scan_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("my_pkg-0.2.0")).unwrap();
        fs::write(
            dir.join("my_pkg-0.2.0/pace.toml"),
            "[package]\nname = \"my_pkg\"\nversion = \"0.2.0\"\n\n[environment]\nsdk = \">=0.5.0\"\n",
        )
        .unwrap();
        fs::create_dir_all(dir.join("my_pkg-0.3.0-alpha.tmp")).unwrap();
        fs::write(dir.join("my_pkg-0.9.0"), "not a directory").unwrap();

        let info = DependencyResolver::read_cached_package_info_from_dir(&dir, "my_pkg").unwrap();
        let _ = fs::remove_dir_all(&dir);

        assert_eq!(info.version_info.len(), 1);
        assert_eq!(info.version_info[0].version, "0.2.0");
        assert_eq!(info.version_info[0].sdk.as_deref(), Some(">=0.5.0"));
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
            },
        );

        let mut resolver = DependencyResolver::new();
        resolver.load_lock(PaceLock { packages: stale });
        let lock = resolver.resolve_from_dir(&toml, &app_dir, true).await.unwrap();
        let _ = fs::remove_dir_all(&base);

        assert!(!lock.packages.contains_key("removed_pkg"));
        assert_eq!(lock.packages["lib_a"].version, "0.4.2");
        assert_eq!(lock.packages["lib_b"].version, "0.2.1");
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
            },
        );

        let mut resolver = DependencyResolver::new();
        resolver.load_lock(PaceLock { packages: hints });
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
                    },
                    VersionInfo {
                        version: "0.1.5".to_string(),
                        dependencies: HashMap::new(),
                        tarball_sha256: Some("newsum".to_string()),
                        sdk: Some(">=0.1.0".to_string()),
                        yanked: false,
                    },
                    VersionInfo {
                        version: "0.1.0".to_string(),
                        dependencies: HashMap::new(),
                        tarball_sha256: Some("oldsum".to_string()),
                        sdk: Some(">=0.1.0".to_string()),
                        yanked: false,
                    },
                ],
            },
        );

        let toml: PaceToml = toml::from_str(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\ndemo_pkg = \"^0.1.0\"\n",
        )
        .unwrap();

        // With prefer_locked = true (normal build/install), keeps pinned 0.1.0
        let pinned = resolver.resolve_with_options(&toml, None, true).await.unwrap();
        assert_eq!(pinned.packages["demo_pkg"].version, "0.1.0");

        // With prefer_locked = false (update), updates to 0.1.5 without jumping to breaking 0.2.0!
        let updated = resolver.resolve_with_options(&toml, None, false).await.unwrap();
        assert_eq!(updated.packages["demo_pkg"].version, "0.1.5");
        assert_eq!(updated.packages["demo_pkg"].checksum.as_deref(), Some("newsum"));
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
                    },
                    VersionInfo {
                        version: "1.0.0".to_string(),
                        dependencies: HashMap::new(),
                        tarball_sha256: None,
                        sdk: None,
                        yanked: false,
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
}
