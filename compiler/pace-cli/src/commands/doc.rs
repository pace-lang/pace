use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use pace_driver::doc::DocOptions;

use crate::{
    LockOptions, get_project_info, resolve_package_deps_for_root, resolve_package_deps_for_toml,
};

const LANG_CHEATSHEET: &str = include_str!("../assets/lang_cheatsheet.md");

fn is_file_path_target(target: &str) -> bool {
    target.ends_with(".pace")
        || target.contains('/')
        || target.contains('\\')
        || Path::new(target).exists()
}

fn find_std_root() -> Result<PathBuf, String> {
    pace_driver::analysis::find_std_package_root(None).ok_or_else(|| {
        "Could not locate Pace standard library (set PACE_STD_DIR or install ~/.pace/std)"
            .to_string()
    })
}

fn resolve_module_entry(
    src_dir: &Path,
    segments: &[&str],
    label: &str,
) -> Result<(PathBuf, PathBuf), String> {
    if segments.is_empty() {
        let lib = src_dir.join("lib.pace");
        if lib.is_file() {
            return Ok((lib, src_dir.to_path_buf()));
        }
        let main = src_dir.join("main.pace");
        if main.is_file() {
            return Ok((main, src_dir.to_path_buf()));
        }
        return Err(format!(
            "No src/lib.pace or src/main.pace found for '{}'",
            label
        ));
    }
    let dummy_self = PathBuf::new();
    let entry = pace_driver::analysis::resolve_module_in_src(src_dir, segments, &dummy_self)
        .ok_or_else(|| format!("Module '{}' not found in {}", label, src_dir.display()))?;
    Ok((entry.clone(), entry))
}

async fn load_project_deps_offline() -> (Option<PathBuf>, HashMap<String, PathBuf>) {
    let Ok((root, _)) = get_project_info() else {
        return (None, HashMap::new());
    };
    let manifest_path = root.join("pace.toml");
    let Ok(toml) = pace_pkg::parse_manifest(&manifest_path) else {
        return (Some(root), HashMap::new());
    };
    let lock_opts = LockOptions {
        offline: true,
        ..LockOptions::default()
    };
    let deps = resolve_package_deps_for_toml(&root, &toml, false, false, lock_opts)
        .await
        .unwrap_or_default();
    (Some(root), deps)
}

fn write_or_print(
    rendered: String,
    output: Option<PathBuf>,
    kind_label: &str,
) -> Result<(), String> {
    if let Some(out_path) = output {
        if let Some(parent) = out_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        fs::write(&out_path, rendered)
            .map_err(|e| format!("Failed to write {}: {}", out_path.display(), e))?;
        println!("Wrote {} docs to {}", kind_label, out_path.display());
    } else {
        print!("{}", rendered);
        if !rendered.ends_with('\n') {
            println!();
        }
    }
    Ok(())
}

fn load_guide_from_dir(dir: &Path, label: &str) -> Result<String, String> {
    let guide_path = dir.join("AGENT.md");
    if !guide_path.is_file() {
        return Err(format!(
            "Package '{}' does not ship an AGENT.md guide. Run `pace doc {}` for public API signatures.",
            label, label
        ));
    }
    fs::read_to_string(&guide_path)
        .map_err(|e| format!("Failed to read {}: {}", guide_path.display(), e))
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn execute_doc(
    target: Option<String>,
    lang: bool,
    guide: bool,
    search: Option<String>,
    html: bool,
    json: bool,
    markdown: bool,
    output: Option<PathBuf>,
    open: bool,
) -> Result<(), String> {
    if lang {
        return write_or_print(LANG_CHEATSHEET.to_string(), output, "language cheat-sheet");
    }

    if guide {
        let (label, content) = if let Some(ref t) = target {
            let pkg_key = t
                .split('.')
                .find(|s| !s.is_empty())
                .ok_or_else(|| format!("Invalid doc target '{}'", t))?;
            let (_ws_root, deps) = load_project_deps_offline().await;
            let dep_dir = deps.get(pkg_key).ok_or_else(|| {
                format!(
                    "Unknown package '{}'. Pass a dependency in pace.toml or run `pace doc --guide` inside a package.",
                    pkg_key
                )
            })?;
            (pkg_key.to_string(), load_guide_from_dir(dep_dir, pkg_key)?)
        } else {
            let (root, pkg_name) = get_project_info()?;
            (pkg_name.clone(), load_guide_from_dir(&root, &pkg_name)?)
        };
        if json {
            let rendered = serde_json::json!({
                "package": label,
                "guide": content,
            })
            .to_string();
            return write_or_print(rendered, output, "AGENT.md guide JSON");
        }
        return write_or_print(content, output, "AGENT.md guide");
    }

    if let Some(query) = search {
        let mut packages = Vec::new();
        if let Ok(std_root) = find_std_root() {
            let std_lib = std_root.join("src/lib.pace");
            let std_src = std_root.join("src");
            if std_lib.is_file()
                && let Ok(pkg) = pace_driver::doc::generate_docs_with_options(
                    &std_lib,
                    "std",
                    &HashMap::new(),
                    Some(&std_src),
                    DocOptions {
                        include_std: true,
                        json_errors: json,
                    },
                )
            {
                packages.push(pkg);
            }
        }
        let (_ws_root, deps) = load_project_deps_offline().await;
        for (dep_name, dep_dir) in &deps {
            let dep_src = dep_dir.join("src");
            let entry = if dep_src.join("lib.pace").is_file() {
                dep_src.join("lib.pace")
            } else {
                continue;
            };
            if let Ok(mut pkg) = pace_driver::doc::generate_docs_with_options(
                &entry,
                dep_name,
                &deps,
                Some(&dep_src),
                DocOptions {
                    include_std: false,
                    json_errors: json,
                },
            ) {
                if let Ok(toml) = pace_pkg::parse_manifest(&dep_dir.join("pace.toml")) {
                    pkg.version = Some(toml.package.version);
                }
                packages.push(pkg);
            }
        }
        let hits = pace_driver::doc::search_docs(&packages, &query);
        if json {
            let rendered = serde_json::to_string(&hits)
                .map_err(|e| format!("Failed to serialize search JSON: {}", e))?;
            return write_or_print(rendered, output, "JSON search");
        }
        return write_or_print(
            pace_driver::doc::render_search_stubs(&hits),
            output,
            "search",
        );
    }

    let cwd = env::current_dir().map_err(|_| "Failed to get current directory")?;
    let mut is_module_query = false;
    let mut include_std = false;
    let mut pkg_version_override: Option<String> = None;

    let (entry_file, pkg_name, deps, ws_root, scope_root, default_out_dir) = if let Some(ref t) =
        target
    {
        if t == "std" {
            let std_root = find_std_root()?;
            let modules = pace_driver::doc::list_std_modules(&std_root);
            if json {
                let rendered = serde_json::to_string(&modules)
                    .map_err(|e| format!("Failed to serialize std modules JSON: {}", e))?;
                return write_or_print(rendered, output, "JSON");
            }
            let mut out = String::from("# std modules\n");
            for m in modules {
                out.push_str(&format!("{}\n", m));
            }
            return write_or_print(out, output, "std modules");
        } else if let Some(rest) = t.strip_prefix("std.") {
            let std_root = find_std_root()?;
            let segments: Vec<&str> = rest.split('.').filter(|s| !s.is_empty()).collect();
            let (entry, scope) = resolve_module_entry(&std_root.join("src"), &segments, t)?;
            is_module_query = true;
            include_std = true;
            (
                entry,
                t.clone(),
                HashMap::new(),
                None,
                Some(scope),
                cwd.join("build/docs"),
            )
        } else if !is_file_path_target(t) {
            let segments: Vec<&str> = t.split('.').filter(|s| !s.is_empty()).collect();
            let pkg_key = segments
                .first()
                .ok_or_else(|| format!("Invalid doc target '{}'", t))?;
            let (ws_root, deps) = load_project_deps_offline().await;
            let dep_dir = deps.get(*pkg_key).ok_or_else(|| {
                    format!(
                        "Unknown package '{}'. Use 'std.<module>', a dependency in pace.toml, or a .pace file path.",
                        pkg_key
                    )
                })?;
            if let Ok(toml) = pace_pkg::parse_manifest(&dep_dir.join("pace.toml")) {
                pkg_version_override = Some(toml.package.version);
            }
            let sub_segments = &segments[1..];
            let (entry, scope) = resolve_module_entry(&dep_dir.join("src"), sub_segments, t)?;
            is_module_query = true;
            (
                entry,
                t.clone(),
                deps,
                ws_root,
                Some(scope),
                cwd.join("build/docs"),
            )
        } else {
            let p = PathBuf::from(t);
            let abs_p = if p.is_absolute() { p } else { cwd.join(p) };
            let name = abs_p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("module")
                .to_string();
            let (ws_root, deps) = if let Some(manifest_path) = pace_pkg::find_manifest(&abs_p)
                && let Some(root) = manifest_path.parent()
            {
                let root = root.to_path_buf();
                let d = resolve_package_deps_for_root(&root, false, false, LockOptions::default())
                    .await?;
                (Some(root.clone()), d)
            } else {
                (None, HashMap::new())
            };
            let out_dir = ws_root
                .as_ref()
                .map(|r| r.join("build/docs"))
                .unwrap_or_else(|| cwd.join("build/docs"));
            let scope = ws_root.clone();
            (abs_p, name, deps, ws_root, scope, out_dir)
        }
    } else {
        let (root, project_name) = get_project_info()?;
        let manifest_path = root.join("pace.toml");
        let toml = pace_pkg::parse_manifest(&manifest_path)?;
        let deps =
            resolve_package_deps_for_toml(&root, &toml, false, false, LockOptions::default())
                .await?;
        let lib_file = root.join("src/lib.pace");
        let main_file = root.join("src/main.pace");
        let entry = if lib_file.exists() {
            lib_file
        } else if main_file.exists() {
            main_file
        } else {
            return Err("Neither src/lib.pace nor src/main.pace found".to_string());
        };
        let out_dir = root.join("build/docs");
        let scope = Some(root.clone());
        (entry, project_name, deps, Some(root), scope, out_dir)
    };

    let mut pkg = pace_driver::doc::generate_docs_with_options(
        &entry_file,
        &pkg_name,
        &deps,
        scope_root.as_deref(),
        DocOptions {
            include_std,
            json_errors: json,
        },
    )?;

    if let Some(ver) = pkg_version_override {
        pkg.version = Some(ver);
    } else if !is_module_query && let Some(root) = &ws_root {
        let manifest_path = root.join("pace.toml");
        if manifest_path.exists()
            && let Ok(toml) = pace_pkg::parse_manifest(&manifest_path)
        {
            pkg.version = Some(toml.package.version);
            for (dep_name, dep) in toml.dependencies {
                let ver = dep
                    .version()
                    .map(|v| v.to_string())
                    .or_else(|| dep.path().map(|p| format!("path:{}", p)))
                    .unwrap_or_else(|| "*".to_string());
                pkg.dependencies.insert(dep_name, ver);
            }
        }
    }

    if json {
        let rendered = pace_driver::doc::render_docs_json(&pkg)?;
        return write_or_print(rendered, output, "JSON");
    }

    if is_module_query && !html && !markdown && !open && output.is_none() {
        let rendered = pace_driver::doc::render_docs_stubs(&pkg);
        return write_or_print(rendered, None, "signature");
    }

    let out_dir = output.unwrap_or(default_out_dir);
    fs::create_dir_all(&out_dir)
        .map_err(|e| format!("Failed to create {}: {}", out_dir.display(), e))?;

    if markdown {
        let md_path = out_dir.join("README.md");
        let md = pace_driver::doc::render_docs_markdown(&pkg);
        fs::write(&md_path, md)
            .map_err(|e| format!("Failed to write {}: {}", md_path.display(), e))?;
        println!("Generated Markdown docs at {}", md_path.display());
    } else {
        let html_path = out_dir.join("index.html");
        let html_content = pace_driver::doc::render_docs_html(&pkg);
        fs::write(&html_path, html_content)
            .map_err(|e| format!("Failed to write {}: {}", html_path.display(), e))?;
        println!("Generated HTML docs at {}", html_path.display());
        if open {
            #[cfg(target_os = "macos")]
            let _ = std::process::Command::new("open").arg(&html_path).spawn();
            #[cfg(target_os = "windows")]
            let _ = std::process::Command::new("cmd")
                .args(["/C", "start", ""])
                .arg(&html_path)
                .spawn();
            #[cfg(all(unix, not(target_os = "macos")))]
            let _ = std::process::Command::new("xdg-open")
                .arg(&html_path)
                .spawn();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_optional_agent_guide() {
        let dir = std::env::temp_dir().join(format!("pace_doc_guide_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let err = load_guide_from_dir(&dir, "demo").unwrap_err();
        assert!(err.contains("does not ship an AGENT.md guide"));
        assert!(err.contains("pace doc demo"));

        fs::write(dir.join("AGENT.md"), "# Demo Guide\nUse demo.run()\n").unwrap();
        let content = load_guide_from_dir(&dir, "demo").unwrap();
        assert!(content.contains("# Demo Guide"));

        let _ = fs::remove_dir_all(&dir);
    }
}
