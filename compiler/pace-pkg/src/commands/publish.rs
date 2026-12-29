use super::auth::resolve_publish_token;
use super::registry_base_url;
use crate::{find_manifest, parse_manifest, semver_req::VersionConstraint, validate_package_name};
use flate2::Compression;
use flate2::write::GzEncoder;
use reqwest::multipart;
use std::env;
use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::Path;

const MAX_PUBLISH_BYTES: usize = 5 * 1024 * 1024;

#[derive(Debug, Clone)]
struct GitignoreRule {
    negated: bool,
    anchored: bool,
    pattern: String,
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

pub const MAX_AGENT_GUIDE_BYTES: usize = 4 * 1024;

/// Validates an optional `AGENT.md` package guide against the 4 KB size cap.
pub fn validate_agent_guide(root: &Path) -> Result<(), String> {
    let guide_path = root.join("AGENT.md");
    if !guide_path.exists() {
        return Ok(());
    }
    let content = fs::read_to_string(&guide_path)
        .map_err(|e| format!("Failed to read AGENT.md: {}", e))?;
    if content.len() > MAX_AGENT_GUIDE_BYTES {
        return Err(format!(
            "AGENT.md is too large ({} bytes, max {} bytes / 4 KB). Keep it concise with 1 minimal snippet, 3-5 gotchas, and breaking changes.",
            content.len(),
            MAX_AGENT_GUIDE_BYTES
        ));
    }
    Ok(())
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

fn collect_ignore_patterns(root: &Path) -> Vec<String> {
    let mut patterns = vec![
        "target".to_string(),
        "build".to_string(),
        ".git".to_string(),
        ".pace".to_string(),
        "pace.lock".to_string(),
        ".env".to_string(),
        ".env.*".to_string(),
        ".DS_Store".to_string(),
        "/test".to_string(),
        "/tests".to_string(),
        "/example".to_string(),
        "/examples".to_string(),
        "/.gitignore".to_string(),
        "/.paceignore".to_string(),
        "/.github".to_string(),
    ];

    for filename in [".gitignore", ".paceignore"] {
        let ignore_path = root.join(filename);
        if ignore_path.exists()
            && let Ok(content) = fs::read_to_string(&ignore_path)
        {
            for line in content.lines() {
                let trimmed = line.trim();
                if !trimmed.is_empty() && !trimmed.starts_with('#') {
                    patterns.push(trimmed.trim_end_matches('/').to_string());
                }
            }
        }
    }

    patterns
}

fn build_package_tarball(
    root: &Path,
    gitignore_patterns: &[String],
) -> Result<(Vec<u8>, Vec<String>), String> {
    let mut tar_bytes = Vec::new();
    let mut included_files = Vec::new();
    {
        let enc = GzEncoder::new(&mut tar_bytes, Compression::best());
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
                included_files.push(relative.to_string_lossy().replace('\\', "/"));
            }
        }

        let mut enc = tar
            .into_inner()
            .map_err(|e| format!("Failed to finish tar: {}", e))?;
        enc.try_finish()
            .map_err(|e| format!("Failed to finish gzip: {}", e))?;
    }
    included_files.sort();
    Ok((tar_bytes, included_files))
}

fn check_git_clean(root: &Path) -> Option<Vec<String>> {
    let output = std::process::Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(root)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let dirty: Vec<String> = stdout
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    Some(dirty)
}

pub async fn publish() -> Result<(), String> {
    publish_full(false, false).await
}

pub async fn publish_with_options(dry_run: bool) -> Result<(), String> {
    publish_full(dry_run, false).await
}

pub async fn publish_full(dry_run: bool, allow_dirty: bool) -> Result<(), String> {
    publish_with_confirmation(dry_run, allow_dirty, false).await
}

async fn check_version_already_published(
    client: &reqwest::Client,
    base_url: &str,
    pkg_name: &str,
    version: &str,
) -> Result<bool, String> {
    let url = format!(
        "{}/api/packages/{}/versions/{}",
        base_url, pkg_name, version
    );
    let res = client
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("Failed to check existing package version: {}", e))?;

    if res.status().is_success() {
        Ok(true)
    } else if res.status() == reqwest::StatusCode::NOT_FOUND {
        Ok(false)
    } else {
        Err(format!(
            "Failed to check existing package version ({})",
            res.status()
        ))
    }
}

fn collect_manifest_warnings(toml: &crate::PaceToml) -> Vec<String> {
    let mut warnings = Vec::new();
    match toml.package.description.as_deref().map(str::trim) {
        None | Some("") | Some("A pace package") => {
            warnings.push(
                "pace.toml: package.description is missing or still set to the default placeholder"
                    .to_string(),
            );
        }
        _ => {}
    }
    match toml.package.license.as_deref().map(str::trim) {
        None | Some("") => {
            warnings.push("pace.toml: package.license is missing".to_string());
        }
        _ => {}
    }
    match toml.package.repository.as_deref().map(str::trim) {
        None | Some("") | Some("https://github.com/your/repo") => {
            warnings.push(
                "pace.toml: package.repository is missing or still set to the default placeholder"
                    .to_string(),
            );
        }
        _ => {}
    }
    warnings
}

fn confirm_publish(pkg_name: &str, version: &str, base_url: &str) -> Result<bool, String> {
    if !io::stdin().is_terminal() {
        return Err(
            "Publishing requires confirmation. Re-run with --yes (-y) in non-interactive environments."
                .to_string(),
        );
    }

    println!("Publishing is forever; packages cannot be unpublished.");
    println!("Policy details are available at {}/terms", base_url);
    println!();
    print!(
        "Do you want to publish {} {} to {} (y/N)? ",
        pkg_name, version, base_url
    );
    io::stdout()
        .flush()
        .map_err(|e| format!("Failed to flush stdout: {}", e))?;

    let mut input = String::new();
    io::stdin()
        .read_line(&mut input)
        .map_err(|e| format!("Failed to read confirmation input: {}", e))?;

    let answer = input.trim().to_ascii_lowercase();
    Ok(answer == "y" || answer == "yes")
}

fn validate_publish_sdk(sdk_req: &str, compiler_version: &semver::Version) -> Result<(), String> {
    VersionConstraint::parse(sdk_req)
        .map_err(|e| format!("Invalid SDK requirement '{}' in pace.toml: {}", sdk_req, e))?;
    if !crate::resolve::is_sdk_compatible(Some(sdk_req), compiler_version) {
        return Err(format!(
            "Cannot publish package: SDK requirement '{}' is not compatible with installed Pace version v{}. Update [environment].sdk or upgrade Pace before publishing.",
            sdk_req, compiler_version
        ));
    }
    Ok(())
}

pub struct PublishOutcome {
    pub package: String,
    pub version: String,
    pub dry_run: bool,
    pub files: Vec<String>,
    pub bytes: usize,
    pub url: Option<String>,
    pub warnings: Vec<String>,
}

pub async fn publish_with_confirmation(
    dry_run: bool,
    allow_dirty: bool,
    yes: bool,
) -> Result<(), String> {
    publish_with_options_full(dry_run, allow_dirty, yes, false)
        .await
        .map(|_| ())
}

pub async fn publish_with_options_full(
    dry_run: bool,
    allow_dirty: bool,
    yes: bool,
    quiet: bool,
) -> Result<PublishOutcome, String> {
    let mut warnings = Vec::new();
    let current_dir = env::current_dir().map_err(|_| "Failed to get current directory")?;
    let manifest_path = find_manifest(&current_dir)
        .ok_or("No pace.toml found in this directory or any parent directory")?;

    let root = manifest_path.parent().ok_or("Invalid manifest path")?;
    if !allow_dirty
        && let Some(dirty_files) = check_git_clean(root)
        && !dirty_files.is_empty()
    {
        if dry_run {
            let msg = format!(
                "working tree has {} uncommitted change(s); pass --allow-dirty when publishing",
                dirty_files.len()
            );
            if quiet {
                warnings.push(msg);
            } else {
                eprintln!("warning: {}", msg);
            }
        } else {
            return Err(format!(
                "Working tree has {} uncommitted change(s). Commit/stash them or pass --allow-dirty to publish anyway.",
                dirty_files.len()
            ));
        }
    }
    let toml = parse_manifest(&manifest_path)?;

    validate_package_name(&toml.package.name)?;
    semver::Version::parse(&toml.package.version).map_err(|e| {
        format!(
            "Invalid package version '{}' in pace.toml: {}",
            toml.package.version, e
        )
    })?;
    let compiler_version = crate::resolve::current_sdk_version();
    validate_publish_sdk(&toml.environment.sdk, &compiler_version)?;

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

    validate_agent_guide(root)?;

    let gitignore_patterns = collect_ignore_patterns(root);

    let root_owned = root.to_path_buf();
    let (tarball_bytes, included_files) = tokio::task::spawn_blocking(move || {
        build_package_tarball(&root_owned, &gitignore_patterns)
    })
    .await
    .map_err(|e| format!("Tarball task failed: {}", e))??;

    if tarball_bytes.is_empty() || included_files.is_empty() {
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
            let msg = "README.md not found; publishing without README".to_string();
            if quiet {
                warnings.push(msg);
            } else {
                eprintln!("warning: {}", msg);
            }
            String::new()
        }
    };

    let base_url = registry_base_url();
    let client = crate::resolve::build_http_client();

    match check_version_already_published(
        &client,
        &base_url,
        &toml.package.name,
        &toml.package.version,
    )
    .await
    {
        Ok(true) if dry_run => {
            let msg = format!(
                "version {} of '{}' is already published on {}. Bump the version in pace.toml before publishing.",
                toml.package.version, toml.package.name, base_url
            );
            if quiet {
                warnings.push(msg);
            } else {
                eprintln!("warning: {}", msg);
            }
        }
        Ok(true) => {
            return Err(format!(
                "Version {} of '{}' is already published on {}. Bump the version in pace.toml before publishing.",
                toml.package.version, toml.package.name, base_url
            ));
        }
        Ok(false) => {}
        Err(e) if dry_run => {
            if quiet {
                warnings.push(e);
            } else {
                eprintln!("warning: {}", e);
            }
        }
        Err(e) => return Err(e),
    }

    for warning in collect_manifest_warnings(&toml) {
        if quiet {
            warnings.push(warning);
        } else {
            eprintln!("warning: {}", warning);
        }
    }

    let tarball_len = tarball_bytes.len();
    if dry_run {
        if !quiet {
            println!(
                "Dry run passed for {} v{} ({} files, {:.1} KB compressed):",
                toml.package.name,
                toml.package.version,
                included_files.len(),
                tarball_len as f64 / 1024.0
            );
            for f in &included_files {
                println!("  {}", f);
            }
            println!("Package ready and was NOT published.");
        }
        return Ok(PublishOutcome {
            package: toml.package.name,
            version: toml.package.version,
            dry_run: true,
            files: included_files,
            bytes: tarball_len,
            url: None,
            warnings,
        });
    }

    if !yes && !confirm_publish(&toml.package.name, &toml.package.version, &base_url)? {
        return Err("Package upload canceled.".to_string());
    }

    let token = resolve_publish_token(&client, &base_url).await?;

    let description = toml.package.description.unwrap_or_default();

    let url = format!("{}/api/packages/{}/publish", base_url, toml.package.name);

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

    let res = client
        .post(&url)
        .header("Authorization", format!("Bearer {}", token))
        .multipart(form)
        .send()
        .await
        .map_err(|e| format!("Failed to send publish request: {}", e))?;

    if res.status().is_success() {
        let pkg_url = format!("{}/packages/{}", base_url, toml.package.name);
        if !quiet {
            println!(
                "Successfully published {} v{}",
                toml.package.name, toml.package.version
            );
            println!("Package page: {}", pkg_url);
        }
        Ok(PublishOutcome {
            package: toml.package.name,
            version: toml.package.version,
            dry_run: false,
            files: included_files,
            bytes: tarball_len,
            url: Some(pkg_url),
            warnings,
        })
    } else {
        let status = res.status();
        let text = res.text().await.unwrap_or_default();
        if let Ok(json) = serde_json::from_str::<serde_json::Value>(&text)
            && let Some(err) = json.get("error").and_then(|v| v.as_str())
        {
            return Err(format!("Failed to publish ({}): {}", status, err));
        }
        Err(format!("Failed to publish ({}): {}", status, text))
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
        assert!(is_ignored_path(
            "root_only",
            Path::new("root_only"),
            &patterns
        ));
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
    fn test_paceignore_layers_and_excludes_test_and_example() {
        let temp_dir =
            std::env::temp_dir().join(format!("pace_publish_ignore_{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp_dir);

        crate::scaffold_project(temp_dir.to_str().unwrap(), true).unwrap();
        fs::create_dir_all(temp_dir.join(".github/workflows")).unwrap();
        fs::write(temp_dir.join(".github/workflows/ci.yml"), "name: CI\n").unwrap();

        let patterns = collect_ignore_patterns(&temp_dir);
        let (tar_bytes, included) = build_package_tarball(&temp_dir, &patterns).unwrap();

        assert!(!tar_bytes.is_empty());
        assert_eq!(
            included,
            vec![
                "CHANGELOG.md",
                "LICENSE",
                "README.md",
                "pace.toml",
                "src/lib.pace",
            ]
        );

        // Verify .paceignore can re-include a gitignored file via `!`
        fs::write(temp_dir.join("notes.tmp"), "keep me\n").unwrap();
        fs::write(temp_dir.join(".gitignore"), "*.tmp\n").unwrap();
        fs::write(temp_dir.join(".paceignore"), "!notes.tmp\n").unwrap();
        let patterns2 = collect_ignore_patterns(&temp_dir);
        let (_, included2) = build_package_tarball(&temp_dir, &patterns2).unwrap();
        assert!(included2.contains(&"notes.tmp".to_string()));

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_collect_manifest_warnings_detects_placeholders() {
        let raw = r#"
[package]
name = "demo_pkg"
version = "0.1.0"
description = "A pace package"
repository = "https://github.com/your/repo"

[environment]
sdk = ">=0.1.0"
"#;
        let manifest: crate::PaceToml = toml::from_str(raw).unwrap();
        let warnings = collect_manifest_warnings(&manifest);
        assert_eq!(warnings.len(), 3);
    }

    #[test]
    fn test_validate_publish_sdk() {
        let cur = semver::Version::new(0, 2, 0);
        assert!(validate_publish_sdk(">=0.1.0", &cur).is_ok());
        assert!(validate_publish_sdk(">=0.2.0", &cur).is_ok());
        assert!(validate_publish_sdk(">=0.1.0 <0.3.0", &cur).is_ok());
        assert!(validate_publish_sdk("any", &cur).is_ok());
        assert!(validate_publish_sdk(">=0.3.0", &cur).is_err());
        assert!(validate_publish_sdk("bad-constraint", &cur).is_err());
    }

    #[test]
    fn test_validate_agent_guide_size_cap() {
        let temp_dir =
            std::env::temp_dir().join(format!("pace_agent_guide_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp_dir);
        fs::create_dir_all(&temp_dir).unwrap();

        // Missing AGENT.md is allowed (optional).
        assert!(validate_agent_guide(&temp_dir).is_ok());

        // Exactly at the 4 KB limit is allowed.
        fs::write(temp_dir.join("AGENT.md"), "a".repeat(MAX_AGENT_GUIDE_BYTES)).unwrap();
        assert!(validate_agent_guide(&temp_dir).is_ok());

        // Over 4 KB is rejected.
        fs::write(
            temp_dir.join("AGENT.md"),
            "a".repeat(MAX_AGENT_GUIDE_BYTES + 1),
        )
        .unwrap();
        let err = validate_agent_guide(&temp_dir).unwrap_err();
        assert!(err.contains("AGENT.md is too large"));
        assert!(err.contains("4 KB"));

        let _ = fs::remove_dir_all(&temp_dir);
    }
}
