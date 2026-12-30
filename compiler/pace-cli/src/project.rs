use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::commands::test::should_descend_test_scan;

pub(crate) struct CurrentDirGuard(PathBuf);

impl CurrentDirGuard {
    pub(crate) fn push(target: &Path) -> Result<Self, String> {
        let prev = env::current_dir().map_err(|_| "Failed to get current directory")?;
        env::set_current_dir(target)
            .map_err(|e| format!("Failed to enter '{}': {}", target.display(), e))?;
        Ok(Self(prev))
    }
}

impl Drop for CurrentDirGuard {
    fn drop(&mut self) {
        let _ = env::set_current_dir(&self.0);
    }
}

/// Resolves workspace member targets for `-p`/`--workspace` flags or virtual workspace roots.
/// Returns `Ok(None)` when operating on a normal standalone package.
pub(crate) fn resolve_workspace_targets(
    package_filter: Option<&str>,
    workspace_flag: bool,
) -> Result<Option<Vec<pace_pkg::workspace::WorkspaceMember>>, String> {
    let cwd = env::current_dir().map_err(|_| "Failed to get current directory")?;
    if package_filter.is_some() || workspace_flag {
        let ws_root = pace_pkg::workspace::find_workspace_root(&cwd).ok_or_else(|| {
            "No enclosing [workspace] found in this directory or any parent directory".to_string()
        })?;
        let ws = pace_pkg::workspace::load_workspace(&ws_root)?;
        let selected = ws
            .select_members(package_filter, workspace_flag, &cwd)?
            .into_iter()
            .cloned()
            .collect();
        return Ok(Some(selected));
    }
    let local_manifest = cwd.join("pace.toml");
    if pace_pkg::workspace::is_workspace_manifest(&local_manifest) {
        let ws_manifest = pace_pkg::workspace::parse_workspace_manifest(&local_manifest)?;
        if ws_manifest.package.is_none() {
            let ws = pace_pkg::workspace::load_workspace(&cwd)?;
            let selected = ws
                .select_members(None, true, &cwd)?
                .into_iter()
                .cloned()
                .collect();
            return Ok(Some(selected));
        }
    }
    Ok(None)
}

pub(crate) fn get_project_info() -> Result<(PathBuf, String), String> {
    let current_dir = env::current_dir().map_err(|_| "Failed to get current directory")?;
    let manifest_path = pace_pkg::find_manifest(&current_dir)
        .ok_or("No pace.toml found in this directory or any parent directory")?;

    let toml = pace_pkg::parse_manifest(&manifest_path)?;
    let root = manifest_path
        .parent()
        .ok_or("Invalid manifest path")?
        .to_path_buf();

    Ok((root, toml.package.name))
}

pub(crate) fn ensure_sdk_compatible(sdk_req: &str) -> Result<(), String> {
    let _ = pace_pkg::semver_req::VersionConstraint::parse(sdk_req)
        .map_err(|_| format!("Invalid SDK version requirement: {}", sdk_req))?;
    let compiler_version = pace_pkg::resolve::current_sdk_version();
    if !pace_pkg::resolve::is_sdk_compatible(Some(sdk_req), &compiler_version) {
        return Err(format!(
            "The current project requires Pace SDK version {}, but you are using {}",
            sdk_req, compiler_version
        ));
    }
    Ok(())
}

#[derive(Default, Clone, Copy)]
pub(crate) struct LockOptions {
    pub(crate) locked: bool,
    pub(crate) frozen: bool,
    pub(crate) offline: bool,
}

#[derive(Default, Clone, Copy)]
pub(crate) struct ExtraBuildOptions {
    pub(crate) emit_c: bool,
    pub(crate) json_diagnostics: bool,
    pub(crate) apply_fixes: bool,
}

pub(crate) fn load_dotenv_files(dir: &Path) {
    for filename in [".env", ".env.local"] {
        let path = dir.join(filename);
        let Ok(content) = fs::read_to_string(&path) else {
            continue;
        };
        for raw_line in content.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let line = line.strip_prefix("export ").unwrap_or(line).trim();
            let Some((key, val)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            if key.is_empty() || env::var_os(key).is_some() {
                continue;
            }
            let mut val = val.trim().to_string();
            if (val.starts_with('"') && val.ends_with('"') && val.len() >= 2)
                || (val.starts_with('\'') && val.ends_with('\'') && val.len() >= 2)
            {
                val = val[1..val.len() - 1].to_string();
            }
            // Safe here: called before spawning worker tasks / child processes.
            unsafe {
                env::set_var(key, val);
            }
        }
    }
}

fn collect_watch_snapshot(root: &Path) -> Vec<(PathBuf, std::time::SystemTime)> {
    let mut entries = Vec::new();
    for entry in walkdir::WalkDir::new(root)
        .into_iter()
        .filter_entry(should_descend_test_scan)
        .filter_map(|e| e.ok())
    {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let is_watched = path.extension().and_then(|e| e.to_str()) == Some("pace")
            || path.file_name().and_then(|n| n.to_str()) == Some("pace.toml");
        if is_watched
            && let Ok(meta) = entry.metadata()
            && let Ok(mtime) = meta.modified()
        {
            entries.push((path.to_path_buf(), mtime));
        }
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    entries
}

pub(crate) async fn watch_loop<F, Fut>(mut task: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<(), String>>,
{
    let root = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut prev = collect_watch_snapshot(&root);
    if let Err(e) = task().await {
        eprintln!("{}", e);
    }
    println!(
        "\n[watch] Watching for changes in {} (Ctrl+C to stop)...",
        root.display()
    );
    loop {
        tokio::time::sleep(std::time::Duration::from_millis(350)).await;
        let curr = collect_watch_snapshot(&root);
        if curr != prev {
            prev = curr;
            println!("\n[watch] Change detected, re-running...");
            if let Err(e) = task().await {
                eprintln!("{}", e);
            }
        }
    }
}

fn stop_watch_child(child: &mut Option<std::process::Child>) {
    if let Some(mut c) = child.take() {
        let _ = c.kill();
        let _ = c.wait();
    }
}

fn spawn_watch_child(bin_path: &Path, run_args: &[String]) -> Option<std::process::Child> {
    match std::process::Command::new(bin_path).args(run_args).spawn() {
        Ok(child) => Some(child),
        Err(e) => {
            eprintln!("[watch] Failed to launch {}: {}", bin_path.display(), e);
            None
        }
    }
}

async fn build_and_restart(
    child: &mut Option<std::process::Child>,
    file: Option<String>,
    release: bool,
    run_args: &[String],
    lock_opts: LockOptions,
) -> Result<(), String> {
    let bin_path = execute_build_for_watch(file, release, lock_opts).await?;
    stop_watch_child(child);
    *child = spawn_watch_child(&bin_path, run_args);
    Ok(())
}

pub(crate) async fn watch_run_loop(
    file: Option<String>,
    release: bool,
    run_args: Vec<String>,
    lock_opts: LockOptions,
) {
    let root = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut prev = collect_watch_snapshot(&root);
    let mut child: Option<std::process::Child> = None;

    if let Err(e) = build_and_restart(&mut child, file.clone(), release, &run_args, lock_opts).await
    {
        eprintln!("{}", e);
    }
    println!(
        "\n[watch] Watching for changes in {} (Ctrl+C to stop)...",
        root.display()
    );

    let ctrl_c = tokio::signal::ctrl_c();
    tokio::pin!(ctrl_c);
    loop {
        tokio::select! {
            _ = &mut ctrl_c => {
                stop_watch_child(&mut child);
                let tmp = pace_driver::cache::pace_temp_dir(&format!("pace-watch-{}", std::process::id()));
                let _ = fs::remove_dir_all(&tmp);
                break;
            }
            _ = tokio::time::sleep(std::time::Duration::from_millis(350)) => {
                if let Some(c) = child.as_mut()
                    && let Ok(Some(_)) = c.try_wait()
                {
                    child = None;
                }
                let curr = collect_watch_snapshot(&root);
                if curr != prev {
                    prev = curr;
                    println!("\n[watch] Change detected, rebuilding...");
                    if let Err(e) = build_and_restart(
                        &mut child,
                        file.clone(),
                        release,
                        &run_args,
                        lock_opts,
                    )
                    .await
                    {
                        eprintln!("{}", e);
                    }
                }
            }
        }
    }
}

fn select_single_bin<'a>(
    bins: &'a [pace_pkg::ResolvedBin],
    package_name: &str,
) -> Result<&'a pace_pkg::ResolvedBin, String> {
    if bins.is_empty() {
        return Err(
            "Cannot run a library package (no [[bin]] target or src/main.pace found; use `pace build` or `pace test`)."
                .to_string(),
        );
    }
    if bins.len() == 1 {
        return Ok(&bins[0]);
    }
    if let Some(matched) = bins.iter().find(|b| b.name == package_name) {
        return Ok(matched);
    }
    let names = bins
        .iter()
        .map(|b| b.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    Err(format!(
        "Multiple [[bin]] targets found ({}); pass a file path to `pace run <path>`",
        names
    ))
}

async fn execute_build_for_watch(
    file: Option<String>,
    release: bool,
    lock_opts: LockOptions,
) -> Result<PathBuf, String> {
    let (target_file, name, pkg_root, deps, is_lib, env_root) = if let Some(f) = file {
        let p = PathBuf::from(&f);
        let name = p
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or("Invalid file name")?
            .to_string();
        let cwd = env::current_dir().map_err(|_| "Failed to get current directory")?;
        let abs_p = if p.is_absolute() { p } else { cwd.join(&p) };
        let (pkg_root, deps) = if let Some(manifest_path) = pace_pkg::find_manifest(&abs_p)
            && let Some(root) = manifest_path.parent()
        {
            let root = root.to_path_buf();
            let deps = resolve_package_deps_for_root(&root, true, false, lock_opts).await?;
            (Some(root), deps)
        } else {
            (None, std::collections::HashMap::new())
        };
        let is_lib = abs_p.file_name().and_then(|n| n.to_str()) == Some("lib.pace");
        if is_lib {
            return Err(
                "Cannot run a library file (src/lib.pace); use `pace build` or `pace test`."
                    .to_string(),
            );
        }
        let env_root = pkg_root.clone().unwrap_or(cwd);
        (abs_p, name, pkg_root, deps, false, env_root)
    } else {
        let (root, project_name) = get_project_info()?;
        let manifest_path = root.join("pace.toml");
        let toml = pace_pkg::parse_manifest(&manifest_path)?;
        let dependencies =
            resolve_package_deps_for_toml(&root, &toml, true, false, lock_opts).await?;
        let bins = toml.resolved_bins(&root);
        let selected = select_single_bin(&bins, &project_name)?;
        if !selected.path.exists() {
            return Err(format!(
                "Binary target '{}' source file not found: {}",
                selected.name,
                selected.path.display()
            ));
        }
        (
            selected.path.clone(),
            selected.name.clone(),
            Some(root.clone()),
            dependencies,
            false,
            root,
        )
    };

    let output_dir =
        pace_driver::cache::pace_temp_dir(&format!("pace-watch-{}", std::process::id()));
    let _ = fs::create_dir_all(&output_dir);
    load_dotenv_files(&env_root);

    pace_driver::compile_file(pace_driver::CompileOptions {
        file_path: &target_file,
        output_dir: &output_dir,
        output_name: &name,
        run: false,
        check_only: false,
        release,
        dependencies: &deps,
        is_lib,
        capture_output: false,
        workspace_root: pkg_root.as_deref(),
        check_target_file: None,
        allow_missing_main: false,
        cache_dir: None,
        run_args: &[],
        emit_c: false,
        json_diagnostics: false,
        apply_fixes: false,
    })?;

    let bin_name = if cfg!(windows) {
        format!("{}.exe", name)
    } else {
        name
    };
    Ok(output_dir.join(bin_name))
}

pub(crate) async fn execute_build_or_run(
    file: Option<String>,
    run: bool,
    check: bool,
    release: bool,
    run_args: &[String],
    lock_opts: LockOptions,
    extra: ExtraBuildOptions,
) -> Result<(), String> {
    if let Some(f) = file {
        let p = PathBuf::from(&f);
        let name = p
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or("Invalid file name")?
            .to_string();
        let cwd = env::current_dir().map_err(|_| "Failed to get current directory")?;
        let abs_p = if p.is_absolute() {
            p.clone()
        } else {
            cwd.join(&p)
        };
        let (pkg_root, deps) = if let Some(manifest_path) = pace_pkg::find_manifest(&abs_p)
            && let Some(root) = manifest_path.parent()
        {
            let root = root.to_path_buf();
            let include_dev = check || pace_driver::is_in_test_dir(&abs_p);
            let deps = resolve_package_deps_for_root(&root, !check, include_dev, lock_opts).await?;
            (Some(root), deps)
        } else {
            (None, std::collections::HashMap::new())
        };

        let mut _temp_run_guard = None;
        let output_dir = if check {
            PathBuf::from(".")
        } else if run {
            let tmp =
                pace_driver::cache::pace_temp_dir(&format!("pace-run-{}", std::process::id()));
            let _ = fs::create_dir_all(&tmp);
            let tmp_clone = tmp.clone();
            _temp_run_guard = Some(std::mem::DropGuard::new(tmp_clone, |dir| {
                let _ = fs::remove_dir_all(&dir);
            }));
            tmp
        } else if let Some(root) = &pkg_root {
            root.join("build")
        } else {
            cwd.join("build")
        };

        let file_name = abs_p.file_name().and_then(|n| n.to_str());
        let is_lib = file_name == Some("lib.pace");
        if run && is_lib {
            return Err(
                "Cannot run a library file (src/lib.pace); use `pace build` or `pace test`."
                    .to_string(),
            );
        }
        if run {
            load_dotenv_files(pkg_root.as_deref().unwrap_or(&cwd));
        }
        let allow_missing_main = check && file_name.is_some_and(|n| n != "main.pace");
        let run_cache_dir = run.then(|| pace_driver::cache::pace_cache_root().join("run"));

        pace_driver::compile_file(pace_driver::CompileOptions {
            file_path: &abs_p,
            output_dir: &output_dir,
            output_name: &name,
            run,
            check_only: check,
            release,
            dependencies: &deps,
            is_lib,
            capture_output: false,
            workspace_root: pkg_root.as_deref(),
            check_target_file: if check { Some(abs_p.as_path()) } else { None },
            allow_missing_main,
            cache_dir: run_cache_dir.as_deref(),
            run_args,
            emit_c: extra.emit_c,
            json_diagnostics: extra.json_diagnostics,
            apply_fixes: extra.apply_fixes,
        })
    } else {
        let (root, project_name) = get_project_info()?;
        let manifest_path = root.join("pace.toml");
        let toml = pace_pkg::parse_manifest(&manifest_path)?;

        // Check never rewrites pace.lock; build/run skip dev-dependencies from production compilation.
        let dependencies =
            resolve_package_deps_for_toml(&root, &toml, !check, check, lock_opts).await?;

        let bins = toml.resolved_bins(&root);
        let lib_file = root.join("src/lib.pace");

        let mut _temp_run_guard = None;
        let output_dir = if run {
            let tmp =
                pace_driver::cache::pace_temp_dir(&format!("pace-run-{}", std::process::id()));
            let _ = fs::create_dir_all(&tmp);
            let tmp_clone = tmp.clone();
            _temp_run_guard = Some(std::mem::DropGuard::new(tmp_clone, |dir| {
                let _ = fs::remove_dir_all(&dir);
            }));
            tmp
        } else {
            root.join("build")
        };
        if run {
            load_dotenv_files(&root);
        }
        let run_cache_dir = run.then(|| pace_driver::cache::pace_cache_root().join("run"));

        if run {
            let selected = select_single_bin(&bins, &project_name)?;
            if !selected.path.exists() {
                return Err(format!(
                    "Binary target '{}' source file not found: {}",
                    selected.name,
                    selected.path.display()
                ));
            }
            pace_driver::compile_file(pace_driver::CompileOptions {
                file_path: &selected.path,
                output_dir: &output_dir,
                output_name: &selected.name,
                run: true,
                check_only: false,
                release,
                dependencies: &dependencies,
                is_lib: false,
                capture_output: false,
                workspace_root: Some(&root),
                check_target_file: None,
                allow_missing_main: false,
                cache_dir: run_cache_dir.as_deref(),
                run_args,
                emit_c: extra.emit_c,
                json_diagnostics: extra.json_diagnostics,
                apply_fixes: extra.apply_fixes,
            })
        } else if !bins.is_empty() {
            for bin in &bins {
                if !bin.path.exists() {
                    return Err(format!(
                        "Binary target '{}' source file not found: {}",
                        bin.name,
                        bin.path.display()
                    ));
                }
                pace_driver::compile_file(pace_driver::CompileOptions {
                    file_path: &bin.path,
                    output_dir: &output_dir,
                    output_name: &bin.name,
                    run: false,
                    check_only: check,
                    release,
                    dependencies: &dependencies,
                    is_lib: false,
                    capture_output: false,
                    workspace_root: Some(&root),
                    check_target_file: None,
                    allow_missing_main: false,
                    cache_dir: None,
                    run_args: &[],
                    emit_c: extra.emit_c,
                    json_diagnostics: extra.json_diagnostics,
                    apply_fixes: extra.apply_fixes,
                })?;
            }
            Ok(())
        } else if lib_file.exists() {
            pace_driver::compile_file(pace_driver::CompileOptions {
                file_path: &lib_file,
                output_dir: &output_dir,
                output_name: &project_name,
                run: false,
                check_only: check,
                release,
                dependencies: &dependencies,
                is_lib: true,
                capture_output: false,
                workspace_root: Some(&root),
                check_target_file: None,
                allow_missing_main: false,
                cache_dir: None,
                run_args: &[],
                emit_c: extra.emit_c,
                json_diagnostics: extra.json_diagnostics,
                apply_fixes: extra.apply_fixes,
            })
        } else {
            Err("Neither [[bin]] target, src/main.pace, nor src/lib.pace found".to_string())
        }
    }
}

pub(crate) async fn resolve_package_deps_for_root(
    root: &Path,
    write_lock: bool,
    include_dev: bool,
    lock_opts: LockOptions,
) -> Result<std::collections::HashMap<String, PathBuf>, String> {
    let toml_path = root.join("pace.toml");
    let toml = pace_pkg::parse_manifest(&toml_path)?;
    resolve_package_deps_for_toml(root, &toml, write_lock, include_dev, lock_opts).await
}

pub(crate) async fn resolve_package_deps_for_toml(
    root: &Path,
    toml: &pace_pkg::PaceToml,
    write_lock: bool,
    include_dev: bool,
    lock_opts: LockOptions,
) -> Result<std::collections::HashMap<String, PathBuf>, String> {
    ensure_sdk_compatible(&toml.environment.sdk)?;

    let ws_opt = pace_pkg::workspace::find_workspace_root(root)
        .and_then(|ws_root| pace_pkg::workspace::load_workspace(&ws_root).ok());
    let ws_merged = match &ws_opt {
        Some(ws) => Some(ws.merged_manifest()?),
        None => None,
    };
    let resolve_root: &Path = match &ws_opt {
        Some(ws) => ws.root.as_path(),
        None => root,
    };
    let resolve_toml: &pace_pkg::PaceToml = ws_merged.as_ref().unwrap_or(toml);

    let mut deps = std::collections::HashMap::new();
    deps.insert(toml.package.name.clone(), root.to_path_buf());
    if let Some(ref ws) = ws_opt {
        for m in &ws.members {
            deps.insert(m.name.clone(), m.dir.clone());
        }
    }

    let require_lock = lock_opts.locked || lock_opts.frozen;
    let is_offline = lock_opts.offline || lock_opts.frozen;
    let lockfile_path = resolve_root.join("pace.lock");
    let old_lock = if lockfile_path.exists() {
        Some(pace_pkg::resolve::DependencyResolver::read_lockfile(
            &lockfile_path,
        )?)
    } else if require_lock {
        return Err(
            "pace.lock not found; cannot run with --locked/--frozen until lockfile exists"
                .to_string(),
        );
    } else {
        None
    };

    let cache = pace_pkg::cache::CacheManager::new();
    let lock = if let Some(ref existing) = old_lock
        && let Some(fast_lock) =
            pace_pkg::resolve::try_fast_path_lock(resolve_toml, resolve_root, existing, &cache)
    {
        fast_lock
    } else {
        let mut resolver = pace_pkg::resolve::DependencyResolver::new();
        resolver.set_offline(is_offline);
        if let Some(ref existing) = old_lock {
            resolver.load_lock(existing.clone());
        }
        let resolved = resolver
            .resolve_from_dir(resolve_toml, resolve_root, true)
            .await?;
        if require_lock
            && let Some(ref existing) = old_lock
            && existing != &resolved
        {
            return Err(
                "pace.lock is out of date with pace.toml; run `pace install` or `pace update` without --locked/--frozen"
                    .to_string(),
            );
        }
        if write_lock && !require_lock {
            if old_lock.as_ref() != Some(&resolved) {
                pace_pkg::commands::print_lock_changes(old_lock.as_ref(), &resolved);
            }
            resolver.write_lockfile(&lockfile_path, &resolved)?;
        }
        resolved
    };

    let download_lock = pace_pkg::resolve::PaceLock {
        version: lock.version,
        packages: lock
            .packages
            .iter()
            .filter(|(_, info)| include_dev || !info.dev)
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    };

    if let Err(e) =
        pace_pkg::commands::download_lock_packages_with_options(&cache, &download_lock, is_offline)
            .await
    {
        if is_offline {
            return Err(e);
        }
        let mut missing = Vec::new();
        for (name, info) in &download_lock.packages {
            if !info
                .source
                .as_deref()
                .is_some_and(|s| s.starts_with("local+"))
            {
                let p = cache.get_package_path(name, &info.version);
                if !p.join("pace.toml").is_file() {
                    missing.push(name.clone());
                }
            }
        }
        if !missing.is_empty() {
            return Err(format!(
                "Failed to download dependencies ({}): {}",
                missing.join(", "),
                e
            ));
        }
        eprintln!("warning: {}; using cached packages", e);
    }

    for (name, info) in &download_lock.packages {
        let mut path = cache.get_package_path(name, &info.version);
        if let Some(source) = &info.source
            && let Some(local_path) = source.strip_prefix("local+")
        {
            path = resolve_root.join(local_path);
        }
        deps.insert(name.clone(), path);
    }
    Ok(deps)
}
