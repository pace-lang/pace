use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub mod cache;
pub mod commands;
pub mod resolve;
pub mod semver_req;
pub mod workspace;

use std::collections::HashMap;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PaceToml {
    pub package: Package,
    pub environment: Environment,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bin: Vec<BinTarget>,
    #[serde(default)]
    pub dependencies: HashMap<String, Dependency>,
    #[serde(default, rename = "dev-dependencies")]
    pub dev_dependencies: HashMap<String, Dependency>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub tool: HashMap<String, toml::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<workspace::WorkspaceConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BinTarget {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedBin {
    pub name: String,
    pub path: PathBuf,
}

impl PaceToml {
    /// Resolves declared `[[bin]]` targets against `root`.
    /// Falls back to `(package.name, src/main.pace)` when no `[[bin]]` entries are declared
    /// and `src/main.pace` exists.
    pub fn resolved_bins(&self, root: &Path) -> Vec<ResolvedBin> {
        if !self.bin.is_empty() {
            return self
                .bin
                .iter()
                .map(|b| ResolvedBin {
                    name: b.name.clone(),
                    path: root.join(b.path.as_deref().unwrap_or("src/main.pace")),
                })
                .collect();
        }
        let default_main = root.join("src/main.pace");
        if default_main.exists() {
            vec![ResolvedBin {
                name: self.package.name.clone(),
                path: default_main,
            }]
        } else {
            Vec::new()
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Environment {
    pub sdk: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Dependency {
    Version(String),
    Detailed {
        version: Option<String>,
        path: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        workspace: Option<bool>,
    },
}

impl Dependency {
    pub fn version(&self) -> Option<&str> {
        match self {
            Dependency::Version(v) => Some(v),
            Dependency::Detailed { version, .. } => version.as_deref(),
        }
    }
    pub fn path(&self) -> Option<&str> {
        match self {
            Dependency::Version(_) => None,
            Dependency::Detailed { path, .. } => path.as_deref(),
        }
    }
    pub fn is_workspace(&self) -> bool {
        match self {
            Dependency::Version(_) => false,
            Dependency::Detailed { workspace, .. } => workspace.unwrap_or(false),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Package {
    pub name: String,
    pub version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub authors: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keywords: Option<Vec<String>>,
}

pub fn validate_package_name(name: &str) -> Result<(), String> {
    if name == "std" {
        return Err("Package name 'std' is reserved for the Pace standard library".into());
    }
    if name.len() < 2 || name.len() > 64 {
        return Err("Package name must be between 2 and 64 characters long".into());
    }
    let mut chars = name.chars();
    let first = chars.next().ok_or("Package name cannot be empty")?;
    if !first.is_ascii_alphabetic() {
        return Err("Package name must start with a letter".into());
    }
    for c in chars {
        if !c.is_ascii_alphanumeric() && c != '_' {
            return Err("Package name can only contain letters, numbers, and underscores".into());
        }
    }
    Ok(())
}

/// Validates a safe single path segment for cache directories / URLs.
pub fn validate_safe_cache_key(name: &str, version: &str) -> Result<(), String> {
    validate_package_name(name)?;
    semver::Version::parse(version)
        .map_err(|e| format!("Invalid SemVer version '{}': {}", version, e))?;
    if version.contains('/') || version.contains('\\') || version.contains("..") {
        return Err(format!("Unsafe version string '{}'", version));
    }
    Ok(())
}

/// Returns the user's Pace home directory (`~/.pace`) consistently across platforms.
pub fn pace_home_dir() -> Result<PathBuf, String> {
    if let Ok(override_dir) = std::env::var("PACE_HOME")
        && !override_dir.trim().is_empty()
    {
        return Ok(PathBuf::from(override_dir));
    }
    dirs::home_dir()
        .or_else(home::home_dir)
        .map(|h| h.join(".pace"))
        .ok_or_else(|| "Could not determine home directory (set HOME or PACE_HOME)".to_string())
}

fn write_if_missing(path: &Path, contents: &str, overwrite: bool) -> Result<(), String> {
    if !overwrite && path.exists() {
        return Ok(());
    }
    fs::write(path, contents).map_err(|e| format!("Failed to write {}: {}", path.display(), e))
}

fn write_project_files(
    project_dir: &Path,
    pkg_name: &str,
    is_lib: bool,
    overwrite: bool,
) -> Result<(), String> {
    fs::create_dir_all(project_dir.join("src"))
        .map_err(|e| format!("Failed to create src directory: {}", e))?;
    fs::create_dir_all(project_dir.join("test"))
        .map_err(|e| format!("Failed to create test directory: {}", e))?;

    let sdk = resolve::default_sdk_constraint();
    let toml_content = if is_lib {
        format!(
            "[package]\nname = \"{}\"\nversion = \"0.1.0\"\ndescription = \"A pace package\"\nlicense = \"MIT\"\nauthors = [\"Your Name <you@example.com>\"]\nrepository = \"https://github.com/your/repo\"\nkeywords = [\"library\", \"pace\"]\n\n[environment]\nsdk = \"{}\"\n",
            pkg_name, sdk
        )
    } else {
        format!(
            "[package]\nname = \"{}\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \"{}\"\n",
            pkg_name, sdk
        )
    };

    write_if_missing(&project_dir.join("pace.toml"), &toml_content, overwrite)?;
    let gitignore_content = if is_lib {
        "/build\n/target\n/pace.lock\n/.pace\n"
    } else {
        "/build\n/target\n/.pace\n"
    };
    write_if_missing(
        &project_dir.join(".gitignore"),
        gitignore_content,
        overwrite,
    )?;
    if is_lib {
        let paceignore_content = "# Files excluded when publishing to the Pace registry\n/test\n/example\n/AGENTS.md\n/.gitignore\n/.github\n";
        write_if_missing(
            &project_dir.join(".paceignore"),
            paceignore_content,
            overwrite,
        )?;
    }

    let readme_content = if is_lib {
        format!(
            "# {pkg_name}\n\n\
             Short description of what `{pkg_name}` provides.\n\n\
             - **Pace SDK:** `{sdk}`\n\
             - **Install:** `pace add {pkg_name}`\n\n\
             ## Quick Start\n\n\
             ```pace\n\
             import {pkg_name}\n\n\
             fn main() {{\n\
                 greet()\n\
                 println(add(2, 3))\n\
             }}\n\
             ```\n\n\
             ## API Overview\n\n\
             | Symbol | Purpose |\n\
             | :--- | :--- |\n\
             | `add(a: int, b: int) -> int` | Adds two integers |\n\
             | `greet()` | Prints a greeting message |\n\n\
             For exact signatures for your locked version, run `pace doc {pkg_name}`.\n\n\
             ## Testing\n\n\
             ```pace\n\
             import {pkg_name}\n\n\
             fn main() {{\n\
                 assert(add(2, 3) == 5, \"add(2, 3) should equal 5\")\n\
             }}\n\
             ```\n\n\
             ```bash\n\
             pace test\n\
             cd example && pace run\n\
             ```\n"
        )
    } else {
        format!(
            "# {pkg_name}\n\n\
             Short description of what `{pkg_name}` does.\n\n\
             - **Pace SDK:** `{sdk}`\n\n\
             ## Getting Started\n\n\
             ```bash\n\
             pace run\n\
             pace test\n\
             ```\n"
        )
    };
    write_if_missing(&project_dir.join("README.md"), &readme_content, overwrite)?;

    let entry_hint = if is_lib {
        "src/lib.pace"
    } else {
        "src/main.pace"
    };
    let agents_content = format!(
        "# AGENTS.md — {pkg_name}\n\n\
         Compact offline guide for AI agents working in this Pace project.\n\n\
         ## Layout\n\
         - Entry point: `{entry_hint}`\n\
         - Tests: `test/`\n\
         - Manifest: `pace.toml` (dependencies & SDK constraint)\n\n\
         ## Key Pace Rules\n\
         - Public by default; use `private` to hide declarations.\n\
         - Bindings: `let` (immutable), `var` (mutable), `const` (compile-time constant).\n\
         - Collections: `List<T>` and `Map<K, V>`.\n\
         - Optionals: `T?`, `?.`, `??`, and `if let x = opt {{ ... }}`.\n\
         - Errors: `Result<T, E>`, `ok(v)`, `error(e)`, and `?`.\n\
         - Types: `struct`, `enum` + `match`, `trait`/`with`, `class`, `actor`.\n\
         - Imports: `std.<module>` or `<pkg>.<module>`.\n\n\
         ## Offline Toolchain Commands\n\
         - `pace doc --lang` — Pace syntax cheat-sheet (offline).\n\
         - `pace doc std` — list available `std.*` modules.\n\
         - `pace doc std.<module>` — compact public signatures for a std module.\n\
         - `pace doc <pkg>` / `pace doc <pkg.module>` — compact public signatures for a dependency.\n\
         - `pace doc --search <term>` — search public symbols in `std` and installed deps.\n\
         - `pace check --json` — typecheck with structured diagnostics.\n\
         - `pace test --json` — run tests with structured results.\n"
    );
    write_if_missing(&project_dir.join("AGENTS.md"), &agents_content, overwrite)?;

    if is_lib {
        write_if_missing(
            &project_dir.join("LICENSE"),
            "MIT License\n\nCopyright (c) 2026 ...\n",
            overwrite,
        )?;
        write_if_missing(
            &project_dir.join("CHANGELOG.md"),
            "# Changelog\n\n## [0.1.0] - Initial release\n",
            overwrite,
        )?;
        write_if_missing(
            &project_dir.join("src/lib.pace"),
            "export fn add(a: int, b: int) -> int {\n    return a + b\n}\n\nexport fn greet() {\n    println(\"⚡ Hello from your Pace library!\")\n}\n",
            overwrite,
        )?;
        let test_content = format!(
            "import {}\n\nfn main() {{\n    greet()\n    assert(add(2, 3) == 5, \"add(2, 3) should equal 5\")\n}}\n",
            pkg_name
        );
        write_if_missing(&project_dir.join("test/lib.pace"), &test_content, overwrite)?;

        // Scaffold local example project (Flutter-style) for testing the library
        let example_dir = project_dir.join("example");
        fs::create_dir_all(example_dir.join("src"))
            .map_err(|e| format!("Failed to create example/src directory: {}", e))?;
        fs::create_dir_all(example_dir.join("test"))
            .map_err(|e| format!("Failed to create example/test directory: {}", e))?;
        let example_toml = format!(
            "[package]\nname = \"{}_example\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \"{}\"\n\n[dependencies]\n{} = {{ path = \"..\" }}\n",
            pkg_name, sdk, pkg_name
        );
        write_if_missing(&example_dir.join("pace.toml"), &example_toml, overwrite)?;
        write_if_missing(
            &example_dir.join(".gitignore"),
            "/build\n/target\n/.pace\n/.pace_cache\n",
            overwrite,
        )?;
        let example_readme = format!(
            "# {}_example\n\nLocal example project demonstrating `{}`.\n\n## Getting Started\n\nRun the example:\n\n```bash\npace run\n```\n\nRun the example tests:\n\n```bash\npace test\n```\n",
            pkg_name, pkg_name
        );
        write_if_missing(&example_dir.join("README.md"), &example_readme, overwrite)?;
        let example_main = format!(
            "import {}\n\nfn main() {{\n    greet()\n    println(\"2 + 3 = ${{add(2, 3)}}\")\n}}\n",
            pkg_name
        );
        write_if_missing(&example_dir.join("src/main.pace"), &example_main, overwrite)?;
        let example_test = format!(
            "import {}\n\nfn main() {{\n    assert(add(2, 3) == 5, \"add(2, 3) should equal 5\")\n}}\n",
            pkg_name
        );
        write_if_missing(
            &example_dir.join("test/main.pace"),
            &example_test,
            overwrite,
        )?;
    } else {
        write_if_missing(
            &project_dir.join("src/main.pace"),
            "fn main() {\n    println(\"⚡ Pace is ready. Build something fast.\")\n}\n",
            overwrite,
        )?;
        write_if_missing(
            &project_dir.join("test/main.pace"),
            "fn main() {\n    assert(1 + 1 == 2, \"Sanity check\")\n}\n",
            overwrite,
        )?;
    }

    Ok(())
}

fn init_git_repo_if_missing(project_dir: &Path) {
    if project_dir.join(".git").exists() {
        return;
    }
    let _ = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(project_dir)
        .status();
}

/// Creates a brand new Pace application or library package at `path`.
pub fn scaffold_project(path: &str, is_lib: bool) -> Result<(), String> {
    let project_dir = Path::new(path);
    let pkg_name = project_dir
        .file_name()
        .ok_or("Invalid project path")?
        .to_str()
        .ok_or("Invalid UTF-8 in project path")?;

    validate_package_name(pkg_name)?;

    if project_dir.exists() {
        return Err(format!("Directory '{}' already exists", path));
    }

    write_project_files(project_dir, pkg_name, is_lib, true)?;
    init_git_repo_if_missing(project_dir);
    Ok(())
}

/// Initializes an existing directory as a Pace application or library package without overwriting existing files.
pub fn init_project(
    dir: &Path,
    name_override: Option<&str>,
    is_lib: bool,
) -> Result<String, String> {
    if dir.join("pace.toml").exists() {
        return Err("pace.toml already exists in this directory".to_string());
    }

    let derived_name = if let Some(explicit) = name_override {
        explicit.to_string()
    } else {
        let canonical = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
        canonical
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("Could not infer package name from directory")?
            .to_string()
    };

    validate_package_name(&derived_name)?;
    write_project_files(dir, &derived_name, is_lib, false)?;
    init_git_repo_if_missing(dir);
    Ok(derived_name)
}

pub fn find_manifest(current_dir: &Path) -> Option<PathBuf> {
    let mut dir = current_dir.to_path_buf();
    loop {
        let manifest_path = dir.join("pace.toml");
        if manifest_path.exists() {
            return Some(manifest_path);
        }
        if !dir.pop() {
            break;
        }
    }
    None
}

pub fn validate_bin_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > 64 {
        return Err("Binary name must be between 1 and 64 characters long".into());
    }
    let mut chars = name.chars();
    let first = chars.next().ok_or("Binary name cannot be empty")?;
    if !first.is_ascii_alphanumeric() {
        return Err("Binary name must start with a letter or digit".into());
    }
    for c in chars {
        if !c.is_ascii_alphanumeric() && c != '_' && c != '-' {
            return Err("Binary name can only contain letters, numbers, '_', and '-'".into());
        }
    }
    Ok(())
}

pub fn validate_bin_path(path: &str) -> Result<(), String> {
    use std::path::Component;
    if path.trim().is_empty() {
        return Err("Binary path cannot be empty".into());
    }
    let p = Path::new(path);
    if p.is_absolute() {
        return Err(format!(
            "Binary path '{}' must be relative to the package root",
            path
        ));
    }
    for comp in p.components() {
        if matches!(
            comp,
            Component::ParentDir | Component::Prefix(_) | Component::RootDir
        ) {
            return Err(format!(
                "Binary path '{}' must stay inside the package directory",
                path
            ));
        }
    }
    Ok(())
}

pub fn validate_manifest(toml: &PaceToml) -> Result<(), String> {
    validate_package_name(&toml.package.name)
        .map_err(|e| format!("Invalid [package].name in pace.toml: {}", e))?;
    semver::Version::parse(&toml.package.version).map_err(|e| {
        format!(
            "Invalid [package].version '{}' in pace.toml: {}",
            toml.package.version, e
        )
    })?;
    semver_req::VersionConstraint::parse(&toml.environment.sdk).map_err(|e| {
        format!(
            "Invalid [environment].sdk '{}' in pace.toml: {}",
            toml.environment.sdk, e
        )
    })?;
    let mut seen_bins = std::collections::HashSet::new();
    for bin in &toml.bin {
        validate_bin_name(&bin.name)
            .map_err(|e| format!("Invalid [[bin]].name '{}' in pace.toml: {}", bin.name, e))?;
        if !seen_bins.insert(bin.name.as_str()) {
            return Err(format!(
                "Duplicate [[bin]].name '{}' in pace.toml",
                bin.name
            ));
        }
        if let Some(ref p) = bin.path {
            validate_bin_path(p)
                .map_err(|e| format!("Invalid [[bin]].path in pace.toml: {}", e))?;
        }
    }
    Ok(())
}

pub fn parse_manifest(path: &Path) -> Result<PaceToml, String> {
    let content =
        fs::read_to_string(path).map_err(|e| format!("Failed to read pace.toml: {}", e))?;
    let mut toml: PaceToml =
        toml::from_str(&content).map_err(|e| format!("Failed to parse pace.toml: {}", e))?;
    if let Some(member_dir) = path.parent() {
        let has_ws_deps = toml.dependencies.values().any(|d| d.is_workspace())
            || toml.dev_dependencies.values().any(|d| d.is_workspace());
        if has_ws_deps {
            let ws_root = workspace::find_workspace_root(member_dir).ok_or_else(|| {
                "Dependency uses `workspace = true`, but no enclosing [workspace] pace.toml was found"
                    .to_string()
            })?;
            let ws_manifest = workspace::parse_workspace_manifest(&ws_root.join("pace.toml"))?;
            workspace::apply_workspace_inheritance(
                member_dir,
                &mut toml,
                &ws_root,
                &ws_manifest.workspace,
            )?;
        }
    }
    validate_manifest(&toml)?;
    Ok(toml)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_scaffold_binary_project() {
        let temp_dir =
            std::env::temp_dir().join(format!("pace_scaffold_bin_{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp_dir);

        let res = scaffold_project(temp_dir.to_str().unwrap(), false);
        assert!(res.is_ok());
        assert!(temp_dir.join("pace.toml").exists());
        assert!(temp_dir.join("src/main.pace").exists());
        assert!(temp_dir.join("test/main.pace").exists());
        assert!(temp_dir.join(".git").exists());
        assert!(temp_dir.join("README.md").exists());

        let parsed = parse_manifest(&temp_dir.join("pace.toml")).unwrap();
        assert_eq!(parsed.environment.sdk, resolve::default_sdk_constraint());
        let gitignore = fs::read_to_string(temp_dir.join(".gitignore")).unwrap();
        assert!(!gitignore.contains("/pace.lock"));
        assert!(temp_dir.join(".git").exists());

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_scaffold_lib_project() {
        let temp_dir =
            std::env::temp_dir().join(format!("pace_scaffold_lib_{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp_dir);

        let res = scaffold_project(temp_dir.to_str().unwrap(), true);
        assert!(res.is_ok());
        assert!(temp_dir.join("pace.toml").exists());
        assert!(temp_dir.join("src/lib.pace").exists());
        assert!(temp_dir.join("test/lib.pace").exists());
        assert!(temp_dir.join("LICENSE").exists());
        assert!(temp_dir.join("CHANGELOG.md").exists());
        assert!(temp_dir.join("example/pace.toml").exists());
        assert!(temp_dir.join("example/README.md").exists());
        assert!(temp_dir.join("example/src/main.pace").exists());
        assert!(temp_dir.join("example/test/main.pace").exists());
        assert!(temp_dir.join("example/.gitignore").exists());
        assert!(temp_dir.join(".paceignore").exists());
        let paceignore = fs::read_to_string(temp_dir.join(".paceignore")).unwrap();
        assert!(paceignore.contains("/test"));
        assert!(paceignore.contains("/example"));
        assert!(paceignore.contains("/.gitignore"));
        assert!(paceignore.contains("/.github"));

        let parsed = parse_manifest(&temp_dir.join("pace.toml")).unwrap();
        assert_eq!(parsed.environment.sdk, resolve::default_sdk_constraint());
        let gitignore = fs::read_to_string(temp_dir.join(".gitignore")).unwrap();
        assert!(gitignore.contains("/pace.lock"));
        assert!(temp_dir.join(".git").exists());

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_init_project_preserves_existing_files_and_sets_sdk() {
        let temp_dir = std::env::temp_dir().join(format!("pace_init_proj_{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp_dir);
        fs::create_dir_all(temp_dir.join("src")).unwrap();
        fs::write(temp_dir.join("README.md"), "# Custom\n").unwrap();
        fs::write(temp_dir.join("src/main.pace"), "fn main() {}\n").unwrap();

        let pkg_name = init_project(&temp_dir, Some("custom_app"), false).unwrap();
        assert_eq!(pkg_name, "custom_app");

        let parsed = parse_manifest(&temp_dir.join("pace.toml")).unwrap();
        assert_eq!(parsed.package.name, "custom_app");
        assert_eq!(parsed.environment.sdk, resolve::default_sdk_constraint());
        assert_eq!(
            fs::read_to_string(temp_dir.join("README.md")).unwrap(),
            "# Custom\n"
        );
        assert_eq!(
            fs::read_to_string(temp_dir.join("src/main.pace")).unwrap(),
            "fn main() {}\n"
        );
        assert!(temp_dir.join("test/main.pace").exists());
        assert!(temp_dir.join(".git").exists());

        // Re-initializing once pace.toml exists should error
        assert!(init_project(&temp_dir, None, false).is_err());

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_parse_manifest_validates_name_version_and_sdk() {
        let dir = std::env::temp_dir().join(format!("pace_manifest_val_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("pace.toml");

        fs::write(
            &path,
            "[package]\nname = \"x\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n",
        )
        .unwrap();
        assert!(parse_manifest(&path).is_err());

        fs::write(
            &path,
            "[package]\nname = \"std\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n",
        )
        .unwrap();
        assert!(parse_manifest(&path).is_err());

        fs::write(&path, "[package]\nname = \"valid_pkg\"\nversion = \"not-semver\"\n\n[environment]\nsdk = \">=0.1.0\"\n").unwrap();
        assert!(parse_manifest(&path).is_err());

        fs::write(&path, "[package]\nname = \"valid_pkg\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \"bad-sdk\"\n").unwrap();
        assert!(parse_manifest(&path).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_manifest_rejects_unknown_top_level_keys_and_allows_tool_namespace() {
        let dir = std::env::temp_dir().join(format!("pace_tool_ns_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("pace.toml");

        // Unknown top-level section (e.g. typo) is rejected
        fs::write(
            &path,
            "[package]\nname = \"valid_pkg\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependecies]\nfoo = \"1.0.0\"\n",
        )
        .unwrap();
        let err = parse_manifest(&path).unwrap_err();
        assert!(
            err.contains("dependecies"),
            "expected unknown field error, got: {}",
            err
        );

        // Arbitrary nested config under [tool.<name>] is allowed
        fs::write(
            &path,
            "[package]\nname = \"valid_pkg\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[tool.pane]\napp_id = \"com.example.app\"\n\n[tool.pane.build]\nminify = true\n",
        )
        .unwrap();
        let parsed = parse_manifest(&path).unwrap();
        let pane = parsed.tool.get("pane").and_then(|v| v.as_table()).unwrap();
        assert_eq!(
            pane.get("app_id").and_then(|v| v.as_str()),
            Some("com.example.app")
        );
        assert_eq!(
            pane.get("build")
                .and_then(|v| v.get("minify"))
                .and_then(|v| v.as_bool()),
            Some(true)
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_manifest_bin_targets_validation_and_resolution() {
        let dir = std::env::temp_dir().join(format!("pace_bin_targets_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(dir.join("src/main.pace"), "fn main() {}\n").unwrap();
        let path = dir.join("pace.toml");

        // Default fallback when no [[bin]] is declared
        fs::write(
            &path,
            "[package]\nname = \"husk_cli\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n",
        )
        .unwrap();
        let parsed = parse_manifest(&path).unwrap();
        assert_eq!(
            parsed.resolved_bins(&dir),
            vec![ResolvedBin {
                name: "husk_cli".to_string(),
                path: dir.join("src/main.pace"),
            }]
        );

        // Explicit [[bin]] with hyphenated names and default/custom paths
        fs::write(
            &path,
            "[package]\nname = \"husk_cli\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[[bin]]\nname = \"pace-husk\"\n\n[[bin]]\nname = \"pace-create-husk-app\"\npath = \"src/create.pace\"\n",
        )
        .unwrap();
        let parsed = parse_manifest(&path).unwrap();
        assert_eq!(
            parsed.resolved_bins(&dir),
            vec![
                ResolvedBin {
                    name: "pace-husk".to_string(),
                    path: dir.join("src/main.pace"),
                },
                ResolvedBin {
                    name: "pace-create-husk-app".to_string(),
                    path: dir.join("src/create.pace"),
                },
            ]
        );

        // Duplicate bin names rejected
        fs::write(
            &path,
            "[package]\nname = \"husk_cli\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[[bin]]\nname = \"pace-husk\"\n\n[[bin]]\nname = \"pace-husk\"\npath = \"src/other.pace\"\n",
        )
        .unwrap();
        assert!(parse_manifest(&path).unwrap_err().contains("Duplicate"));

        // Invalid bin name rejected
        fs::write(
            &path,
            "[package]\nname = \"husk_cli\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[[bin]]\nname = \"../escape\"\n",
        )
        .unwrap();
        assert!(parse_manifest(&path).is_err());

        // Escaping bin path rejected
        fs::write(
            &path,
            "[package]\nname = \"husk_cli\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[[bin]]\nname = \"pace-husk\"\npath = \"../outside.pace\"\n",
        )
        .unwrap();
        assert!(parse_manifest(&path).is_err());

        let _ = fs::remove_dir_all(&dir);
    }
}
