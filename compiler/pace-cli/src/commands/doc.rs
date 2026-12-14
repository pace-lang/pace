use std::env;
use std::fs;
use std::path::PathBuf;

use crate::{
    LockOptions, get_project_info, resolve_package_deps_for_root, resolve_package_deps_for_toml,
};

pub(crate) async fn execute_doc(
    file: Option<String>,
    json: bool,
    markdown: bool,
    output: Option<PathBuf>,
    open: bool,
) -> Result<(), String> {
    let cwd = env::current_dir().map_err(|_| "Failed to get current directory")?;
    let (entry_file, pkg_name, deps, ws_root, default_out_dir) = if let Some(f) = file {
        let p = PathBuf::from(&f);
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
            let d =
                resolve_package_deps_for_root(&root, false, false, LockOptions::default()).await?;
            (Some(root.clone()), d)
        } else {
            (None, std::collections::HashMap::new())
        };
        let out_dir = ws_root
            .as_ref()
            .map(|r| r.join("build/docs"))
            .unwrap_or_else(|| cwd.join("build/docs"));
        (abs_p, name, deps, ws_root, out_dir)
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
        (entry, project_name, deps, Some(root), out_dir)
    };

    let mut pkg =
        pace_driver::doc::generate_docs(&entry_file, &pkg_name, &deps, ws_root.as_deref())?;
    if let Some(root) = &ws_root {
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
        if let Some(out_path) = output {
            if let Some(parent) = out_path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            fs::write(&out_path, rendered)
                .map_err(|e| format!("Failed to write {}: {}", out_path.display(), e))?;
            println!("Wrote JSON docs to {}", out_path.display());
        } else {
            println!("{}", rendered);
        }
        return Ok(());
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
        let html = pace_driver::doc::render_docs_html(&pkg);
        fs::write(&html_path, html)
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
