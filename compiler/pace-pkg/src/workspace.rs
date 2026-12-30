use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{Dependency, Environment, PaceToml, Package, parse_manifest, validate_manifest};

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceConfig {
    #[serde(default)]
    pub members: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<Environment>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub dependencies: HashMap<String, Dependency>,
}

/// Raw manifest representation capable of parsing both virtual workspace roots
/// (no `[package]` / `[environment]`) and root-package workspaces.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceManifest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<Package>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<Environment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bin: Vec<crate::BinTarget>,
    #[serde(default)]
    pub dependencies: HashMap<String, Dependency>,
    #[serde(default, rename = "dev-dependencies")]
    pub dev_dependencies: HashMap<String, Dependency>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub tool: HashMap<String, toml::Value>,
    pub workspace: WorkspaceConfig,
}

#[derive(Debug, Clone)]
pub struct WorkspaceMember {
    pub name: String,
    pub version: String,
    pub dir: PathBuf,
    pub manifest_path: PathBuf,
    pub manifest: PaceToml,
}

#[derive(Debug, Clone)]
pub struct Workspace {
    pub root: PathBuf,
    pub manifest_path: PathBuf,
    pub config: WorkspaceConfig,
    pub root_package: Option<Package>,
    pub members: Vec<WorkspaceMember>,
}

/// Walks upward from `start_dir` and returns the directory containing the nearest
/// `pace.toml` that declares a `[workspace]` table.
pub fn find_workspace_root(start_dir: &Path) -> Option<PathBuf> {
    let mut dir = if start_dir.is_file() {
        start_dir.parent()?.to_path_buf()
    } else {
        start_dir.to_path_buf()
    };
    loop {
        let manifest_path = dir.join("pace.toml");
        if manifest_path.exists() {
            if let Ok(content) = fs::read_to_string(&manifest_path) {
                if let Ok(val) = toml::from_str::<toml::Value>(&content) {
                    if val.get("workspace").and_then(|v| v.as_table()).is_some() {
                        return Some(dir);
                    }
                }
            }
        }
        if !dir.pop() {
            break;
        }
    }
    None
}

/// Returns true if the `pace.toml` at `manifest_path` declares a `[workspace]` table.
pub fn is_workspace_manifest(manifest_path: &Path) -> bool {
    let Ok(content) = fs::read_to_string(manifest_path) else {
        return false;
    };
    let Ok(val) = toml::from_str::<toml::Value>(&content) else {
        return false;
    };
    val.get("workspace").and_then(|v| v.as_table()).is_some()
}

/// Parses a workspace root `pace.toml` (virtual or root-package).
pub fn parse_workspace_manifest(manifest_path: &Path) -> Result<WorkspaceManifest, String> {
    let content = fs::read_to_string(manifest_path)
        .map_err(|e| format!("Failed to read workspace pace.toml: {}", e))?;
    toml::from_str::<WorkspaceManifest>(&content)
        .map_err(|e| format!("Failed to parse workspace pace.toml: {}", e))
}

/// Expands workspace `members` patterns relative to `root`.
/// Supports exact relative paths (e.g. `"packages/core"`) and single-segment globs (e.g. `"packages/*"`).
pub fn expand_member_patterns(root: &Path, patterns: &[String]) -> Result<Vec<PathBuf>, String> {
    let mut dirs = BTreeSet::new();
    for raw in patterns {
        let pat = raw.trim();
        if pat.is_empty() {
            continue;
        }
        if let Some(prefix) = pat.strip_suffix("/*") {
            let parent = if prefix.is_empty() {
                root.to_path_buf()
            } else {
                root.join(prefix)
            };
            if !parent.is_dir() {
                return Err(format!(
                    "Workspace member glob '{}' matched no directory '{}'",
                    pat,
                    parent.display()
                ));
            }
            let entries = fs::read_dir(&parent).map_err(|e| {
                format!(
                    "Failed to read workspace member directory '{}': {}",
                    parent.display(),
                    e
                )
            })?;
            let mut matched_any = false;
            for entry in entries {
                let entry = entry.map_err(|e| e.to_string())?;
                let child = entry.path();
                if child.is_dir() && child.join("pace.toml").is_file() {
                    let canon = child.canonicalize().unwrap_or(child);
                    dirs.insert(canon);
                    matched_any = true;
                }
            }
            if !matched_any {
                return Err(format!(
                    "Workspace member glob '{}' matched no packages with pace.toml",
                    pat
                ));
            }
        } else {
            let member_dir = root.join(pat);
            if !member_dir.join("pace.toml").is_file() {
                return Err(format!(
                    "Workspace member '{}' is missing pace.toml at '{}'",
                    pat,
                    member_dir.display()
                ));
            }
            let canon = member_dir.canonicalize().unwrap_or(member_dir);
            dirs.insert(canon);
        }
    }
    Ok(dirs.into_iter().collect())
}

/// Computes a relative path from directory `from` to `to` (both should be absolute/canonical).
fn relative_path(from: &Path, to: &Path) -> PathBuf {
    let from_comps: Vec<Component<'_>> = from.components().collect();
    let to_comps: Vec<Component<'_>> = to.components().collect();
    let mut common = 0usize;
    while common < from_comps.len()
        && common < to_comps.len()
        && from_comps[common] == to_comps[common]
    {
        common += 1;
    }
    let mut out = PathBuf::new();
    for comp in &from_comps[common..] {
        if matches!(comp, Component::Normal(_)) {
            out.push("..");
        }
    }
    for comp in &to_comps[common..] {
        out.push(comp.as_os_str());
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out
}

/// Rebases a local dependency path declared relative to `from_dir` so it is valid from `to_dir`.
fn rebase_dep_path(from_dir: &Path, to_dir: &Path, raw_path: &str) -> String {
    let target = from_dir.join(raw_path);
    let canon_target = target.canonicalize().unwrap_or(target);
    let canon_to = to_dir.canonicalize().unwrap_or_else(|_| to_dir.to_path_buf());
    let rel = relative_path(&canon_to, &canon_target);
    rel.to_string_lossy().replace('\\', "/")
}

/// Resolves `{ workspace = true }` dependencies in a member manifest against `ws_config`
/// located at `ws_root`.
pub(crate) fn apply_workspace_inheritance(
    member_dir: &Path,
    manifest: &mut PaceToml,
    ws_root: &Path,
    ws_config: &WorkspaceConfig,
) -> Result<(), String> {
    let resolve_map = |deps: &mut HashMap<String, Dependency>| -> Result<(), String> {
        for (name, dep) in deps.iter_mut() {
            if dep.is_workspace() {
                let ws_dep = ws_config.dependencies.get(name).ok_or_else(|| {
                    format!(
                        "Dependency '{}' specifies `workspace = true`, but is not defined in [workspace.dependencies]",
                        name
                    )
                })?;
                let resolved = match ws_dep {
                    Dependency::Version(v) => Dependency::Version(v.clone()),
                    Dependency::Detailed { version, path, .. } => {
                        let rebased = path
                            .as_deref()
                            .map(|p| rebase_dep_path(ws_root, member_dir, p));
                        Dependency::Detailed {
                            version: version.clone(),
                            path: rebased,
                            workspace: None,
                        }
                    }
                };
                *dep = resolved;
            }
        }
        Ok(())
    };
    resolve_map(&mut manifest.dependencies)?;
    resolve_map(&mut manifest.dev_dependencies)?;
    Ok(())
}

/// Loads a workspace from its root directory (containing `pace.toml` with `[workspace]`).
pub fn load_workspace(root_dir: &Path) -> Result<Workspace, String> {
    let root = root_dir
        .canonicalize()
        .unwrap_or_else(|_| root_dir.to_path_buf());
    let manifest_path = root.join("pace.toml");
    let ws_manifest = parse_workspace_manifest(&manifest_path)?;

    let mut member_dirs = expand_member_patterns(&root, &ws_manifest.workspace.members)?;
    if ws_manifest.package.is_some() && !member_dirs.contains(&root) {
        member_dirs.insert(0, root.clone());
    }

    let mut seen_names = HashMap::new();
    let mut members = Vec::with_capacity(member_dirs.len());
    for dir in member_dirs {
        let mpath = dir.join("pace.toml");
        let manifest = parse_manifest(&mpath)?;
        validate_manifest(&manifest)
            .map_err(|e| format!("Invalid member manifest '{}': {}", mpath.display(), e))?;
        if let Some(prev) = seen_names.insert(manifest.package.name.clone(), dir.clone()) {
            return Err(format!(
                "Duplicate workspace member name '{}' found at '{}' and '{}'",
                manifest.package.name,
                prev.display(),
                dir.display()
            ));
        }
        members.push(WorkspaceMember {
            name: manifest.package.name.clone(),
            version: manifest.package.version.clone(),
            dir,
            manifest_path: mpath,
            manifest,
        });
    }

    if members.is_empty() {
        return Err(format!(
            "Workspace at '{}' has no member packages",
            root.display()
        ));
    }

    Ok(Workspace {
        root,
        manifest_path,
        config: ws_manifest.workspace,
        root_package: ws_manifest.package,
        members,
    })
}

impl Workspace {
    /// Path to the shared workspace lockfile (`<workspace_root>/pace.lock`).
    pub fn lockfile_path(&self) -> PathBuf {
        self.root.join("pace.lock")
    }

    /// Returns true if this workspace has no root `[package]`.
    pub fn is_virtual(&self) -> bool {
        self.root_package.is_none()
    }

    /// Finds a member package by name.
    pub fn member_by_name(&self, name: &str) -> Option<&WorkspaceMember> {
        self.members.iter().find(|m| m.name == name)
    }

    /// Selects which workspace members a CLI command should operate on:
    /// - If `package_filter` is `Some(name)`: selects that single member.
    /// - Else if `all_workspace` is true: selects all members.
    /// - Else if `current_dir` is inside a member directory (and not strictly at a virtual root): selects that member.
    /// - Else if virtual workspace root: selects all members.
    pub fn select_members(
        &self,
        package_filter: Option<&str>,
        all_workspace: bool,
        current_dir: &Path,
    ) -> Result<Vec<&WorkspaceMember>, String> {
        if let Some(name) = package_filter {
            let member = self.member_by_name(name).ok_or_else(|| {
                let avail: Vec<&str> = self.members.iter().map(|m| m.name.as_str()).collect();
                format!(
                    "Workspace member '{}' not found (available: {})",
                    name,
                    avail.join(", ")
                )
            })?;
            return Ok(vec![member]);
        }
        if all_workspace {
            return Ok(self.members.iter().collect());
        }
        let canon_cwd = current_dir
            .canonicalize()
            .unwrap_or_else(|_| current_dir.to_path_buf());
        if self.is_virtual() && canon_cwd == self.root {
            return Ok(self.members.iter().collect());
        }
        let matched = self
            .members
            .iter()
            .filter(|m| canon_cwd.starts_with(&m.dir))
            .max_by_key(|m| m.dir.components().count());
        if let Some(member) = matched {
            Ok(vec![member])
        } else {
            Ok(self.members.iter().collect())
        }
    }

    /// Builds a synthetic `PaceToml` representing the union of all members' external
    /// dependencies (with local paths rebased relative to `self.root`) for unified
    /// resolution into `<workspace_root>/pace.lock`.
    pub fn merged_manifest(&self) -> Result<PaceToml, String> {
        let member_names: BTreeSet<&str> = self.members.iter().map(|m| m.name.as_str()).collect();
        let sdk = self
            .config
            .environment
            .as_ref()
            .map(|e| e.sdk.clone())
            .or_else(|| {
                self.members
                    .first()
                    .map(|m| m.manifest.environment.sdk.clone())
            })
            .unwrap_or_else(crate::resolve::default_sdk_constraint);

        let pkg = self.root_package.clone().unwrap_or_else(|| Package {
            name: self
                .root
                .file_name()
                .and_then(|s| s.to_str())
                .map(|s| s.replace('-', "_"))
                .filter(|s| crate::validate_package_name(s).is_ok())
                .unwrap_or_else(|| "workspace_root".to_string()),
            version: "0.0.0".to_string(),
            description: None,
            license: None,
            authors: None,
            repository: None,
            homepage: None,
            keywords: None,
        });

        let mut merged_deps: HashMap<String, Dependency> = HashMap::new();
        let mut merged_dev_deps: HashMap<String, Dependency> = HashMap::new();

        for member in &self.members {
            for (name, dep) in &member.manifest.dependencies {
                if member_names.contains(name.as_str()) {
                    continue;
                }
                let rebased = match dep {
                    Dependency::Version(v) => Dependency::Version(v.clone()),
                    Dependency::Detailed { version, path, .. } => Dependency::Detailed {
                        version: version.clone(),
                        path: path
                            .as_deref()
                            .map(|p| rebase_dep_path(&member.dir, &self.root, p)),
                        workspace: None,
                    },
                };
                merged_deps.entry(name.clone()).or_insert(rebased);
            }
            for (name, dep) in &member.manifest.dev_dependencies {
                if member_names.contains(name.as_str()) || merged_deps.contains_key(name) {
                    continue;
                }
                let rebased = match dep {
                    Dependency::Version(v) => Dependency::Version(v.clone()),
                    Dependency::Detailed { version, path, .. } => Dependency::Detailed {
                        version: version.clone(),
                        path: path
                            .as_deref()
                            .map(|p| rebase_dep_path(&member.dir, &self.root, p)),
                        workspace: None,
                    },
                };
                merged_dev_deps.entry(name.clone()).or_insert(rebased);
            }
        }

        Ok(PaceToml {
            package: pkg,
            environment: Environment { sdk },
            bin: Vec::new(),
            dependencies: merged_deps,
            dev_dependencies: merged_dev_deps,
            tool: HashMap::new(),
            workspace: Some(self.config.clone()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_temp_ws(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pace_ws_{}_{}", tag, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_virtual_workspace_glob_and_inheritance() {
        let root = make_temp_ws("virtual");
        fs::write(
            root.join("pace.toml"),
            r#"[workspace]
members = ["packages/*"]

[workspace.environment]
sdk = ">=0.5.0"

[workspace.dependencies]
core_lib = { path = "packages/core_lib" }
"#,
        )
        .unwrap();

        let core_dir = root.join("packages/core_lib");
        fs::create_dir_all(core_dir.join("src")).unwrap();
        fs::write(
            core_dir.join("pace.toml"),
            r#"[package]
name = "core_lib"
version = "0.1.0"

[environment]
sdk = ">=0.5.0"
"#,
        )
        .unwrap();

        let app_dir = root.join("packages/app_cli");
        fs::create_dir_all(app_dir.join("src")).unwrap();
        fs::write(
            app_dir.join("pace.toml"),
            r#"[package]
name = "app_cli"
version = "0.1.0"

[environment]
sdk = ">=0.5.0"

[dependencies]
core_lib = { workspace = true }
"#,
        )
        .unwrap();

        assert_eq!(find_workspace_root(&app_dir).unwrap(), root);
        let ws = load_workspace(&root).unwrap();
        assert!(ws.is_virtual());
        assert_eq!(ws.members.len(), 2);

        let app = ws.member_by_name("app_cli").unwrap();
        let dep = app.manifest.dependencies.get("core_lib").unwrap();
        assert_eq!(dep.path(), Some("../core_lib"));

        let sel_all = ws.select_members(None, false, &root).unwrap();
        assert_eq!(sel_all.len(), 2);

        let sel_one = ws.select_members(Some("app_cli"), false, &root).unwrap();
        assert_eq!(sel_one.len(), 1);
        assert_eq!(sel_one[0].name, "app_cli");

        let sel_cwd = ws.select_members(None, false, &core_dir).unwrap();
        assert_eq!(sel_cwd.len(), 1);
        assert_eq!(sel_cwd[0].name, "core_lib");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_root_package_workspace_includes_root() {
        let root = make_temp_ws("root_pkg");
        fs::write(
            root.join("pace.toml"),
            r#"[package]
name = "main_pkg"
version = "0.2.0"

[environment]
sdk = ">=0.5.0"

[workspace]
members = ["sub"]
"#,
        )
        .unwrap();

        let sub_dir = root.join("sub");
        fs::create_dir_all(sub_dir.join("src")).unwrap();
        fs::write(
            sub_dir.join("pace.toml"),
            r#"[package]
name = "sub_pkg"
version = "0.1.0"

[environment]
sdk = ">=0.5.0"
"#,
        )
        .unwrap();

        let ws = load_workspace(&root).unwrap();
        assert!(!ws.is_virtual());
        assert_eq!(ws.members.len(), 2);
        assert!(ws.member_by_name("main_pkg").is_some());
        assert!(ws.member_by_name("sub_pkg").is_some());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_workspace_rejects_duplicate_member_names() {
        let root = make_temp_ws("dup_names");
        fs::write(
            root.join("pace.toml"),
            "[workspace]\nmembers = [\"a\", \"b\"]\n",
        )
        .unwrap();
        for sub in ["a", "b"] {
            let d = root.join(sub);
            fs::create_dir_all(&d).unwrap();
            fs::write(
                d.join("pace.toml"),
                "[package]\nname = \"same_name\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.5.0\"\n",
            )
            .unwrap();
        }
        let err = load_workspace(&root).unwrap_err();
        assert!(err.contains("Duplicate workspace member name"), "got: {err}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_workspace_rejects_missing_member_manifest_and_empty_glob() {
        let root = make_temp_ws("missing_member");
        fs::write(
            root.join("pace.toml"),
            "[workspace]\nmembers = [\"nope\"]\n",
        )
        .unwrap();
        let err = load_workspace(&root).unwrap_err();
        assert!(err.contains("missing pace.toml"), "got: {err}");

        fs::write(
            root.join("pace.toml"),
            "[workspace]\nmembers = [\"empty_dir/*\"]\n",
        )
        .unwrap();
        fs::create_dir_all(root.join("empty_dir")).unwrap();
        let err2 = load_workspace(&root).unwrap_err();
        assert!(err2.contains("matched no packages"), "got: {err2}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_workspace_dep_errors_and_unknown_member_selection() {
        let root = make_temp_ws("dep_errs");
        fs::write(
            root.join("pace.toml"),
            "[workspace]\nmembers = [\"app\"]\n\n[workspace.dependencies]\n",
        )
        .unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        fs::write(
            app_dir.join("pace.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.5.0\"\n\n[dependencies]\nmissing_dep = { workspace = true }\n",
        )
        .unwrap();
        let err = load_workspace(&root).unwrap_err();
        assert!(
            err.contains("not defined in [workspace.dependencies]"),
            "got: {err}"
        );

        // Standalone package using workspace = true without enclosing workspace
        let solo = make_temp_ws("solo_ws_dep");
        fs::write(
            solo.join("pace.toml"),
            "[package]\nname = \"solo\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.5.0\"\n\n[dependencies]\nfoo = { workspace = true }\n",
        )
        .unwrap();
        let err2 = parse_manifest(&solo.join("pace.toml")).unwrap_err();
        assert!(
            err2.contains("no enclosing [workspace] pace.toml"),
            "got: {err2}"
        );

        // Unknown -p member selection
        fs::write(
            app_dir.join("pace.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.5.0\"\n",
        )
        .unwrap();
        let ws = load_workspace(&root).unwrap();
        let err3 = ws
            .select_members(Some("ghost"), false, &root)
            .unwrap_err();
        assert!(err3.contains("not found"), "got: {err3}");

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&solo);
    }

    #[test]
    fn test_merged_manifest_skips_members_and_rebases_external_local_dep() {
        let root = make_temp_ws("merged");
        let ext_dir = root.join("external_lib");
        fs::create_dir_all(&ext_dir).unwrap();
        fs::write(
            ext_dir.join("pace.toml"),
            "[package]\nname = \"external_lib\"\nversion = \"0.3.0\"\n\n[environment]\nsdk = \">=0.5.0\"\n",
        )
        .unwrap();

        fs::write(
            root.join("pace.toml"),
            "[workspace]\nmembers = [\"packages/*\"]\n\n[workspace.dependencies]\ninner_lib = { path = \"packages/inner_lib\" }\nexternal_lib = { path = \"external_lib\" }\n",
        )
        .unwrap();
        let inner = root.join("packages/inner_lib");
        let app = root.join("packages/app");
        fs::create_dir_all(&inner).unwrap();
        fs::create_dir_all(&app).unwrap();
        fs::write(
            inner.join("pace.toml"),
            "[package]\nname = \"inner_lib\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.5.0\"\n",
        )
        .unwrap();
        fs::write(
            app.join("pace.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.5.0\"\n\n[dependencies]\ninner_lib = { workspace = true }\nexternal_lib = { workspace = true }\n",
        )
        .unwrap();

        let ws = load_workspace(&root).unwrap();
        let merged = ws.merged_manifest().unwrap();
        assert!(!merged.dependencies.contains_key("inner_lib"));
        let ext_dep = merged.dependencies.get("external_lib").unwrap();
        assert_eq!(ext_dep.path(), Some("external_lib"));

        let _ = fs::remove_dir_all(&root);
    }
}
