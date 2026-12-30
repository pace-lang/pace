use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use pace_driver::doc::DocOptions;

use crate::{LockOptions, get_project_info, resolve_package_deps_for_toml};

fn short_checksum(checksum: Option<&str>) -> Option<&str> {
    let raw = checksum?.trim();
    let stripped = raw.strip_prefix("sha256:").unwrap_or(raw).trim();
    if stripped.is_empty() {
        return None;
    }
    let end = stripped
        .char_indices()
        .nth(8)
        .map(|(i, _)| i)
        .unwrap_or(stripped.len());
    Some(&stripped[..end])
}

pub(crate) fn expected_api_header(
    name: &str,
    version: Option<&str>,
    checksum: Option<&str>,
) -> String {
    match (version, short_checksum(checksum)) {
        (Some(ver), Some(short)) => format!("# {}@{} ({})", name, ver, short),
        (Some(ver), None) => format!("# {}@{}", name, ver),
        (None, Some(short)) => format!("# {} ({})", name, short),
        (None, None) => format!("# {}", name),
    }
}

fn first_line_matches(path: &Path, expected_header: &str) -> bool {
    let Ok(file) = fs::File::open(path) else {
        return false;
    };
    let mut reader = BufReader::new(file);
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return false;
    }
    line.trim_end_matches(['\r', '\n']) == expected_header
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedApiStub {
    version: Option<String>,
    symbols: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ApiDiff {
    pub package: String,
    pub old_version: Option<String>,
    pub new_version: Option<String>,
    pub removed: Vec<String>,
    pub added: Vec<String>,
    pub changed: Vec<(String, String)>, // (new_display, old_display)
}

impl ApiDiff {
    pub(crate) fn to_json(&self) -> serde_json::Value {
        let changed: Vec<serde_json::Value> = self
            .changed
            .iter()
            .map(|(new_item, old_item)| serde_json::json!({ "to": new_item, "from": old_item }))
            .collect();
        serde_json::json!({
            "package": self.package,
            "old_version": self.old_version,
            "new_version": self.new_version,
            "removed": self.removed,
            "added": self.added,
            "changed": changed,
        })
    }

    pub(crate) fn render(&self) -> String {
        let mut out = String::new();
        let header = match (&self.old_version, &self.new_version) {
            (Some(old_v), Some(new_v)) if old_v != new_v => {
                format!("{} {} -> {} API changes:\n", self.package, old_v, new_v)
            }
            (_, Some(new_v)) => format!("{}@{} API changes:\n", self.package, new_v),
            _ => format!("{} API changes:\n", self.package),
        };
        out.push_str(&header);
        for item in &self.removed {
            out.push_str(&format!("  - removed: {}\n", item));
        }
        for item in &self.added {
            out.push_str(&format!("  + added:   {}\n", item));
        }
        for (new_item, old_item) in &self.changed {
            out.push_str(&format!(
                "  ~ changed: {}   (was: {})\n",
                new_item, old_item
            ));
        }
        out
    }
}

fn parse_header_version(line: &str) -> Option<String> {
    let rest = line.trim().strip_prefix("# ")?;
    let without_checksum = rest.split(" (").next().unwrap_or(rest).trim();
    let (_name, ver) = without_checksum.split_once('@')?;
    let ver = ver.trim();
    if ver.is_empty() {
        None
    } else {
        Some(ver.to_string())
    }
}

fn extract_ident(s: &str) -> Option<&str> {
    let trimmed = s.trim_start();
    let end = trimmed
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(trimmed.len());
    if end == 0 {
        None
    } else {
        Some(&trimmed[..end])
    }
}

fn strip_decl_modifiers(sig: &str) -> &str {
    let mut rest = sig.trim();
    loop {
        let mut advanced = false;
        for kw in [
            "export ", "static ", "async ", "unsafe ", "extern ", "private ",
        ] {
            if let Some(next) = rest.strip_prefix(kw) {
                rest = next.trim_start();
                advanced = true;
            }
        }
        if !advanced {
            break;
        }
    }
    rest
}

fn extract_decl_name(sig: &str) -> Option<String> {
    let rest = strip_decl_modifiers(sig);
    for kw in [
        "fn ", "struct ", "class ", "enum ", "trait ", "actor ", "type ", "const ", "let ", "var ",
    ] {
        if let Some(after_kw) = rest.strip_prefix(kw) {
            return extract_ident(after_kw).map(String::from);
        }
    }
    if rest.starts_with("extension ") {
        let clean = rest.trim_end_matches('{').trim();
        return Some(clean.to_string());
    }
    extract_ident(rest).map(String::from)
}

fn format_member_display(owner: &str, member_sig: &str) -> String {
    let trimmed = member_sig.trim();
    if let Some(after_fn) = trimmed.strip_prefix("fn ") {
        format!("{}.{}", owner, after_fn.trim_start())
    } else {
        format!("{}.{}", owner, trimmed)
    }
}

fn parse_api_stub(content: &str) -> ParsedApiStub {
    let mut version = None;
    let mut symbols = BTreeMap::new();
    let mut current_owner: Option<String> = None;

    for (idx, raw_line) in content.lines().enumerate() {
        let trimmed = raw_line.trim();
        if idx == 0 && trimmed.starts_with("# ") {
            version = parse_header_version(trimmed);
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with('@') {
            continue;
        }
        if current_owner.is_some() {
            if trimmed == "}" {
                current_owner = None;
                continue;
            }
            if let Some(owner) = &current_owner
                && let Some(member_name) = extract_decl_name(trimmed)
            {
                let key = format!("{}.{}", owner, member_name);
                let display = format_member_display(owner, trimmed);
                symbols.insert(key, display);
            }
            continue;
        }

        if let Some(header) = trimmed.strip_suffix('{') {
            let header_trimmed = header.trim();
            if let Some(name) = extract_decl_name(header_trimmed) {
                symbols.insert(name.clone(), header_trimmed.to_string());
                current_owner = Some(name);
            }
        } else if let Some(name) = extract_decl_name(trimmed) {
            symbols.insert(name, trimmed.to_string());
        }
    }

    ParsedApiStub { version, symbols }
}

pub(crate) fn diff_api_stubs(
    package: &str,
    old_content: &str,
    new_content: &str,
) -> Option<ApiDiff> {
    let old = parse_api_stub(old_content);
    let new = parse_api_stub(new_content);

    let mut removed = Vec::new();
    let mut added = Vec::new();
    let mut changed = Vec::new();

    for (key, old_sig) in &old.symbols {
        match new.symbols.get(key) {
            None => removed.push(old_sig.clone()),
            Some(new_sig) if new_sig != old_sig => changed.push((new_sig.clone(), old_sig.clone())),
            Some(_) => {}
        }
    }
    for (key, new_sig) in &new.symbols {
        if !old.symbols.contains_key(key) {
            added.push(new_sig.clone());
        }
    }

    if removed.is_empty() && added.is_empty() && changed.is_empty() {
        return None;
    }

    Some(ApiDiff {
        package: package.to_string(),
        old_version: old.version,
        new_version: new.version,
        removed,
        added,
        changed,
    })
}

/// Generates or refreshes gitignored `.pace/api/<pkg>.api` signature stubs for all
/// resolved dependencies in `root`, stamped with each locked package's version and
/// short SHA-256 checksum. When an existing stub changes, writes `.pace/diffs/<pkg>.diff`
/// and optionally prints a compact summary. Also removes stale `.api` and `.diff` files
/// for removed dependencies.
pub(crate) async fn sync_project_api_stubs_with_diffs(
    root: &Path,
    print_summary: bool,
) -> Result<(Vec<PathBuf>, Vec<ApiDiff>), String> {
    let manifest_path = root.join("pace.toml");
    if !manifest_path.is_file() {
        return Ok((Vec::new(), Vec::new()));
    }
    let toml = pace_pkg::parse_manifest(&manifest_path)?;
    let lock = pace_pkg::resolve::DependencyResolver::read_lockfile(&root.join("pace.lock")).ok();

    let lock_opts = LockOptions {
        offline: true,
        ..LockOptions::default()
    };
    let deps = resolve_package_deps_for_toml(root, &toml, false, false, lock_opts).await?;
    let sorted_deps: BTreeMap<&String, &PathBuf> = deps.iter().collect();

    let api_dir = root.join(".pace/api");
    let diffs_dir = root.join(".pace/diffs");
    let mut active_api_files = BTreeSet::new();
    let mut active_diff_files = BTreeSet::new();
    let mut written = Vec::new();
    let mut diffs = Vec::new();
    let mut errors = Vec::new();

    for (dep_name, dep_dir) in sorted_deps {
        let dep_src = dep_dir.join("src");
        let entry = dep_src.join("lib.pace");
        if !entry.is_file() {
            continue;
        }

        let locked_pkg = lock
            .as_ref()
            .and_then(|l| l.packages.get(dep_name.as_str()));
        let version = locked_pkg.map(|p| p.version.clone()).or_else(|| {
            pace_pkg::parse_manifest(&dep_dir.join("pace.toml"))
                .ok()
                .map(|m| m.package.version)
        });
        let checksum = locked_pkg.and_then(|p| p.checksum.as_deref());
        let header = expected_api_header(dep_name, version.as_deref(), checksum);

        let filename = format!("{}.api", dep_name);
        let diff_filename = format!("{}.diff", dep_name);
        let out_path = api_dir.join(&filename);
        let diff_path = diffs_dir.join(&diff_filename);
        active_api_files.insert(filename);
        active_diff_files.insert(diff_filename);

        if checksum.is_some() && first_line_matches(&out_path, &header) {
            continue;
        }

        let previous_stub = fs::read_to_string(&out_path).ok();

        match pace_driver::doc::generate_docs_with_options(
            &entry,
            dep_name,
            &deps,
            Some(&dep_src),
            DocOptions {
                include_std: false,
                json_errors: false,
            },
        ) {
            Ok(mut pkg) => {
                pkg.version = version;
                let rendered = pace_driver::doc::render_docs_api_stub(&pkg, checksum);
                if let Err(e) = fs::create_dir_all(&api_dir) {
                    errors.push(format!("failed to create {}: {}", api_dir.display(), e));
                    continue;
                }
                if let Err(e) = fs::write(&out_path, &rendered) {
                    errors.push(format!("failed to write {}: {}", out_path.display(), e));
                    continue;
                }
                if let Some(prev) = previous_stub.as_deref() {
                    if let Some(diff) = diff_api_stubs(dep_name, prev, &rendered) {
                        let rendered_diff = diff.render();
                        if let Err(e) = fs::create_dir_all(&diffs_dir) {
                            errors.push(format!("failed to create {}: {}", diffs_dir.display(), e));
                        } else if let Err(e) = fs::write(&diff_path, &rendered_diff) {
                            errors.push(format!("failed to write {}: {}", diff_path.display(), e));
                        } else if print_summary {
                            print!("{}", rendered_diff);
                        }
                        diffs.push(diff);
                    } else if diff_path.is_file() {
                        let _ = fs::remove_file(&diff_path);
                    }
                }
                written.push(out_path);
            }
            Err(e) => {
                errors.push(format!("failed to generate stub for '{}': {}", dep_name, e));
            }
        }
    }

    if api_dir.is_dir()
        && let Ok(entries) = fs::read_dir(&api_dir)
    {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("api")
                && let Some(name) = path.file_name().and_then(|n| n.to_str())
                && !active_api_files.contains(name)
            {
                let _ = fs::remove_file(&path);
            }
        }
    }

    if diffs_dir.is_dir()
        && let Ok(entries) = fs::read_dir(&diffs_dir)
    {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("diff")
                && let Some(name) = path.file_name().and_then(|n| n.to_str())
                && !active_diff_files.contains(name)
            {
                let _ = fs::remove_file(&path);
            }
        }
    }

    if !errors.is_empty() && written.is_empty() {
        return Err(errors.join("; "));
    }
    for err in errors {
        eprintln!("Warning: {}", err);
    }

    Ok((written, diffs))
}

#[cfg(test)]
pub(crate) async fn sync_project_api_stubs(root: &Path) -> Result<Vec<PathBuf>, String> {
    let (written, _) = sync_project_api_stubs_with_diffs(root, true).await?;
    Ok(written)
}

/// Best-effort sync for the current project after `add`/`install`/`update`/`remove`.
pub(crate) async fn sync_current_project_api_stubs() -> Vec<ApiDiff> {
    let Ok((root, _)) = get_project_info() else {
        return Vec::new();
    };
    match sync_project_api_stubs_with_diffs(&root, true).await {
        Ok((_, diffs)) => diffs,
        Err(e) => {
            eprintln!("Warning: failed to refresh .pace/api stubs: {}", e);
            Vec::new()
        }
    }
}

pub(crate) fn read_current_lock() -> Option<pace_pkg::resolve::PaceLock> {
    let (root, _) = get_project_info().ok()?;
    pace_pkg::resolve::DependencyResolver::read_lockfile(&root.join("pace.lock")).ok()
}

pub(crate) fn render_pkg_command_json(
    command: &str,
    old_lock: Option<&pace_pkg::resolve::PaceLock>,
    new_lock: Option<&pace_pkg::resolve::PaceLock>,
    api_diffs: &[ApiDiff],
) -> String {
    let mut added = BTreeMap::new();
    let mut updated = serde_json::Map::new();
    let mut removed = Vec::new();
    let mut packages = BTreeMap::new();

    if let Some(new_l) = new_lock {
        for (name, new_pkg) in &new_l.packages {
            packages.insert(name.clone(), new_pkg.version.clone());
            match old_lock.and_then(|o| o.packages.get(name)) {
                None => {
                    added.insert(name.clone(), new_pkg.version.clone());
                }
                Some(old_pkg) if old_pkg.version != new_pkg.version => {
                    updated.insert(
                        name.clone(),
                        serde_json::json!({
                            "from": old_pkg.version,
                            "to": new_pkg.version,
                        }),
                    );
                }
                Some(_) => {}
            }
        }
    }
    if let Some(old_l) = old_lock {
        for name in old_l.packages.keys() {
            let still_present = new_lock.is_some_and(|n| n.packages.contains_key(name));
            if !still_present {
                removed.push(name.clone());
            }
        }
    }

    let diffs_json: Vec<serde_json::Value> = api_diffs.iter().map(ApiDiff::to_json).collect();
    serde_json::json!({
        "ok": true,
        "command": command,
        "added": added,
        "updated": updated,
        "removed": removed,
        "packages": packages,
        "api_diffs": diffs_json,
    })
    .to_string()
}

/// Syncs `.pace/api` stubs quietly (no stdout diff printing) for `--json` commands.
pub(crate) async fn sync_current_project_api_stubs_quiet() -> Vec<ApiDiff> {
    let Ok((root, _)) = get_project_info() else {
        return Vec::new();
    };
    match sync_project_api_stubs_with_diffs(&root, false).await {
        Ok((_, diffs)) => diffs,
        Err(e) => {
            eprintln!("Warning: failed to refresh .pace/api stubs: {}", e);
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_expected_api_header_variants() {
        assert_eq!(
            expected_api_header("stride", Some("0.4.2"), Some("sha256:abcdef0123456789")),
            "# stride@0.4.2 (abcdef01)"
        );
        assert_eq!(
            expected_api_header("stride", Some("0.4.2"), Some("1234567890abcdef")),
            "# stride@0.4.2 (12345678)"
        );
        assert_eq!(
            expected_api_header("local_lib", Some("0.1.0"), None),
            "# local_lib@0.1.0"
        );
        assert_eq!(
            expected_api_header("local_lib", Some("0.1.0"), Some("")),
            "# local_lib@0.1.0"
        );
    }

    #[tokio::test]
    async fn sync_generates_and_cleans_up_local_dep_stubs() {
        let base = std::env::temp_dir().join(format!("pace_api_stub_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let dep_dir = base.join("dep_math");
        let app_dir = base.join("my_app");
        fs::create_dir_all(dep_dir.join("src")).unwrap();
        fs::create_dir_all(app_dir.join("src")).unwrap();

        fs::write(
            dep_dir.join("pace.toml"),
            "[package]\nname = \"dep_math\"\nversion = \"0.2.1\"\n\n[environment]\nsdk = \">=0.4.0\"\n",
        )
        .unwrap();
        fs::write(
            dep_dir.join("src/lib.pace"),
            "export fn add(a: int, b: int) -> int {\n    return a + b\n}\n\nfn secret() -> int {\n    return 0\n}\n",
        )
        .unwrap();

        fs::write(
            app_dir.join("pace.toml"),
            "[package]\nname = \"my_app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.4.0\"\n\n[dependencies]\ndep_math = { path = \"../dep_math\" }\n",
        )
        .unwrap();
        fs::write(app_dir.join("src/main.pace"), "fn main() {}\n").unwrap();

        let api_dir = app_dir.join(".pace/api");
        fs::create_dir_all(&api_dir).unwrap();
        let stale = api_dir.join("old_pkg.api");
        fs::write(&stale, "# old_pkg@0.1.0\n").unwrap();

        let written = sync_project_api_stubs(&app_dir).await.unwrap();
        assert_eq!(written.len(), 1);
        let stub_path = api_dir.join("dep_math.api");
        assert!(stub_path.is_file());
        assert!(!stale.exists(), "stale .api stub should be removed");

        let stub = fs::read_to_string(&stub_path).unwrap();
        assert!(stub.starts_with("# dep_math@0.2.1\n"));
        assert!(stub.contains("fn add(a: int, b: int) -> int"));
        assert!(!stub.contains("secret"));

        // Update dep_math to 0.3.0 with a changed signature and an added function.
        fs::write(
            dep_dir.join("pace.toml"),
            "[package]\nname = \"dep_math\"\nversion = \"0.3.0\"\n\n[environment]\nsdk = \">=0.4.0\"\n",
        )
        .unwrap();
        fs::write(
            dep_dir.join("src/lib.pace"),
            "export fn add(a: float, b: float) -> float {\n    return a + b\n}\n\nexport fn sub(a: int, b: int) -> int {\n    return a - b\n}\n",
        )
        .unwrap();

        let diffs_dir = app_dir.join(".pace/diffs");
        fs::create_dir_all(&diffs_dir).unwrap();
        let stale_diff = diffs_dir.join("old_pkg.diff");
        fs::write(&stale_diff, "old_pkg 0.1.0 -> 0.2.0 API changes:\n").unwrap();

        sync_project_api_stubs(&app_dir).await.unwrap();
        assert!(!stale_diff.exists(), "stale .diff file should be removed");
        let diff_path = diffs_dir.join("dep_math.diff");
        assert!(diff_path.is_file(), "dep_math.diff should be written");
        let diff_text = fs::read_to_string(&diff_path).unwrap();
        assert!(diff_text.contains("dep_math 0.2.1 -> 0.3.0 API changes:"));
        assert!(diff_text.contains("+ added:"));
        assert!(diff_text.contains("fn sub(a: int, b: int) -> int"));
        assert!(diff_text.contains("~ changed:"));
        assert!(diff_text.contains("fn add(a: float, b: float) -> float"));
        assert!(diff_text.contains("(was: fn add(a: int, b: int) -> int)"));

        // Re-running with no further changes removes the old diff file.
        sync_project_api_stubs(&app_dir).await.unwrap();
        assert!(
            !diff_path.exists(),
            "diff should be cleared when API is unchanged"
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn diffs_member_additions_removals_and_changes() {
        let old_stub = "\
# stride@0.3.0 (11111111)
class App {
  fn getJson(path: string, handler: string)
  fn listen(port: int)
}
class Context {
  fn param(name: string) -> string
}
";
        let new_stub = "\
# stride@0.4.2 (22222222)
class App {
  fn getResult(path: string, handler: string, middlewares: List<string> = [])
  fn listen(port: int)
}
class Context {
  fn param(name: string) -> string?
}
";
        let diff = diff_api_stubs("stride", old_stub, new_stub).expect("expected diff");
        assert_eq!(diff.old_version.as_deref(), Some("0.3.0"));
        assert_eq!(diff.new_version.as_deref(), Some("0.4.2"));
        assert_eq!(
            diff.removed,
            vec!["App.getJson(path: string, handler: string)"]
        );
        assert_eq!(
            diff.added,
            vec!["App.getResult(path: string, handler: string, middlewares: List<string> = [])"]
        );
        assert_eq!(
            diff.changed,
            vec![(
                "Context.param(name: string) -> string?".to_string(),
                "Context.param(name: string) -> string".to_string()
            )]
        );

        let rendered = diff.render();
        assert!(rendered.starts_with("stride 0.3.0 -> 0.4.2 API changes:\n"));
        assert!(rendered.contains("  - removed: App.getJson(path: string, handler: string)\n"));
        assert!(rendered.contains(
            "  + added:   App.getResult(path: string, handler: string, middlewares: List<string> = [])\n"
        ));
        assert!(rendered.contains(
            "  ~ changed: Context.param(name: string) -> string?   (was: Context.param(name: string) -> string)\n"
        ));

        assert!(diff_api_stubs("stride", new_stub, new_stub).is_none());
    }

    #[test]
    fn renders_pkg_command_json_with_lock_and_api_diffs() {
        use pace_pkg::resolve::{LockedPackage, PaceLock};
        let mut old_packages = BTreeMap::new();
        old_packages.insert(
            "stride".to_string(),
            LockedPackage {
                version: "0.3.0".to_string(),
                source: None,
                checksum: None,
                dev: false,
                dependencies: Vec::new(),
            },
        );
        old_packages.insert(
            "old_dep".to_string(),
            LockedPackage {
                version: "0.1.0".to_string(),
                source: None,
                checksum: None,
                dev: false,
                dependencies: Vec::new(),
            },
        );
        let old_lock = PaceLock {
            version: 1,
            packages: old_packages,
        };

        let mut new_packages = BTreeMap::new();
        new_packages.insert(
            "stride".to_string(),
            LockedPackage {
                version: "0.4.2".to_string(),
                source: None,
                checksum: None,
                dev: false,
                dependencies: Vec::new(),
            },
        );
        new_packages.insert(
            "sqlite".to_string(),
            LockedPackage {
                version: "0.3.1".to_string(),
                source: None,
                checksum: None,
                dev: false,
                dependencies: Vec::new(),
            },
        );
        let new_lock = PaceLock {
            version: 1,
            packages: new_packages,
        };

        let diff = ApiDiff {
            package: "stride".to_string(),
            old_version: Some("0.3.0".to_string()),
            new_version: Some("0.4.2".to_string()),
            removed: vec!["App.getJson()".to_string()],
            added: vec!["App.getResult()".to_string()],
            changed: Vec::new(),
        };

        let raw = render_pkg_command_json("update", Some(&old_lock), Some(&new_lock), &[diff]);
        assert!(!raw.contains('\n'));
        let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(parsed["ok"], true);
        assert_eq!(parsed["command"], "update");
        assert_eq!(parsed["added"]["sqlite"], "0.3.1");
        assert_eq!(parsed["updated"]["stride"]["from"], "0.3.0");
        assert_eq!(parsed["updated"]["stride"]["to"], "0.4.2");
        assert_eq!(parsed["removed"][0], "old_dep");
        assert_eq!(parsed["api_diffs"][0]["package"], "stride");
    }
}
