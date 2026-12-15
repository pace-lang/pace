mod commands;

use clap::{Parser as ClapParser, Subcommand};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use commands::bindgen::execute_bindgen;
use commands::doc::execute_doc;
use commands::fmt::execute_fmt;
use commands::upgrade::execute_upgrade;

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
        /// Typecheck and run ```pace code blocks from /// doc comments
        #[arg(long)]
        doc: bool,
        /// Recursively discover and run tests across all subdirectories (dev mode)
        #[arg(long)]
        all: bool,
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
    /// Add one or more dependencies to the project
    Add {
        /// Package specifiers (e.g. "http_client", "http_client@^0.1.0", or "http_client ^0.1.0")
        #[arg(required = true)]
        packages: Vec<String>,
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
        /// Preview updates without writing pace.lock or pace.toml
        #[arg(long, short = 'n')]
        dry_run: bool,
        /// Update lockfile using only the local cache without network access
        #[arg(long)]
        offline: bool,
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
        /// Skip dev-dependencies (useful for production/CI builds)
        #[arg(long, alias = "production")]
        no_dev: bool,
    },
    /// List outdated dependencies
    Outdated {
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
        /// Exit with non-zero status when outdated dependencies exist
        #[arg(long)]
        exit_code: bool,
        /// Show only direct dependencies declared in pace.toml
        #[arg(long)]
        direct: bool,
    },
    /// Publish the package
    Publish {
        /// Validate, typecheck, and bundle without uploading to the registry
        #[arg(long, short = 'n')]
        dry_run: bool,
        /// Allow publishing when the git working tree has uncommitted changes
        #[arg(long)]
        allow_dirty: bool,
        /// Skip interactive confirmation prompt
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Login to the registry
    Login {
        /// Authentication token (omit to enter interactively)
        token: Option<String>,
        /// Read authentication token from stdin
        #[arg(long)]
        with_stdin: bool,
    },
    /// Log out and remove saved registry credentials
    Logout,
    /// Show the currently authenticated registry user
    Whoami,
    /// Search packages on the Pace Registry
    Search {
        /// Search query (package name, description, or keyword)
        query: String,
        /// Maximum number of results to show
        #[arg(long, default_value_t = 20)]
        limit: usize,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Show detailed metadata for a registry package
    Info {
        /// Package name or <name>@<version>
        package: String,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Yank or unyank a published package version
    Yank {
        /// Package and version (e.g. my_pkg@0.1.0)
        package: String,
        /// Undo a yank (re-enable the version)
        #[arg(long)]
        undo: bool,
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
    /// Generate Pace FFI bindings from a C header file
    Bindgen {
        /// Path to the C header file (.h)
        header: String,
        /// Output .pace file (defaults to stdout)
        #[arg(long, short = 'o')]
        output: Option<String>,
        /// Library spec for @link(...) (e.g. "pkg-config:sqlite3" or "m")
        #[arg(long)]
        link: Option<String>,
        /// Only generate declarations whose name starts with this prefix
        #[arg(long)]
        prefix: Option<String>,
        /// Override the @header("...") include name
        #[arg(long)]
        header_name: Option<String>,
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
        && let Some(fast_lock) = pace_pkg::resolve::try_fast_path_lock(toml, root, existing, &cache)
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

fn discover_test_files(current_dir: &Path, filter: Option<&str>, all: bool) -> Vec<PathBuf> {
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

    let search_roots = if all {
        vec![current_dir.to_path_buf()]
    } else if let Some(manifest_path) = pace_pkg::find_manifest(current_dir)
        && let Some(root) = manifest_path.parent()
    {
        vec![root.join("test")]
    } else {
        vec![current_dir.join("test")]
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

async fn execute_doc_tests(
    filter: Option<String>,
    fail_fast: bool,
    verbose: bool,
    release: bool,
    lock_opts: LockOptions,
) -> Result<(), String> {
    let cwd = env::current_dir().map_err(|_| "Failed to get current directory")?;
    let (entry_file, pkg_name, mut deps, ws_root) = if let Some(f) = &filter {
        let p = PathBuf::from(f);
        let abs_p = if p.is_absolute() { p } else { cwd.join(p) };
        let name = abs_p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("module")
            .to_string();
        let (ws_root, d) = if let Some(manifest_path) = pace_pkg::find_manifest(&abs_p)
            && let Some(root) = manifest_path.parent()
        {
            let root = root.to_path_buf();
            let deps = resolve_package_deps_for_root(&root, true, true, lock_opts).await?;
            (Some(root), deps)
        } else {
            (None, std::collections::HashMap::new())
        };
        (abs_p, name, d, ws_root)
    } else {
        let (root, project_name) = get_project_info()?;
        let manifest_path = root.join("pace.toml");
        let toml = pace_pkg::parse_manifest(&manifest_path)?;
        let d = resolve_package_deps_for_toml(&root, &toml, true, true, lock_opts).await?;
        let lib_file = root.join("src/lib.pace");
        let main_file = root.join("src/main.pace");
        let entry = if lib_file.exists() {
            lib_file
        } else if main_file.exists() {
            main_file
        } else {
            return Err("Neither src/lib.pace nor src/main.pace found".to_string());
        };
        (entry, project_name, d, Some(root))
    };

    if let Some(root) = &ws_root {
        let lib_file = root.join("src/lib.pace");
        if lib_file.exists() {
            deps.entry(pkg_name.clone()).or_insert(lib_file);
        }
    }

    let pkg = pace_driver::doc::generate_docs(&entry_file, &pkg_name, &deps, ws_root.as_deref())?;
    let examples = pace_driver::doc::extract_doc_examples(&pkg);
    if examples.is_empty() {
        println!("No doc examples found.");
        return Ok(());
    }

    println!(
        "\x1b[1mpace test --doc\x1b[0m v{}",
        env!("CARGO_PKG_VERSION")
    );
    println!("Running {} doc example(s)...\n", examples.len());

    let tmp_root =
        pace_driver::cache::pace_temp_dir(&format!("pace-doctest-{}", std::process::id()));
    let _ = fs::create_dir_all(&tmp_root);
    let mut passed = 0usize;
    let mut failed = 0usize;

    for (idx, ex) in examples.iter().enumerate() {
        let ex_file = tmp_root.join(format!("doctest_{}.pace", idx));
        let ex_out = tmp_root.join(format!("out_{}", idx));
        let _ = fs::create_dir_all(&ex_out);
        if let Err(e) = fs::write(&ex_file, &ex.code) {
            failed += 1;
            eprintln!(
                "  \x1b[31m✗\x1b[0m {} ({}:{}): {}",
                ex.item_name, ex.file, ex.line, e
            );
            if fail_fast {
                break;
            }
            continue;
        }
        let start = std::time::Instant::now();
        let res = pace_driver::compile_and_capture(pace_driver::CompileOptions {
            file_path: &ex_file,
            output_dir: &ex_out,
            output_name: &format!("doctest_{}", idx),
            run: true,
            check_only: false,
            release,
            dependencies: &deps,
            is_lib: false,
            capture_output: true,
            workspace_root: ws_root.as_deref(),
            check_target_file: None,
            allow_missing_main: false,
            cache_dir: None,
            run_args: &[],
            emit_c: false,
            json_diagnostics: false,
        });
        let elapsed = start.elapsed();
        match res {
            Ok(out) => {
                passed += 1;
                println!(
                    "  \x1b[32m✓\x1b[0m {} ({}:{}) ({:.1}ms)",
                    ex.item_name,
                    ex.file,
                    ex.line,
                    elapsed.as_secs_f64() * 1000.0
                );
                if verbose && !out.trim().is_empty() {
                    println!("{}", out.trim_end());
                }
            }
            Err(e) => {
                failed += 1;
                println!(
                    "  \x1b[31m✗\x1b[0m {} ({}:{}) ({:.1}ms)\n    {}",
                    ex.item_name,
                    ex.file,
                    ex.line,
                    elapsed.as_secs_f64() * 1000.0,
                    e.replace('\n', "\n    ")
                );
                if fail_fast {
                    break;
                }
            }
        }
    }

    let _ = fs::remove_dir_all(&tmp_root);
    println!();
    if failed > 0 {
        println!("\x1b[31m{} failed\x1b[0m, {} passed", failed, passed);
        return Err(format!("{} doc test(s) failed", failed));
    }
    println!("\x1b[32m{} passed\x1b[0m", passed);
    Ok(())
}

async fn execute_test(
    filter: Option<String>,
    name_filter: Option<String>,
    fail_fast: bool,
    verbose: bool,
    release: bool,
    all: bool,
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
    let test_files = discover_test_files(&current_dir, filter.as_deref(), all);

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

    let output_dir =
        pace_driver::cache::pace_temp_dir(&format!("pace-test-{}", std::process::id()));
    let _ = fs::create_dir_all(&output_dir);
    let _guard = std::mem::DropGuard::new(output_dir.clone(), |dir| {
        let _ = fs::remove_dir_all(&dir);
    });
    let test_cache_dir = pace_driver::cache::pace_cache_root().join("test");

    type DepsMap = std::collections::HashMap<String, PathBuf>;
    type DepsCache = std::sync::Arc<
        tokio::sync::Mutex<
            std::collections::HashMap<
                PathBuf,
                std::sync::Arc<tokio::sync::OnceCell<Result<DepsMap, String>>>,
            >,
        >,
    >;
    let package_deps_cache: DepsCache =
        std::sync::Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new()));

    let concurrency = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let semaphore = std::sync::Arc::new(tokio::sync::Semaphore::new(concurrency));
    let aborted = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut join_set = tokio::task::JoinSet::new();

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
        let test_root =
            pace_pkg::find_manifest(test_dir).and_then(|p| p.parent().map(|r| r.to_path_buf()));
        let deps_cache = package_deps_cache.clone();
        let test_out_dir = output_dir.join(format!("test_{}", idx));
        let test_cache = test_cache_dir.clone();
        let test_file = test_file.clone();
        let sem = semaphore.clone();
        let aborted_flag = aborted.clone();
        let test_run_args: Vec<String> = match &name_filter {
            Some(pat) => vec!["--pace-test-name".to_string(), pat.clone()],
            None => Vec::new(),
        };

        join_set.spawn(async move {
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
            let deps = if let Some(ref root) = test_root {
                let cell = {
                    let mut guard = deps_cache.lock().await;
                    guard
                        .entry(root.clone())
                        .or_insert_with(|| std::sync::Arc::new(tokio::sync::OnceCell::new()))
                        .clone()
                };
                let resolved = cell
                    .get_or_init(|| async {
                        resolve_package_deps_for_root(root, true, true, lock_opts).await
                    })
                    .await;
                match resolved {
                    Ok(map) => map.clone(),
                    Err(e) => {
                        return (rel_path, Some((Err(e.clone()), std::time::Duration::ZERO)));
                    }
                }
            } else {
                std::collections::HashMap::new()
            };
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
        });
    }

    let mut failures: Vec<(PathBuf, String, String)> = Vec::new();

    while let Some(joined) = join_set.join_next().await {
        let (rel_path, outcome) = joined.map_err(|e| format!("Test runner join error: {}", e))?;
        let Some((res, duration)) = outcome else {
            continue;
        };
        let duration_str = format!("{:.1}ms", duration.as_secs_f64() * 1000.0);

        match res {
            Ok(stdout) => {
                let summary_tag = stdout
                    .lines()
                    .rev()
                    .find_map(|l| l.trim().strip_prefix("Summary: "))
                    .map(|s| format!(" \x1b[2m[{}]\x1b[0m", s))
                    .unwrap_or_default();
                println!(
                    "  \x1b[32m✓\x1b[0m {} \x1b[2m({})\x1b[0m{}",
                    rel_path.display(),
                    duration_str,
                    summary_tag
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
                failures.push((rel_path, duration_str, e));
                failed += 1;
            }
        }
    }

    if !failures.is_empty() {
        eprintln!(
            "\n\x1b[31m\x1b[1m── FAILURES ──────────────────────────────────────────────\x1b[0m"
        );
        for (rel_path, duration_str, err) in &failures {
            eprintln!(
                "\n  \x1b[31m✗\x1b[0m \x1b[1m{}\x1b[0m \x1b[2m({})\x1b[0m",
                rel_path.display(),
                duration_str
            );
            for line in err.trim_end().lines() {
                eprintln!("    {}", line);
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
            let current_dir =
                env::current_dir().unwrap_or_else(|e| fatal_exit(format!("Error: {}", e)));
            match pace_pkg::init_project(&current_dir, name.as_deref(), lib) {
                Ok(pkg) => println!(
                    "Initialized Pace package '{}' in {}",
                    pkg,
                    current_dir.display()
                ),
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
                watch_loop(|| {
                    execute_build_or_run(file.clone(), false, false, !debug, &[], lock_opts, extra)
                })
                .await;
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
                watch_loop(|| {
                    execute_build_or_run(
                        file.clone(),
                        false,
                        true,
                        false,
                        &[],
                        LockOptions::default(),
                        extra,
                    )
                })
                .await;
            } else if let Err(e) =
                execute_build_or_run(file, false, true, false, &[], LockOptions::default(), extra)
                    .await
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
                watch_loop(|| {
                    execute_build_or_run(
                        file.clone(),
                        true,
                        false,
                        release,
                        &args,
                        lock_opts,
                        ExtraBuildOptions::default(),
                    )
                })
                .await;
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
            doc,
            all,
        } => {
            let lock_opts = LockOptions {
                locked,
                frozen,
                offline,
            };
            if doc {
                if let Err(e) =
                    execute_doc_tests(filter, fail_fast, verbose, release, lock_opts).await
                {
                    if let Some(code) = pace_driver::parse_child_exit_code(&e) {
                        std::process::exit(code);
                    }
                    fatal_exit(e);
                }
            } else if watch {
                watch_loop(|| {
                    execute_test(
                        filter.clone(),
                        name.clone(),
                        fail_fast,
                        verbose,
                        release,
                        all,
                        lock_opts,
                    )
                })
                .await;
            } else if let Err(e) =
                execute_test(filter, name, fail_fast, verbose, release, all, lock_opts).await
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
            packages,
            path,
            dev,
            offline,
        } => {
            commands::pkg::unwrap_pkg_result(
                pace_pkg::commands::add_dependencies_with_options(
                    &packages,
                    path.as_deref(),
                    dev,
                    offline,
                )
                .await,
            );
        }
        Commands::Install {
            locked,
            frozen,
            offline,
            no_dev,
        } => {
            commands::pkg::unwrap_pkg_result(
                pace_pkg::commands::install_dependencies_with_options(
                    locked, frozen, offline, no_dev,
                )
                .await,
            );
        }
        Commands::Update {
            package,
            latest,
            dry_run,
            offline,
        } => {
            commands::pkg::unwrap_pkg_result(
                pace_pkg::commands::update_dependencies_full(
                    package.as_deref(),
                    latest,
                    dry_run,
                    offline,
                )
                .await,
            );
        }
        Commands::Outdated {
            json,
            exit_code,
            direct,
        } => {
            commands::pkg::unwrap_pkg_result(
                pace_pkg::commands::list_outdated_full(json, exit_code, direct).await,
            );
        }
        Commands::Publish {
            dry_run,
            allow_dirty,
            yes,
        } => {
            commands::pkg::execute_publish(dry_run, allow_dirty, yes).await;
        }
        Commands::Login { token, with_stdin } => {
            commands::pkg::unwrap_pkg_result(
                pace_pkg::commands::login_with_options(token.as_deref(), with_stdin).await,
            );
        }
        Commands::Logout => {
            commands::pkg::unwrap_pkg_result(pace_pkg::commands::logout());
        }
        Commands::Whoami => {
            commands::pkg::unwrap_pkg_result(pace_pkg::commands::whoami().await);
        }
        Commands::Search { query, limit, json } => {
            commands::pkg::unwrap_pkg_result(
                pace_pkg::commands::search_packages(&query, limit, json).await,
            );
        }
        Commands::Info { package, json } => {
            commands::pkg::unwrap_pkg_result(
                pace_pkg::commands::package_info(&package, json).await,
            );
        }
        Commands::Yank { package, undo } => {
            commands::pkg::unwrap_pkg_result(
                pace_pkg::commands::yank_package(&package, undo).await,
            );
        }
        Commands::Remove { names } => {
            commands::pkg::unwrap_pkg_result(pace_pkg::commands::remove_dependencies(&names).await);
        }
        Commands::Clean { cache } => {
            if cache {
                let compiler_cache = pace_driver::cache::pace_cache_root();
                if compiler_cache.exists() {
                    if let Err(e) = std::fs::remove_dir_all(&compiler_cache) {
                        eprintln!(
                            "Warning: failed to clean compiler cache at {}: {}",
                            compiler_cache.display(),
                            e
                        );
                    } else {
                        println!("Cleaned compiler cache at {}", compiler_cache.display());
                    }
                }
            }
            commands::pkg::unwrap_pkg_result(pace_pkg::commands::clean(cache));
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
        Commands::Bindgen {
            header,
            output,
            link,
            prefix,
            header_name,
        } => {
            execute_bindgen(
                &header,
                output.as_deref(),
                link.as_deref(),
                prefix.as_deref(),
                header_name.as_deref(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sdk_compatibility_ranges() {
        assert!(ensure_sdk_compatible(">=0.1.0").is_ok());
        assert!(ensure_sdk_compatible(">=0.1.0 <1.0.0").is_ok());
        let cur = pace_pkg::resolve::current_sdk_version();
        let union = format!("^0.1.0 || ^{}.{}.0", cur.major, cur.minor);
        assert!(ensure_sdk_compatible(&union).is_ok());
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
            "[package]\nname = \"runtime_lib\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n",
        )
        .unwrap();
        fs::write(
            dev_lib.join("pace.toml"),
            "[package]\nname = \"dev_lib\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n",
        )
        .unwrap();
        fs::write(
            app_dir.join("pace.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0 <1.0.0\"\n\n[dependencies]\nruntime_lib = { path = \"../runtime_lib\" }\n\n[dev-dependencies]\ndev_lib = { path = \"../dev_lib\" }\n",
        )
        .unwrap();

        // Check mode (`write_lock = false`, `include_dev = true`) must not write pace.lock
        let check_deps =
            resolve_package_deps_for_root(&app_dir, false, true, LockOptions::default())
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
        let build_deps =
            resolve_package_deps_for_root(&app_dir, true, false, LockOptions::default())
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

        let all = discover_test_files(&base, None, true);
        assert_eq!(all, vec![example_suite.clone(), root_suite.clone()]);

        let local_only = discover_test_files(&base, None, false);
        assert_eq!(local_only, vec![root_suite.clone()]);

        let filtered = discover_test_files(&base, Some("nested"), false);
        assert_eq!(filtered, vec![root_suite.clone()]);

        let by_dir = discover_test_files(&base, Some("examples/demo"), false);
        assert_eq!(by_dir, vec![example_suite]);

        let direct = discover_test_files(&base, Some("benchmarks/loops/bench.pace"), false);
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

        let cli2 = Cli::try_parse_from([
            "pace",
            "run",
            "script.pace",
            "--release",
            "--",
            "a1",
            "--flag",
        ])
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
            "[package]\nname = \"e2e_demo\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n",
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
            "fn main() {\n    test(\"basic\", () => {\n        assertEq(1 + 1, 2)\n    })\n}\n",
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
