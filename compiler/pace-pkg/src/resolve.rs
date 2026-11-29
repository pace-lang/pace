use reqwest::Client;
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::Path;

use crate::PaceToml;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct PaceLock {
    pub packages: HashMap<String, LockedPackage>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct LockedPackage {
    pub version: String,
    pub source: Option<String>,
    pub checksum: Option<String>,
}

pub struct DependencyResolver {
    client: Client,
    registry_url: String,
    resolved: HashMap<String, LockedPackage>,
}

#[allow(dead_code)]
#[derive(Deserialize)]
pub struct RegistryResponse {
    pub latest_version: Option<String>,
    pub version_info: Vec<VersionInfo>,
}

#[derive(Deserialize)]
pub struct VersionInfo {
    pub version: String,
    pub dependencies: HashMap<String, String>,
    pub tarball_sha256: Option<String>,
    #[serde(default)]
    pub sdk: Option<String>,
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
        Err(_) => true,
    }
}

fn minimum_comparator_version(req: &VersionReq) -> Option<Version> {
    req.comparators
        .iter()
        .filter(|c| matches!(c.op, semver::Op::Greater | semver::Op::GreaterEq | semver::Op::Caret | semver::Op::Tilde | semver::Op::Exact))
        .map(|c| Version::new(c.major, c.minor.unwrap_or(0), c.patch.unwrap_or(0)))
        .max()
}

fn warn_if_stricter_sdk(pkg_name: &str, version: &str, dep_sdk: Option<&str>, project_sdk: &str) {
    let Some(dep_sdk_str) = dep_sdk.map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    let Ok(dep_req) = VersionReq::parse(dep_sdk_str) else {
        return;
    };
    let Ok(proj_req) = VersionReq::parse(project_sdk.trim()) else {
        return;
    };
    if let Some(proj_min) = minimum_comparator_version(&proj_req)
        && !dep_req.matches(&proj_min)
    {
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
            client: Client::new(),
            registry_url: env::var("PACE_REGISTRY_URL")
                .unwrap_or_else(|_| "https://pace-registry.pace-lang.workers.dev/api/packages".to_string()),
            resolved: HashMap::new(),
        }
    }

    pub fn load_lock(&mut self, lock: PaceLock) {
        self.resolved = lock.packages;
    }

    pub async fn get_package_info(&self, name: &str) -> Result<RegistryResponse, String> {
        let url = format!("{}/{}", self.registry_url, name);
        let mut info_opt: Option<RegistryResponse> = None;

        if let Ok(resp) = self.client.get(&url).send().await
            && resp.status().is_success()
            && let Ok(info) = resp.json().await
        {
            info_opt = Some(info);
        }

        if let Some(i) = info_opt {
            Ok(i)
        } else {
            let mut v_info = Vec::new();
            let cache_dir = home::home_dir()
                .unwrap_or_else(|| std::path::PathBuf::from("/tmp"))
                .join(".pace")
                .join("cache");
            let prefix = format!("{}-", name);
            if let Ok(entries) = fs::read_dir(cache_dir) {
                for entry in entries.filter_map(|e| e.ok()) {
                    let fname = entry.file_name().to_string_lossy().to_string();
                    if fname.starts_with(&prefix) {
                        let ver_str = fname.trim_prefix(&prefix);
                        if Version::parse(ver_str).is_ok() {
                            let mut deps = HashMap::new();
                            let mut dep_sdk = None;
                            if let Ok(manifest) =
                                crate::parse_manifest(&entry.path().join("pace.toml"))
                            {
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
                            });
                        }
                    }
                }
            }

            if v_info.is_empty() {
                return Err(format!(
                    "Failed to find package {} in registry or local cache",
                    name
                ));
            }

            Ok(RegistryResponse {
                latest_version: None,
                version_info: v_info,
            })
        }
    }

    pub async fn resolve(&mut self, toml: &PaceToml) -> Result<PaceLock, String> {
        let mut queue = Vec::new();
        for (name, dep) in &toml.dependencies {
            queue.push((
                name.clone(),
                dep.version().map(|s| s.to_string()),
                dep.path().map(|s| s.to_string()),
            ));
        }
        for (name, dep) in &toml.dev_dependencies {
            queue.push((
                name.clone(),
                dep.version().map(|s| s.to_string()),
                dep.path().map(|s| s.to_string()),
            ));
        }

        while let Some((name, version_req_str, path)) = queue.pop() {
            let req = version_req_str
                .as_deref()
                .map(|s| {
                    VersionReq::parse(s).map_err(|e| {
                        format!("Invalid version requirement '{}' for {}: {}", s, name, e)
                    })
                })
                .transpose()?;

            if let Some(existing) = self.resolved.get(&name) {
                let mut matches = true;
                if let Some(req) = &req {
                    let existing_ver = existing.version.as_str();
                    if let Ok(ver) = Version::parse(existing_ver)
                        && !req.matches(&ver)
                    {
                        matches = false;
                    }
                }
                if matches {
                    continue;
                } else {
                    self.resolved.remove(&name);
                }
            }

            if let Some(p) = path {
                self.resolved.insert(
                    name,
                    LockedPackage {
                        version: version_req_str.unwrap_or_else(|| "0.1.0".to_string()),
                        source: Some(format!("local+{}", p)),
                        checksum: None,
                    },
                );
                continue;
            }

            let info = self.get_package_info(&name).await?;
            let sdk_version = current_sdk_version();

            let mut best_match: Option<VersionInfo> = None;
            let mut highest_ver: Option<Version> = None;
            let mut sdk_incompatible: Option<(String, String)> = None;

            for v_info in info.version_info {
                let ver = match Version::parse(&v_info.version) {
                    Ok(v) => v,
                    Err(_) => continue, // skip invalid versions in registry
                };

                if let Some(r) = &req
                    && !r.matches(&ver)
                {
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

                if highest_ver.is_none() || highest_ver.as_ref().map_or(false, |hv| ver > *hv) {
                    highest_ver = Some(ver);
                    best_match = Some(v_info);
                }
            }

            let best_match = best_match.ok_or_else(|| {
                if let Some((ver, req_sdk)) = sdk_incompatible {
                    format!(
                        "No compatible versions found for {} satisfying {:?}: {} v{} requires Pace SDK {}, but current SDK is {}",
                        name, version_req_str, name, ver, req_sdk, sdk_version
                    )
                } else {
                    format!(
                        "No compatible versions found for {} satisfying {:?}",
                        name, version_req_str
                    )
                }
            })?;

            warn_if_stricter_sdk(
                &name,
                &best_match.version,
                best_match.sdk.as_deref(),
                &toml.environment.sdk,
            );

            self.resolved.insert(
                name.clone(),
                LockedPackage {
                    version: best_match.version.clone(),
                    source: Some("registry".to_string()),
                    checksum: best_match.tarball_sha256.clone(),
                },
            );

            for (dep_name, dep_ver) in best_match.dependencies {
                queue.push((dep_name, Some(dep_ver), None));
            }
        }

        Ok(PaceLock {
            packages: self.resolved.clone(),
        })
    }

    pub fn write_lockfile(&self, path: &Path, lock: &PaceLock) -> Result<(), String> {
        let toml_str = toml::to_string(lock).map_err(|e| e.to_string())?;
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
    }
}
