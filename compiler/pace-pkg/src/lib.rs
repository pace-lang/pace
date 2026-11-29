use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub mod cache;
pub mod commands;
pub mod resolve;

use std::collections::HashMap;

#[derive(Debug, Deserialize, Serialize)]
pub struct PaceToml {
    pub package: Package,
    pub environment: Environment,
    #[serde(default)]
    pub dependencies: HashMap<String, Dependency>,
    #[serde(default, rename = "dev-dependencies")]
    pub dev_dependencies: HashMap<String, Dependency>,
}

#[derive(Debug, Deserialize, Serialize)]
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
}

#[derive(Debug, Deserialize, Serialize)]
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
}

pub fn validate_package_name(name: &str) -> Result<(), String> {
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

    fs::create_dir_all(project_dir.join("src"))
        .map_err(|e| format!("Failed to create src directory: {}", e))?;
    fs::create_dir_all(project_dir.join("tests"))
        .map_err(|e| format!("Failed to create tests directory: {}", e))?;

    let toml_content = if is_lib {
        format!(
            "[package]\nname = \"{}\"\nversion = \"0.1.0\"\ndescription = \"A pace package\"\nlicense = \"MIT\"\nauthors = [\"Your Name <you@example.com>\"]\nrepository = \"https://github.com/your/repo\"\n\n[environment]\nsdk = \">=0.1.0\"\n",
            pkg_name
        )
    } else {
        format!(
            "[package]\nname = \"{}\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n",
            pkg_name
        )
    };

    fs::write(project_dir.join("pace.toml"), toml_content)
        .map_err(|e| format!("Failed to write pace.toml: {}", e))?;

    let gitignore_content = "/build\n/target\n/pace.lock\n/.pace\n";
    fs::write(project_dir.join(".gitignore"), gitignore_content)
        .map_err(|e| format!("Failed to write .gitignore: {}", e))?;

    let readme_content = if is_lib {
        format!(
            "# {}\n\nWelcome to your new Pace library!\n\n## Getting Started\n\nRun the test suite:\n\n```bash\npace test\n```\n",
            pkg_name
        )
    } else {
        format!(
            "# {}\n\nWelcome to your new Pace project!\n\n## Getting Started\n\nRun the application:\n\n```bash\npace run\n```\n\nRun the test suite:\n\n```bash\npace test\n```\n",
            pkg_name
        )
    };
    fs::write(project_dir.join("README.md"), readme_content)
        .map_err(|e| format!("Failed to write README.md: {}", e))?;

    if is_lib {
        fs::write(
            project_dir.join("LICENSE"),
            "MIT License\n\nCopyright (c) 2026 ...\n",
        )
        .map_err(|e| format!("Failed to write LICENSE: {}", e))?;
        fs::write(
            project_dir.join("CHANGELOG.md"),
            "# Changelog\n\n## [0.1.0] - Initial release\n",
        )
        .map_err(|e| format!("Failed to write CHANGELOG.md: {}", e))?;

        let lib_content = "fn add(a: int, b: int) -> int {\n    return a + b\n}\n\nfn greet() {\n    println(\"⚡ Hello from your Pace library!\")\n}\n";
        fs::write(project_dir.join("src/lib.pace"), lib_content)
            .map_err(|e| format!("Failed to write src/lib.pace: {}", e))?;

        let test_content = format!(
            "import {}\n\nfn main() {{\n    greet()\n    assert(add(2, 3) == 5, \"add(2, 3) should equal 5\")\n}}\n",
            pkg_name
        );
        fs::write(project_dir.join("tests/lib.test.pace"), test_content)
            .map_err(|e| format!("Failed to write tests/lib.test.pace: {}", e))?;
    } else {
        let main_content =
            "fn main() {\n    println(\"⚡ Pace is ready. Build something fast.\")\n}\n";
        fs::write(project_dir.join("src/main.pace"), main_content)
            .map_err(|e| format!("Failed to write src/main.pace: {}", e))?;

        let test_content =
            "fn main() {\n    assert(1 + 1 == 2, \"Sanity check\")\n}\n";
        fs::write(project_dir.join("tests/main.test.pace"), test_content)
            .map_err(|e| format!("Failed to write tests/main.test.pace: {}", e))?;
    }

    Ok(())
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

pub fn parse_manifest(path: &Path) -> Result<PaceToml, String> {
    let content =
        fs::read_to_string(path).map_err(|e| format!("Failed to read pace.toml: {}", e))?;
    toml::from_str(&content).map_err(|e| format!("Failed to parse pace.toml: {}", e))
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
        assert!(temp_dir.join("tests/main.test.pace").exists());
        assert!(temp_dir.join("README.md").exists());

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
        assert!(temp_dir.join("tests/lib.test.pace").exists());
        assert!(temp_dir.join("LICENSE").exists());
        assert!(temp_dir.join("CHANGELOG.md").exists());

        let _ = fs::remove_dir_all(&temp_dir);
    }
}
