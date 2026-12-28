use std::fs;
use std::path::{Path, PathBuf};

use crate::get_project_info;

fn format_single_file(
    path: &Path,
    write: bool,
    check: bool,
    needs_fmt: &mut Vec<PathBuf>,
    errors: &mut Vec<String>,
) {
    if check {
        match fs::read_to_string(path)
            .map_err(|e| format!("Failed to read {}: {}", path.display(), e))
            .and_then(|source| {
                pace_driver::format_source(&source, path)
                    .map(|formatted| source.replace("\r\n", "\n") != formatted)
            }) {
            Err(e) => errors.push(format!("Error formatting {}: {}", path.display(), e)),
            Ok(changed) => {
                if changed {
                    needs_fmt.push(path.to_path_buf());
                }
            }
        }
        return;
    }

    match pace_driver::format_file(path, write) {
        Err(e) => errors.push(format!("Error formatting {}: {}", path.display(), e)),
        Ok(changed) => {
            if changed && write {
                println!("Formatted {}", path.display());
            }
        }
    }
}

fn format_dir_recursively(
    dir: &Path,
    write: bool,
    check: bool,
    needs_fmt: &mut Vec<PathBuf>,
    errors: &mut Vec<String>,
) {
    if dir.is_dir() {
        let entries = match fs::read_dir(dir) {
            Ok(e) => e,
            Err(e) => {
                errors.push(format!("Failed to read {}: {}", dir.display(), e));
                return;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(e) => e,
                Err(e) => {
                    errors.push(e.to_string());
                    continue;
                }
            };
            let path = entry.path();
            if path.is_dir() {
                let skip = path.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                    matches!(n, "target" | ".git" | "node_modules" | "build" | ".cargo")
                }) || crate::commands::test::is_negative_test_path(&path);
                if !skip {
                    format_dir_recursively(&path, write, check, needs_fmt, errors);
                }
            } else if path.extension().is_some_and(|ext| ext == "pace") {
                format_single_file(&path, write, check, needs_fmt, errors);
            }
        }
    }
}

pub(crate) fn execute_fmt(
    paths: Vec<String>,
    stdout: bool,
    check: bool,
    json: bool,
) -> Result<(), String> {
    if stdout && check {
        return Err("Cannot use --stdout and --check together".to_string());
    }
    let mut needs_fmt = Vec::new();
    let mut errors = Vec::new();

    if paths.is_empty() {
        if let Ok((root, _)) = get_project_info() {
            let src_dir = root.join("src");
            let test_dir = root.join("test");
            if src_dir.exists() || test_dir.exists() {
                if src_dir.exists() {
                    format_dir_recursively(
                        &src_dir,
                        !stdout && !check,
                        check,
                        &mut needs_fmt,
                        &mut errors,
                    );
                }
                if test_dir.exists() {
                    format_dir_recursively(
                        &test_dir,
                        !stdout && !check,
                        check,
                        &mut needs_fmt,
                        &mut errors,
                    );
                }
            } else {
                format_dir_recursively(
                    &root,
                    !stdout && !check,
                    check,
                    &mut needs_fmt,
                    &mut errors,
                );
            }
        } else {
            let cwd = std::env::current_dir()
                .map_err(|e| format!("Failed to read current directory: {}", e))?;
            format_dir_recursively(&cwd, !stdout && !check, check, &mut needs_fmt, &mut errors);
        }
    } else {
        for p in &paths {
            let path = Path::new(p);
            if !path.exists() {
                errors.push(format!("Path not found: {}", path.display()));
            } else if path.is_dir() {
                format_dir_recursively(path, !stdout && !check, check, &mut needs_fmt, &mut errors);
            } else {
                format_single_file(path, !stdout && !check, check, &mut needs_fmt, &mut errors);
            }
        }
    }

    if json {
        let files: Vec<String> = needs_fmt
            .iter()
            .map(|p| p.display().to_string())
            .collect();
        let ok = errors.is_empty() && (!check || needs_fmt.is_empty());
        let payload = serde_json::json!({
            "ok": ok,
            "check": check,
            "files_needing_format": files,
            "errors": errors,
        });
        println!("{}", payload);
        if !ok {
            return Err(String::new());
        }
        return Ok(());
    }

    if !errors.is_empty() {
        for err in &errors {
            eprintln!("{}", err);
        }
        return Err(format!("Formatting failed with {} error(s)", errors.len()));
    }
    if check && !needs_fmt.is_empty() {
        for p in &needs_fmt {
            eprintln!("Would reformat {}", p.display());
        }
        return Err(format!(
            "Formatting check failed: {} file(s) need formatting",
            needs_fmt.len()
        ));
    }
    Ok(())
}
