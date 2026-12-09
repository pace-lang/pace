use clap::{Parser as ClapParser, Subcommand};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[derive(ClapParser)]
#[command(
    name = "pace",
    version = env!("CARGO_PKG_VERSION"),
    about = "Pace Toolchain and Package Manager"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Create a new Pace package
    New {
        /// Name of the package
        name: String,
        /// Use a library template
        #[arg(long)]
        lib: bool,
    },
    /// Initialize a Pace package in the current directory
    Init {
        /// Initialize as a library package
        #[arg(long)]
        lib: bool,
        /// Override the inferred package name
        #[arg(long)]
        name: Option<String>,
    },
    /// Build the current package (defaults to release)
    Build {
        /// Optional path to a specific .pace file to build in script mode
        file: Option<String>,
        /// Build in debug mode (unoptimized)
        #[arg(long)]
        debug: bool,
        /// Build with release optimizations enabled (default)
        #[arg(long, conflicts_with = "debug")]
        release: bool,
        /// Fail if pace.lock is missing or out of sync with pace.toml
        #[arg(long)]
        locked: bool,
        /// Do not update pace.lock and do not use network access
        #[arg(long)]
        frozen: bool,
        /// Resolve and verify from local cache without network access
        #[arg(long)]
        offline: bool,
        /// Emit generated C code without invoking the C compiler
        #[arg(long)]
        emit_c: bool,
        /// Emit diagnostics as JSON
        #[arg(long)]
        json: bool,
        /// Watch for file changes and rebuild automatically
        #[arg(long, short = 'w')]
        watch: bool,
    },
    /// Typecheck the current package
    Check {
        /// Optional path to a specific .pace file to check in script mode
        file: Option<String>,
        /// Emit diagnostics as JSON
        #[arg(long)]
        json: bool,
        /// Watch for file changes and recheck automatically
        #[arg(long, short = 'w')]
        watch: bool,
    },
    /// Build and run the current package (defaults to debug)
    Run {
        /// Optional path to a specific .pace file to run in script mode
        file: Option<String>,
        /// Run with release optimizations enabled
        #[arg(long)]
        release: bool,
        /// Fail if pace.lock is missing or out of sync with pace.toml
        #[arg(long)]
        locked: bool,
        /// Do not update pace.lock and do not use network access
        #[arg(long)]
        frozen: bool,
        /// Resolve and verify from local cache without network access
        #[arg(long)]
        offline: bool,
        /// Watch for file changes and re-run automatically
        #[arg(long, short = 'w')]
        watch: bool,
        /// Arguments passed to the executed Pace program (after `--`)
        #[arg(last = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Run test files inside `test/`
    Test {
        /// Optional path to a specific test file or filter pattern
        filter: Option<String>,
        /// Run only tests whose name contains this substring
        #[arg(long)]
        name: Option<String>,
        /// Stop immediately on the first test failure
        #[arg(long)]
        fail_fast: bool,
        /// Print stdout captured from passing tests
        #[arg(long, short)]
        verbose: bool,
        /// Compile tests with release optimizations (-O3)
        #[arg(long)]
        release: bool,
        /// Fail if pace.lock is missing or out of sync with pace.toml
        #[arg(long)]
        locked: bool,
        /// Do not update pace.lock and do not use network access
        #[arg(long)]
        frozen: bool,
        /// Resolve and verify from local cache without network access
        #[arg(long)]
        offline: bool,
        /// Watch for file changes and re-run tests automatically
        #[arg(long, short = 'w')]
        watch: bool,
    },
    /// Print the toolchain version
    Version,
    /// Upgrade the toolchain to the latest version
    Upgrade,
    /// Format Pace files or a project
    Fmt {
        /// Files or directories to format (optional, formats whole project if omitted)
        paths: Vec<String>,
        /// Print the output to stdout instead of writing to files
        #[arg(long)]
        stdout: bool,
        /// Check if files are formatted without modifying them (exits non-zero if changes needed)
        #[arg(long)]
        check: bool,
    },
    /// Start the Language Server (Internal use by editors)
    #[command(hide = true)]
    Lsp,
    /// Add a dependency to the project
    Add {
        /// Name of the package
        name: String,
        /// Optional version constraint (e.g. "^1.0.0", ">=1.0.0 <2.0.0")
        version: Option<String>,
        /// Optional local path to the dependency directory
        #[arg(long)]
        path: Option<String>,
        /// Add as a dev dependency
        #[arg(long, short)]
        dev: bool,
        /// Resolve strictly from local cache without network access
        #[arg(long)]
        offline: bool,
    },
    /// Remove one or more dependencies from the project
    Remove {
        /// Names of packages to remove
        #[arg(required = true)]
        names: Vec<String>,
    },
    /// Update dependencies
    Update {
        /// Optional package name to update individually
        package: Option<String>,
        /// Update to the absolute latest versions, modifying pace.toml
        #[arg(long)]
        latest: bool,
    },
    /// Install dependencies from pace.toml and pace.lock
    Install {
        /// Fail if pace.lock is missing or out of sync with pace.toml
        #[arg(long)]
        locked: bool,
        /// Do not update pace.lock and do not use network access
        #[arg(long)]
        frozen: bool,
        /// Install solely from local cache without network access
        #[arg(long)]
        offline: bool,
    },
    /// List outdated dependencies
    Outdated {
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
        /// Exit with non-zero status when outdated dependencies exist
        #[arg(long)]
        exit_code: bool,
    },
    /// Publish the package
    Publish {
        /// Validate, typecheck, and bundle without uploading to the registry
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
    /// Login to the registry
    Login {
        /// Authentication token
        token: String,
    },
    /// Clean the build artifacts and cache
    Clean {
        /// Also clean the global package cache
        #[arg(long)]
        cache: bool,
    },
    /// Generate static documentation from /// doc comments
    Doc {
        /// Optional .pace file (defaults to current project)
        file: Option<String>,
        /// Output JSON documentation to stdout (or --output file)
        #[arg(long)]
        json: bool,
        /// Output Markdown instead of HTML
        #[arg(long)]
        markdown: bool,
        /// Output directory (or file path for --json)
        #[arg(long, short = 'o')]
        output: Option<PathBuf>,
        /// Open generated HTML documentation in the default browser
        #[arg(long)]
        open: bool,
    },
}

fn get_project_info() -> Result<(PathBuf, String), String> {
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

fn ensure_sdk_compatible(sdk_req: &str) -> Result<(), String> {
    let req = pace_pkg::semver_req::VersionConstraint::parse(sdk_req)
        .map_err(|_| format!("Invalid SDK version requirement: {}", sdk_req))?;
    let compiler_version = pace_pkg::resolve::current_sdk_version();
    if !req.matches(&compiler_version) {
        return Err(format!(
            "The current project requires Pace SDK version {}, but you are using {}",
            sdk_req, compiler_version
        ));
    }
    Ok(())
}

#[derive(Default, Clone, Copy)]
struct LockOptions {
    locked: bool,
    frozen: bool,
    offline: bool,
}

#[derive(Default, Clone, Copy)]
struct ExtraBuildOptions {
    emit_c: bool,
    json_diagnostics: bool,
}

fn load_dotenv_files(dir: &Path) {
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

async fn watch_loop<F, Fut>(mut task: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<(), String>>,
{
    let root = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut prev = collect_watch_snapshot(&root);
    if let Err(e) = task().await {
        eprintln!("{}", e);
    }
    println!("\n[watch] Watching for changes in {} (Ctrl+C to stop)...", root.display());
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

async fn execute_build_or_run(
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
            let deps =
                resolve_package_deps_for_root(&root, !check, include_dev, lock_opts).await?;
            (Some(root), deps)
        } else {
            (None, std::collections::HashMap::new())
        };

        let mut _temp_run_guard = None;
        let output_dir = if check {
            PathBuf::from(".")
        } else if run {
            let tmp = std::env::temp_dir().join(format!("pace-run-{}", std::process::id()));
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
        let run_cache_dir = run.then(|| std::env::temp_dir().join("pace-run-cache"));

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
        })
    } else {
        let (root, project_name) = get_project_info()?;
        let manifest_path = root.join("pace.toml");
        let toml = pace_pkg::parse_manifest(&manifest_path)?;

        // Check never rewrites pace.lock; build/run skip dev-dependencies from production compilation.
        let dependencies =
            resolve_package_deps_for_toml(&root, &toml, !check, check, lock_opts).await?;

        let main_file = root.join("src/main.pace");
        let lib_file = root.join("src/lib.pace");
        let is_lib = !main_file.exists() && lib_file.exists();
        if run && is_lib {
            return Err(
                "Cannot run a library package (no src/main.pace found; use `pace build` or `pace test`)."
                    .to_string(),
            );
        }

        let target_file = if main_file.exists() {
            main_file
        } else if lib_file.exists() {
            lib_file
        } else {
            return Err("Neither src/main.pace nor src/lib.pace found".to_string());
        };

        let mut _temp_run_guard = None;
        let output_dir = if run {
            let tmp = std::env::temp_dir().join(format!("pace-run-{}", std::process::id()));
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
        let run_cache_dir = run.then(|| std::env::temp_dir().join("pace-run-cache"));
        pace_driver::compile_file(pace_driver::CompileOptions {
            file_path: &target_file,
            output_dir: &output_dir,
            output_name: &project_name,
            run,
            check_only: check,
            release,
            dependencies: &dependencies,
            is_lib,
            capture_output: false,
            workspace_root: Some(&root),
            check_target_file: None,
            allow_missing_main: false,
            cache_dir: run_cache_dir.as_deref(),
            run_args,
            emit_c: extra.emit_c,
            json_diagnostics: extra.json_diagnostics,
        })
    }
}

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
                pace_driver::format_source(&source, path).map(|formatted| source != formatted)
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
                format_dir_recursively(&path, write, check, needs_fmt, errors);
            } else if path.extension().is_some_and(|ext| ext == "pace") {
                format_single_file(&path, write, check, needs_fmt, errors);
            }
        }
    }
}

fn execute_fmt(paths: Vec<String>, stdout: bool, check: bool) -> Result<(), String> {
    if stdout && check {
        return Err("Cannot use --stdout and --check together".to_string());
    }
    let mut needs_fmt = Vec::new();
    let mut errors = Vec::new();

    if paths.is_empty() {
        let (root, _) = get_project_info()?;
        let src_dir = root.join("src");
        let test_dir = root.join("test");
        if !src_dir.exists() && !test_dir.exists() {
            return Err("No src/ or test/ directory found to format".to_string());
        }
        if src_dir.exists() {
            format_dir_recursively(&src_dir, !stdout, check, &mut needs_fmt, &mut errors);
        }
        if test_dir.exists() {
            format_dir_recursively(&test_dir, !stdout, check, &mut needs_fmt, &mut errors);
        }
    } else {
        for p in &paths {
            let path = Path::new(p);
            if !path.exists() {
                errors.push(format!("Path not found: {}", path.display()));
            } else if path.is_dir() {
                format_dir_recursively(path, !stdout, check, &mut needs_fmt, &mut errors);
            } else {
                format_single_file(path, !stdout, check, &mut needs_fmt, &mut errors);
            }
        }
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

async fn resolve_package_deps_for_root(
    root: &Path,
    write_lock: bool,
    include_dev: bool,
    lock_opts: LockOptions,
) -> Result<std::collections::HashMap<String, PathBuf>, String> {
    let toml_path = root.join("pace.toml");
    let toml = pace_pkg::parse_manifest(&toml_path)?;
    resolve_package_deps_for_toml(root, &toml, write_lock, include_dev, lock_opts).await
}

async fn resolve_package_deps_for_toml(
    root: &Path,
    toml: &pace_pkg::PaceToml,
    write_lock: bool,
    include_dev: bool,
    lock_opts: LockOptions,
) -> Result<std::collections::HashMap<String, PathBuf>, String> {
    ensure_sdk_compatible(&toml.environment.sdk)?;

    let mut deps = std::collections::HashMap::new();
    deps.insert(toml.package.name.clone(), root.to_path_buf());

    let require_lock = lock_opts.locked || lock_opts.frozen;
    let is_offline = lock_opts.offline || lock_opts.frozen;
    let lockfile_path = root.join("pace.lock");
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
            pace_pkg::resolve::try_fast_path_lock(toml, root, existing, &cache)
    {
        fast_lock
    } else {
        let mut resolver = pace_pkg::resolve::DependencyResolver::new();
        resolver.set_offline(is_offline);
        if let Some(ref existing) = old_lock {
            resolver.load_lock(existing.clone());
        }
        let resolved = resolver.resolve_from_dir(toml, root, true).await?;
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
            path = root.join(local_path);
        }
        deps.insert(name.clone(), path);
    }
    Ok(deps)
}

fn is_negative_test_path(path: &Path) -> bool {
    path.components().any(|c| c.as_os_str() == "negative")
}

fn should_descend_test_scan(entry: &walkdir::DirEntry) -> bool {
    if entry.depth() == 0 || !entry.file_type().is_dir() {
        return true;
    }
    let Some(name) = entry.file_name().to_str() else {
        return true;
    };
    if name.starts_with('.') {
        return false;
    }
    !matches!(
        name,
        "target" | "build" | "node_modules" | "runtime_target" | "dist" | "out"
    )
}

fn discover_test_files(current_dir: &Path, filter: Option<&str>) -> Vec<PathBuf> {
    let mut test_files = Vec::new();

    if let Some(f) = filter {
        let candidate = PathBuf::from(f);
        let direct = if candidate.is_absolute() {
            candidate
        } else {
            current_dir.join(candidate)
        };
        if is_negative_test_path(&direct) {
            return test_files;
        }
        if direct.is_file() {
            test_files.push(direct);
            return test_files;
        }
        if direct.is_dir() {
            for entry in walkdir::WalkDir::new(&direct)
                .into_iter()
                .filter_entry(should_descend_test_scan)
                .filter_map(|e| e.ok())
            {
                let path = entry.path();
                if pace_driver::is_test_entry_file(path) && !is_negative_test_path(path) {
                    test_files.push(path.to_path_buf());
                }
            }
            test_files.sort();
            test_files.dedup();
            return test_files;
        }
    }

    let search_roots = if let Some(manifest_path) = pace_pkg::find_manifest(current_dir)
        && let Some(root) = manifest_path.parent()
    {
        vec![root.join("test")]
    } else {
        vec![current_dir.to_path_buf()]
    };

    for dir in search_roots {
        if !dir.is_dir() {
            continue;
        }
        for entry in walkdir::WalkDir::new(&dir)
            .into_iter()
            .filter_entry(should_descend_test_scan)
            .filter_map(|e| e.ok())
        {
            let path = entry.path();
            if pace_driver::is_test_entry_file(path) {
                if let Some(f) = filter {
                    if path.to_string_lossy().contains(f) {
                        test_files.push(path.to_path_buf());
                    }
                } else {
                    test_files.push(path.to_path_buf());
                }
            }
        }
    }

    test_files.sort();
    test_files.dedup();
    test_files
}

async fn execute_test(
    filter: Option<String>,
    name_filter: Option<String>,
    fail_fast: bool,
    verbose: bool,
    release: bool,
    lock_opts: LockOptions,
) -> Result<(), String> {
    let current_dir = env::current_dir().map_err(|_| "Failed to get current directory")?;
    let dotenv_root = pace_pkg::find_manifest(&current_dir)
        .and_then(|p| p.parent().map(|r| r.to_path_buf()))
        .unwrap_or_else(|| current_dir.clone());
    load_dotenv_files(&dotenv_root);
    if let Some(f) = &filter {
        let candidate = PathBuf::from(f);
        let direct = if candidate.is_absolute() {
            candidate
        } else {
            current_dir.join(candidate)
        };
        if is_negative_test_path(&direct) {
            return Err(format!(
                "Cannot run negative compiler tests via `pace test`: {}",
                f
            ));
        }
    }
    let test_files = discover_test_files(&current_dir, filter.as_deref());

    if test_files.is_empty() {
        if let Some(f) = &filter {
            return Err(format!("No test files matched filter '{}'.", f));
        }
        return Err("No test files (*.pace) found in test/.".to_string());
    }

    println!("\x1b[1mpace test\x1b[0m v{}", env!("CARGO_PKG_VERSION"));
    println!("Running {} test file(s)...\n", test_files.len());

    let mut passed = 0;
    let mut failed = 0;
    let suite_start = std::time::Instant::now();

    let output_dir = std::env::temp_dir().join(format!("pace-test-{}", std::process::id()));
    let _ = fs::create_dir_all(&output_dir);
    let _guard = std::mem::DropGuard::new(output_dir.clone(), |dir| {
        let _ = fs::remove_dir_all(&dir);
    });
    let test_cache_dir = std::env::temp_dir().join("pace-test-cache");

    let mut package_deps_cache: std::collections::HashMap<
        PathBuf,
        std::collections::HashMap<String, PathBuf>,
    > = std::collections::HashMap::new();

    for test_file in &test_files {
        let test_dir = test_file.parent().unwrap_or(&current_dir);
        if let Some(manifest_path) = pace_pkg::find_manifest(test_dir)
            && let Some(manifest_root) = manifest_path.parent()
            && !package_deps_cache.contains_key(manifest_root) {
                let d =
                    resolve_package_deps_for_root(manifest_root, true, true, lock_opts).await?;
                package_deps_cache.insert(manifest_root.to_path_buf(), d);
            }
    }

    let concurrency = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let semaphore = std::sync::Arc::new(tokio::sync::Semaphore::new(concurrency));
    let aborted = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut handles = Vec::with_capacity(test_files.len());

    for (idx, test_file) in test_files.iter().enumerate() {
        let rel_path = test_file
            .strip_prefix(&current_dir)
            .unwrap_or(test_file)
            .to_path_buf();
        let test_name = test_file
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let test_dir = test_file.parent().unwrap_or(&current_dir);
        let test_root = pace_pkg::find_manifest(test_dir)
            .and_then(|p| p.parent().map(|r| r.to_path_buf()));
        let deps = test_root
            .as_ref()
            .and_then(|root| package_deps_cache.get(root).cloned())
            .unwrap_or_default();
        let test_out_dir = output_dir.join(format!("test_{}", idx));
        let test_cache = test_cache_dir.clone();
        let test_file = test_file.clone();
        let sem = semaphore.clone();
        let aborted_flag = aborted.clone();
        let test_run_args: Vec<String> = match &name_filter {
            Some(pat) => vec!["--pace-test-name".to_string(), pat.clone()],
            None => Vec::new(),
        };

        handles.push(tokio::spawn(async move {
            let Ok(_permit) = sem.acquire_owned().await else {
                return (
                    rel_path,
                    Some((
                        Err("Test runner semaphore closed".to_string()),
                        std::time::Duration::ZERO,
                    )),
                );
            };
            if fail_fast && aborted_flag.load(std::sync::atomic::Ordering::Relaxed) {
                return (rel_path, None);
            }
            let _ = fs::create_dir_all(&test_out_dir);
            let start = std::time::Instant::now();
            let res = tokio::task::spawn_blocking(move || {
                pace_driver::compile_and_capture(pace_driver::CompileOptions {
                    file_path: &test_file,
                    output_dir: &test_out_dir,
                    output_name: &test_name,
                    run: true,
                    check_only: false,
                    release,
                    dependencies: &deps,
                    is_lib: false,
                    capture_output: true,
                    workspace_root: test_root.as_deref(),
                    check_target_file: None,
                    allow_missing_main: false,
                    cache_dir: Some(&test_cache),
                    run_args: &test_run_args,
                    emit_c: false,
                    json_diagnostics: false,
                })
            })
            .await
            .unwrap_or_else(|e| Err(format!("Task panicked: {}", e)));

            let duration = start.elapsed();
            if res.is_err() && fail_fast {
                aborted_flag.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            (rel_path, Some((res, duration)))
        }));
    }

    for handle in handles {
        let (rel_path, outcome) = handle
            .await
            .map_err(|e| format!("Test runner join error: {}", e))?;
        let Some((res, duration)) = outcome else {
            continue;
        };
        let duration_str = format!("{:.1}ms", duration.as_secs_f64() * 1000.0);

        match res {
            Ok(stdout) => {
                println!(
                    "  \x1b[32m✓\x1b[0m {} \x1b[2m({})\x1b[0m",
                    rel_path.display(),
                    duration_str
                );
                if verbose && !stdout.trim().is_empty() {
                    for line in stdout.lines() {
                        println!("    \x1b[2m{}\x1b[0m", line);
                    }
                }
                passed += 1;
            }
            Err(e) => {
                println!(
                    "  \x1b[31m✗\x1b[0m {} \x1b[2m({})\x1b[0m",
                    rel_path.display(),
                    duration_str
                );
                eprintln!(
                    "    \x1b[31mError:\x1b[0m {}",
                    e.lines().collect::<Vec<_>>().join("\n    ")
                );
                failed += 1;
            }
        }
    }

    let total_duration = suite_start.elapsed();
    println!();
    if failed == 0 {
        println!(
            "\x1b[32m\x1b[1m{} passed\x1b[0m ({:.1}ms)",
            passed,
            total_duration.as_secs_f64() * 1000.0
        );
        Ok(())
    } else {
        println!(
            "\x1b[31m\x1b[1m{} failed\x1b[0m, \x1b[32m{} passed\x1b[0m ({:.1}ms)",
            failed,
            passed,
            total_duration.as_secs_f64() * 1000.0
        );
        Err(format!("{} test(s) failed", failed))
    }
}

fn execute_upgrade() -> Result<(), String> {
    println!("Upgrading Pace toolchain from GitHub...");
    #[cfg(windows)]
    let status = {
        let ps_cmd =
            "irm https://raw.githubusercontent.com/pace-lang/pace/main/installer/install.ps1 | iex";
        Command::new("powershell")
            .args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                ps_cmd,
            ])
            .status()
            .or_else(|_| {
                Command::new("pwsh")
                    .args(["-NoProfile", "-Command", ps_cmd])
                    .status()
            })
            .map_err(|e| format!("Failed to invoke PowerShell for upgrade: {}", e))?
    };
    #[cfg(not(windows))]
    let status = Command::new("sh")
        .arg("-c")
        .arg("curl -fsSL https://raw.githubusercontent.com/pace-lang/pace/main/installer/install.sh | sh")
        .status()
        .map_err(|e| format!("Failed to invoke sh for upgrade: {}", e))?;

    if status.success() {
        println!("Upgrade complete!");
        Ok(())
    } else {
        Err("Upgrade failed.".to_string())
    }
}

fn fatal_exit(err: impl std::fmt::Display) -> ! {
    eprintln!("{}", err);
    std::process::exit(1);
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();

    match cli.command {
        Commands::Lsp => {
            pace_lsp::start_server().await;
        }
        Commands::New { name, lib } => {
            if let Err(e) = pace_pkg::scaffold_project(&name, lib) {
                fatal_exit(format!("Error: {}", e));
            }
        }
        Commands::Init { lib, name } => {
            let current_dir = env::current_dir().unwrap_or_else(|e| fatal_exit(format!("Error: {}", e)));
            match pace_pkg::init_project(&current_dir, name.as_deref(), lib) {
                Ok(pkg) => println!("Initialized Pace package '{}' in {}", pkg, current_dir.display()),
                Err(e) => fatal_exit(format!("Error: {}", e)),
            }
        }
        Commands::Build {
            file,
            debug,
            release: _,
            locked,
            frozen,
            offline,
            emit_c,
            json,
            watch,
        } => {
            let lock_opts = LockOptions {
                locked,
                frozen,
                offline,
            };
            let extra = ExtraBuildOptions {
                emit_c,
                json_diagnostics: json,
            };
            if watch {
                watch_loop(|| execute_build_or_run(file.clone(), false, false, !debug, &[], lock_opts, extra)).await;
            } else if let Err(e) =
                execute_build_or_run(file, false, false, !debug, &[], lock_opts, extra).await
            {
                if let Some(code) = pace_driver::parse_child_exit_code(&e) {
                    std::process::exit(code);
                }
                fatal_exit(e);
            }
        }
        Commands::Check { file, json, watch } => {
            let extra = ExtraBuildOptions {
                emit_c: false,
                json_diagnostics: json,
            };
            if watch {
                watch_loop(|| execute_build_or_run(file.clone(), false, true, false, &[], LockOptions::default(), extra)).await;
            } else if let Err(e) =
                execute_build_or_run(file, false, true, false, &[], LockOptions::default(), extra).await
            {
                if let Some(code) = pace_driver::parse_child_exit_code(&e) {
                    std::process::exit(code);
                }
                fatal_exit(e);
            }
        }
        Commands::Run {
            file,
            release,
            locked,
            frozen,
            offline,
            watch,
            args,
        } => {
            let lock_opts = LockOptions {
                locked,
                frozen,
                offline,
            };
            if watch {
                watch_loop(|| execute_build_or_run(file.clone(), true, false, release, &args, lock_opts, ExtraBuildOptions::default())).await;
            } else if let Err(e) = execute_build_or_run(
                file,
                true,
                false,
                release,
                &args,
                lock_opts,
                ExtraBuildOptions::default(),
            )
            .await
            {
                if let Some(code) = pace_driver::parse_child_exit_code(&e) {
                    std::process::exit(code);
                }
                fatal_exit(e);
            }
        }
        Commands::Test {
            filter,
            name,
            fail_fast,
            verbose,
            release,
            locked,
            frozen,
            offline,
            watch,
        } => {
            let lock_opts = LockOptions {
                locked,
                frozen,
                offline,
            };
            if watch {
                watch_loop(|| execute_test(filter.clone(), name.clone(), fail_fast, verbose, release, lock_opts)).await;
            } else if let Err(e) = execute_test(
                filter,
                name,
                fail_fast,
                verbose,
                release,
                lock_opts,
            )
            .await
            {
                if let Some(code) = pace_driver::parse_child_exit_code(&e) {
                    std::process::exit(code);
                }
                fatal_exit(e);
            }
        }
        Commands::Version => {
            println!("pace version {}", env!("CARGO_PKG_VERSION"));
        }
        Commands::Upgrade => {
            if let Err(e) = execute_upgrade() {
                fatal_exit(e);
            }
        }
        Commands::Fmt {
            paths,
            stdout,
            check,
        } => {
            if let Err(e) = execute_fmt(paths, stdout, check) {
                fatal_exit(e);
            }
        }
        Commands::Add {
            name,
            version,
            path,
            dev,
            offline,
        } => {
            if let Err(e) = pace_pkg::commands::add_dependency_with_options(
                &name,
                version.as_deref(),
                path.as_deref(),
                dev,
                offline,
            )
            .await
            {
                fatal_exit(format!("Error: {}", e));
            }
        }
        Commands::Install {
            locked,
            frozen,
            offline,
        } => {
            if let Err(e) = pace_pkg::commands::install_dependencies(locked, frozen, offline).await {
                fatal_exit(format!("Error: {}", e));
            }
        }
        Commands::Update { package, latest } => {
            if let Err(e) =
                pace_pkg::commands::update_dependencies_with_options(package.as_deref(), latest)
                    .await
            {
                fatal_exit(format!("Error: {}", e));
            }
        }
        Commands::Outdated { json, exit_code } => {
            if let Err(e) = pace_pkg::commands::list_outdated_with_options(json, exit_code).await {
                fatal_exit(format!("Error: {}", e));
            }
        }
        Commands::Publish { dry_run } => {
            println!("Verifying package build and tests before publishing...");
            if let Err(e) =
                execute_build_or_run(None, false, false, true, &[], LockOptions::default(), ExtraBuildOptions::default()).await
            {
                fatal_exit(format!("Pre-publish build verification failed: {}", e));
            }
            if let Ok((root, _)) = get_project_info() {
                let test_dir = root.join("test");
                if test_dir.is_dir()
                    && let Err(e) = execute_test(
                        Some(test_dir.to_string_lossy().to_string()),
                        None,
                        true,
                        false,
                        false,
                        LockOptions::default(),
                    )
                    .await
                {
                    fatal_exit(format!("Pre-publish test verification failed: {}", e));
                }
            }
            if let Err(e) = pace_pkg::commands::publish_with_options(dry_run).await {
                fatal_exit(format!("Error: {}", e));
            }
        }
        Commands::Login { token } => {
            if let Err(e) = pace_pkg::commands::login(&token) {
                fatal_exit(format!("Error: {}", e));
            }
        }
        Commands::Remove { names } => {
            if let Err(e) = pace_pkg::commands::remove_dependencies(&names).await {
                fatal_exit(format!("Error: {}", e));
            }
        }
        Commands::Clean { cache } => {
            if let Err(e) = pace_pkg::commands::clean(cache) {
                fatal_exit(format!("Error: {}", e));
            }
        }
        Commands::Doc {
            file,
            json,
            markdown,
            output,
            open,
        } => {
            if let Err(e) = execute_doc(file, json, markdown, output, open).await {
                fatal_exit(e);
            }
        }
    }
}

async fn execute_doc(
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
            let d = resolve_package_deps_for_root(&root, false, false, LockOptions::default()).await?;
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
            resolve_package_deps_for_toml(&root, &toml, false, false, LockOptions::default()).await?;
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

    let pkg = pace_driver::doc::generate_docs(
        &entry_file,
        &pkg_name,
        &deps,
        ws_root.as_deref(),
    )?;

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
            let _ = std::process::Command::new("xdg-open").arg(&html_path).spawn();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sdk_compatibility_ranges() {
        assert!(ensure_sdk_compatible(">=0.1.0").is_ok());
        assert!(ensure_sdk_compatible(">=0.5.0 <1.0.0").is_ok());
        assert!(ensure_sdk_compatible("^0.6.0 || ^0.7.0").is_ok());
        assert!(ensure_sdk_compatible("any").is_ok());
        assert!(ensure_sdk_compatible(">=99.0.0").is_err());
        assert!(ensure_sdk_compatible("1.0.0").is_err());
        assert!(ensure_sdk_compatible("bad-constraint").is_err());
    }

    #[tokio::test]
    async fn test_dev_dependencies_excluded_from_build_and_check_keeps_lock_readonly() {
        let base = std::env::temp_dir().join(format!("pace_cli_deps_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let app_dir = base.join("app");
        let runtime_lib = base.join("runtime_lib");
        let dev_lib = base.join("dev_lib");
        fs::create_dir_all(&app_dir).unwrap();
        fs::create_dir_all(&runtime_lib).unwrap();
        fs::create_dir_all(&dev_lib).unwrap();

        fs::write(
            runtime_lib.join("pace.toml"),
            "[package]\nname = \"runtime_lib\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.6.0\"\n",
        )
        .unwrap();
        fs::write(
            dev_lib.join("pace.toml"),
            "[package]\nname = \"dev_lib\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.6.0\"\n",
        )
        .unwrap();
        fs::write(
            app_dir.join("pace.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.6.0 <1.0.0\"\n\n[dependencies]\nruntime_lib = { path = \"../runtime_lib\" }\n\n[dev-dependencies]\ndev_lib = { path = \"../dev_lib\" }\n",
        )
        .unwrap();

        // Check mode (`write_lock = false`, `include_dev = true`) must not write pace.lock
        let check_deps = resolve_package_deps_for_root(&app_dir, false, true, LockOptions::default())
            .await
            .unwrap();
        assert!(!app_dir.join("pace.lock").exists());
        assert!(check_deps.contains_key("runtime_lib"));
        assert!(check_deps.contains_key("dev_lib"));

        // `--locked` fails when pace.lock does not exist yet
        assert!(
            resolve_package_deps_for_root(
                &app_dir,
                true,
                false,
                LockOptions {
                    locked: true,
                    frozen: false,
                    offline: false,
                },
            )
            .await
            .is_err()
        );

        // Build mode (`write_lock = true`, `include_dev = false`) omits dev_lib
        let build_deps = resolve_package_deps_for_root(&app_dir, true, false, LockOptions::default())
            .await
            .unwrap();
        assert!(app_dir.join("pace.lock").exists());
        assert!(build_deps.contains_key("runtime_lib"));
        assert!(!build_deps.contains_key("dev_lib"));

        // `--frozen` succeeds once pace.lock is up to date
        let frozen_deps = resolve_package_deps_for_root(
            &app_dir,
            true,
            false,
            LockOptions {
                locked: false,
                frozen: true,
                offline: false,
            },
        )
        .await
        .unwrap();
        assert!(frozen_deps.contains_key("runtime_lib"));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_discover_test_files_conventions() {
        let base = std::env::temp_dir().join(format!("pace_discover_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);

        fs::create_dir_all(base.join("test/nested")).unwrap();
        fs::create_dir_all(base.join("test/negative")).unwrap();
        fs::create_dir_all(base.join("examples/demo/test")).unwrap();
        fs::create_dir_all(base.join("examples/demo/src")).unwrap();
        fs::create_dir_all(base.join("benchmarks/loops")).unwrap();
        fs::create_dir_all(base.join("target/test")).unwrap();

        let root_suite = base.join("test/nested/suite.pace");
        let example_suite = base.join("examples/demo/test/lib.pace");
        let helper = base.join("test/nested/helper.pace");
        let neg = base.join("test/negative/err.pace");
        let bench = base.join("benchmarks/loops/bench.pace");
        let example_src = base.join("examples/demo/src/main.pace");
        let ignored_target = base.join("target/test/ignored.pace");

        fs::write(&root_suite, "fn main() {}\n").unwrap();
        fs::write(&example_suite, "fn main() {}\n").unwrap();
        fs::write(&helper, "fn helperFn() {}\n").unwrap();
        fs::write(&neg, "fn main() {}\n").unwrap();
        fs::write(&bench, "fn main() {}\n").unwrap();
        fs::write(&example_src, "fn main() {}\n").unwrap();
        fs::write(&ignored_target, "fn main() {}\n").unwrap();

        let all = discover_test_files(&base, None);
        assert_eq!(all, vec![example_suite.clone(), root_suite.clone()]);

        let filtered = discover_test_files(&base, Some("nested"));
        assert_eq!(filtered, vec![root_suite.clone()]);

        let by_dir = discover_test_files(&base, Some("examples/demo"));
        assert_eq!(by_dir, vec![example_suite]);

        let direct = discover_test_files(&base, Some("benchmarks/loops/bench.pace"));
        assert_eq!(direct, vec![bench]);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_cli_run_args_forwarding_parsing() {
        let cli1 = Cli::try_parse_from(["pace", "run", "--", "-v", "--name", "pace"]).unwrap();
        match cli1.command {
            Commands::Run {
                file,
                release,
                args,
                ..
            } => {
                assert_eq!(file, None);
                assert!(!release);
                assert_eq!(args, vec!["-v", "--name", "pace"]);
            }
            _ => panic!("expected Run"),
        }

        let cli2 =
            Cli::try_parse_from(["pace", "run", "script.pace", "--release", "--", "a1", "--flag"])
                .unwrap();
        match cli2.command {
            Commands::Run {
                file,
                release,
                args,
                ..
            } => {
                assert_eq!(file.as_deref(), Some("script.pace"));
                assert!(release);
                assert_eq!(args, vec!["a1", "--flag"]);
            }
            _ => panic!("expected Run"),
        }
    }

    #[test]
    fn test_cli_e2e_check_run_test_and_publish_dry_run() {
        let bin_name = if cfg!(windows) { "pace.exe" } else { "pace" };
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../Cargo.toml");
        let bin = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../target/debug")
            .join(bin_name);
        if !bin.exists() {
            let status = std::process::Command::new("cargo")
                .args(["build", "--manifest-path"])
                .arg(&manifest)
                .args(["--bin", "pace"])
                .status()
                .unwrap();
            assert!(status.success(), "cargo build --bin pace failed");
        }
        let base = std::env::temp_dir().join(format!(
            "pace_cli_e2e_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("src")).unwrap();
        fs::create_dir_all(base.join("test")).unwrap();
        fs::write(
            base.join("pace.toml"),
            "[package]\nname = \"e2e_demo\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.6.0\"\n",
        )
        .unwrap();
        fs::write(base.join("pace.lock"), "[packages]\n").unwrap();
        fs::write(
            base.join("CHANGELOG.md"),
            "# Changelog\n\n## [0.1.0]\n- Initial release\n",
        )
        .unwrap();
        fs::write(base.join("README.md"), "# e2e_demo\n").unwrap();
        fs::write(base.join("LICENSE"), "MIT\n").unwrap();
        fs::write(
            base.join("src/main.pace"),
            "fn main() {\n    println(\"e2e-ok\")\n}\n",
        )
        .unwrap();
        fs::write(
            base.join("test/basic_test.pace"),
            "fn main() {\n    test(\"basic\", () => {\n        assertEq(1 + 1, 2)\n    })\n    finishTests()\n}\n",
        )
        .unwrap();

        let check_out = std::process::Command::new(&bin)
            .arg("check")
            .current_dir(&base)
            .output()
            .unwrap();
        assert!(
            check_out.status.success(),
            "pace check failed: {}",
            String::from_utf8_lossy(&check_out.stderr)
        );

        let run_out = std::process::Command::new(&bin)
            .arg("run")
            .current_dir(&base)
            .output()
            .unwrap();
        assert!(
            run_out.status.success(),
            "pace run failed: {}",
            String::from_utf8_lossy(&run_out.stderr)
        );
        assert!(String::from_utf8_lossy(&run_out.stdout).contains("e2e-ok"));

        let test_out = std::process::Command::new(&bin)
            .arg("test")
            .current_dir(&base)
            .output()
            .unwrap();
        assert!(
            test_out.status.success(),
            "pace test failed: {}",
            String::from_utf8_lossy(&test_out.stderr)
        );

        let pub_out = std::process::Command::new(&bin)
            .args(["publish", "--dry-run"])
            .current_dir(&base)
            .output()
            .unwrap();
        assert!(
            pub_out.status.success(),
            "pace publish --dry-run failed: {}",
            String::from_utf8_lossy(&pub_out.stderr)
        );

        let _ = fs::remove_dir_all(&base);
    }
}
