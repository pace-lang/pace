mod commands;

mod project;
use clap::{Parser as ClapParser, Subcommand};
use std::env;
use std::path::PathBuf;

use commands::bindgen::execute_bindgen;
use commands::context::execute_context;
use commands::doc::execute_doc;
use commands::external::execute_external;
use commands::fmt::execute_fmt;
use commands::upgrade::execute_upgrade;
use std::ffi::OsString;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[derive(ClapParser)]
#[command(
    name = "pace",
    version = env!("CARGO_PKG_VERSION"),
    about = "Pace Toolchain and Package Manager",
    after_help = "\
Examples:
  pace new my_app                  Create a new Pace project (with AGENTS.md)
  pace check --fix --json          Typecheck, apply quick fixes, emit JSON diagnostics
  pace test --name auth --json     Run matching tests with per-case JSON output
  pace context [--json]            Print compact project map (entry, files, deps)
  pace doc --lang                  Print embedded Pace language cheat-sheet (offline)
  pace doc std                     List available standard library modules
  pace doc std.json                Print compact public signatures for std.json
  pace doc --search hex            Search public symbols across std and installed deps

Run 'pace <command> --help' for all options of a specific command."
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
        /// Target a single workspace member package by name
        #[arg(short = 'p', long = "package")]
        package: Option<String>,
        /// Run across all workspace member packages
        #[arg(long, conflicts_with = "package")]
        workspace: bool,
    },
    /// Typecheck the current package (--fix, --json, -w)
    #[command(after_help = "\
Examples:
  pace check                       Typecheck current package
  pace check src/main.pace         Typecheck a single script file
  pace check --fix                 Apply machine-applicable quick fixes
  pace check --json                Emit compact single-line JSON diagnostics")]
    Check {
        /// Optional path to a specific .pace file to check in script mode
        file: Option<String>,
        /// Fail if pace.lock is missing or out of sync with pace.toml
        #[arg(long)]
        locked: bool,
        /// Do not update pace.lock and do not use network access
        #[arg(long)]
        frozen: bool,
        /// Resolve and verify from local cache without network access
        #[arg(long)]
        offline: bool,
        /// Emit diagnostics as JSON
        #[arg(long)]
        json: bool,
        /// Apply machine-applicable quick fixes to source files
        #[arg(long)]
        fix: bool,
        /// Watch for file changes and recheck automatically
        #[arg(long, short = 'w')]
        watch: bool,
        /// Target a single workspace member package by name
        #[arg(short = 'p', long = "package")]
        package: Option<String>,
        /// Run across all workspace member packages
        #[arg(long, conflicts_with = "package")]
        workspace: bool,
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
        /// Emit compiler diagnostics as JSON (separate from program stdout)
        #[arg(long)]
        json: bool,
        /// Target a single workspace member package by name
        #[arg(short = 'p', long = "package")]
        package: Option<String>,
        /// Arguments passed to the executed Pace program (after `--`)
        #[arg(last = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Run test files inside `test/` (--name, --json, --isolate, --doc)
    #[command(after_help = "\
Examples:
  pace test                        Run all tests in test/ (batched)
  pace test json                   Run test files matching 'json'
  pace test --name parse --json    Run matching test() cases with per-case JSON
  pace test --isolate              Compile each test file into its own binary
  pace test --doc                  Typecheck and run ```pace doc-comment examples")]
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
        /// Emit test results as JSON
        #[arg(long)]
        json: bool,
        /// Compile each test file into its own separate binary instead of batching
        #[arg(long)]
        isolate: bool,
        /// Target a single workspace member package by name
        #[arg(short = 'p', long = "package")]
        package: Option<String>,
        /// Run tests across all workspace member packages
        #[arg(long, conflicts_with = "package")]
        workspace: bool,
    },
    /// Print the toolchain version
    Version,
    /// Upgrade the toolchain to the latest version
    Upgrade,
    /// Format Pace files or a project (--check, --stdout)
    Fmt {
        /// Files or directories to format (optional, formats whole project if omitted)
        paths: Vec<String>,
        /// Print the output to stdout instead of writing to files
        #[arg(long)]
        stdout: bool,
        /// Check if files are formatted without modifying them (exits non-zero if changes needed)
        #[arg(long)]
        check: bool,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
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
        /// Output machine-readable JSON (lockfile diff + API diff)
        #[arg(long)]
        json: bool,
    },
    /// Remove one or more dependencies from the project
    Remove {
        /// Names of packages to remove
        #[arg(required = true)]
        names: Vec<String>,
        /// Output machine-readable JSON (lockfile diff + API diff)
        #[arg(long)]
        json: bool,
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
        /// Output machine-readable JSON (lockfile diff + API diff)
        #[arg(long)]
        json: bool,
    },
    /// Install dependencies from pace.toml and pace.lock, or install a binary globally
    Install {
        /// Package to install globally (e.g. "pace_husk" or "pace_husk@0.1.0")
        package: Option<String>,
        /// Install a binary package globally into ~/.pace/bin/
        #[arg(short = 'g', long)]
        global: bool,
        /// Install a binary package globally from a local directory
        #[arg(long, conflicts_with = "package")]
        path: Option<String>,
        /// Overwrite existing binaries in ~/.pace/bin/
        #[arg(long)]
        force: bool,
        /// Build global binary in debug mode instead of release
        #[arg(long)]
        debug: bool,
        /// List globally installed binaries in ~/.pace/bin/
        #[arg(long, conflicts_with_all = ["package", "path"])]
        list: bool,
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
        /// Output machine-readable JSON (lockfile diff + API diff)
        #[arg(long)]
        json: bool,
    },
    /// Uninstall a globally installed Pace binary package from ~/.pace/bin/
    Uninstall {
        /// Package name or installed binary name to remove
        name: String,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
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
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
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
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Print a compact project snapshot (--json)
    #[command(after_help = "\
Examples:
  pace context                     Print project layout, entry points, and deps
  pace context --json              Print compact single-line JSON snapshot")]
    Context {
        /// Emit compact single-line JSON instead of plain text
        #[arg(long)]
        json: bool,
    },
    /// Inspect signatures (--lang, --search, std.<mod>) or generate docs
    #[command(after_help = "\
Examples:
  pace doc --lang                  Print embedded Pace language cheat-sheet (offline)
  pace doc std                     List available std.* modules
  pace doc std.json                Print compact public signatures for std.json
  pace doc std.path --json         Print compact single-line JSON signatures
  pace doc <pkg>[.<module>]        Print signatures for an installed dependency
  pace doc <pkg> --guide           Print package AGENT.md guide (offline)
  pace doc --search hex            Search public symbols across std and installed deps
  pace doc --html                  Generate HTML docs in build/docs/
  pace doc --markdown -o docs/     Generate Markdown docs")]
    Doc {
        /// Target: std, std.<module>, <pkg>[.<module>], or .pace file (defaults to current project)
        target: Option<String>,
        /// Print embedded Pace language cheat-sheet (offline)
        #[arg(long)]
        lang: bool,
        /// Print a package's optional AGENT.md guide (offline)
        #[arg(long)]
        guide: bool,
        /// Search public symbols across std and installed dependencies
        #[arg(long)]
        search: Option<String>,
        /// Generate HTML documentation files (default when no target is given)
        #[arg(long)]
        html: bool,
        /// Output compact single-line JSON documentation to stdout (or --output file)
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
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Forward unknown subcommands to `pace-<cmd>` executables on PATH or ~/.pace/bin/
    #[command(external_subcommand)]
    External(Vec<OsString>),
}

pub(crate) use commands::test::*;
pub(crate) use project::*;

fn fatal_exit(err: impl std::fmt::Display) -> ! {
    eprintln!("{}", err);
    std::process::exit(1);
}

fn main() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(8 * 1024 * 1024)
        .build()
        .unwrap_or_else(|e| fatal_exit(format!("Error: failed to start runtime: {}", e)));
    runtime.block_on(async_main());
}

async fn async_main() {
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
            package,
            workspace,
        } => {
            let lock_opts = LockOptions {
                locked,
                frozen,
                offline,
            };
            let extra = ExtraBuildOptions {
                emit_c,
                json_diagnostics: json,
                apply_fixes: false,
            };
            if watch {
                watch_loop(|| {
                    execute_build_or_run(file.clone(), false, false, !debug, &[], lock_opts, extra)
                })
                .await;
            } else if file.is_none() {
                match project::resolve_workspace_targets(package.as_deref(), workspace) {
                    Ok(Some(members)) => {
                        let multi = members.len() > 1;
                        for member in members {
                            if multi && !json {
                                eprintln!("==> {} ({})", member.name, member.dir.display());
                            }
                            let _guard = match project::CurrentDirGuard::push(&member.dir) {
                                Ok(g) => g,
                                Err(e) => fatal_exit(e),
                            };
                            if let Err(e) = execute_build_or_run(
                                None,
                                false,
                                false,
                                !debug,
                                &[],
                                lock_opts,
                                extra,
                            )
                            .await
                            {
                                if let Some(code) = pace_driver::parse_child_exit_code(&e) {
                                    std::process::exit(code);
                                }
                                fatal_exit(e);
                            }
                        }
                    }
                    Ok(None) => {
                        if let Err(e) =
                            execute_build_or_run(file, false, false, !debug, &[], lock_opts, extra)
                                .await
                        {
                            if let Some(code) = pace_driver::parse_child_exit_code(&e) {
                                std::process::exit(code);
                            }
                            fatal_exit(e);
                        }
                    }
                    Err(e) => fatal_exit(e),
                }
            } else if let Err(e) =
                execute_build_or_run(file, false, false, !debug, &[], lock_opts, extra).await
            {
                if let Some(code) = pace_driver::parse_child_exit_code(&e) {
                    std::process::exit(code);
                }
                fatal_exit(e);
            }
        }
        Commands::Check {
            file,
            locked,
            frozen,
            offline,
            json,
            fix,
            watch,
            package,
            workspace,
        } => {
            let lock_opts = LockOptions {
                locked,
                frozen,
                offline,
            };
            let extra = ExtraBuildOptions {
                emit_c: false,
                json_diagnostics: json,
                apply_fixes: fix,
            };
            if watch {
                watch_loop(|| {
                    execute_build_or_run(file.clone(), false, true, false, &[], lock_opts, extra)
                })
                .await;
            } else if file.is_none() {
                match project::resolve_workspace_targets(package.as_deref(), workspace) {
                    Ok(Some(members)) => {
                        let multi = members.len() > 1;
                        for member in members {
                            if multi && !json {
                                eprintln!("==> {} ({})", member.name, member.dir.display());
                            }
                            let _guard = match project::CurrentDirGuard::push(&member.dir) {
                                Ok(g) => g,
                                Err(e) => fatal_exit(e),
                            };
                            if let Err(e) = execute_build_or_run(
                                None,
                                false,
                                true,
                                false,
                                &[],
                                lock_opts,
                                extra,
                            )
                            .await
                            {
                                if let Some(code) = pace_driver::parse_child_exit_code(&e) {
                                    std::process::exit(code);
                                }
                                fatal_exit(e);
                            }
                        }
                    }
                    Ok(None) => {
                        if let Err(e) =
                            execute_build_or_run(file, false, true, false, &[], lock_opts, extra)
                                .await
                        {
                            if let Some(code) = pace_driver::parse_child_exit_code(&e) {
                                std::process::exit(code);
                            }
                            fatal_exit(e);
                        }
                    }
                    Err(e) => fatal_exit(e),
                }
            } else if let Err(e) =
                execute_build_or_run(file, false, true, false, &[], lock_opts, extra).await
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
            json,
            package,
            args,
        } => {
            let lock_opts = LockOptions {
                locked,
                frozen,
                offline,
            };
            let extra = ExtraBuildOptions {
                json_diagnostics: json,
                ..ExtraBuildOptions::default()
            };
            if watch {
                project::watch_run_loop(file, release, args, lock_opts).await;
            } else if file.is_none() && package.is_some() {
                match project::resolve_workspace_targets(package.as_deref(), false) {
                    Ok(Some(members)) if members.len() == 1 => {
                        let _guard = match project::CurrentDirGuard::push(&members[0].dir) {
                            Ok(g) => g,
                            Err(e) => fatal_exit(e),
                        };
                        if let Err(e) = execute_build_or_run(
                            None, true, false, release, &args, lock_opts, extra,
                        )
                        .await
                        {
                            if let Some(code) = pace_driver::parse_child_exit_code(&e) {
                                std::process::exit(code);
                            }
                            fatal_exit(e);
                        }
                    }
                    Ok(_) => fatal_exit("`pace run -p <pkg>` requires a single workspace member"),
                    Err(e) => fatal_exit(e),
                }
            } else if let Err(e) =
                execute_build_or_run(file, true, false, release, &args, lock_opts, extra).await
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
            json,
            isolate,
            package,
            workspace,
        } => {
            let lock_opts = LockOptions {
                locked,
                frozen,
                offline,
            };
            if doc {
                if let Err(e) =
                    execute_doc_tests(filter, fail_fast, verbose, release, lock_opts, json).await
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
                        json,
                        isolate,
                    )
                })
                .await;
            } else if filter.is_none() {
                match project::resolve_workspace_targets(package.as_deref(), workspace) {
                    Ok(Some(members)) => {
                        let multi = members.len() > 1;
                        for member in members {
                            if !member.dir.join("test").is_dir() && multi {
                                continue;
                            }
                            if multi && !json {
                                eprintln!("==> {} ({})", member.name, member.dir.display());
                            }
                            let _guard = match project::CurrentDirGuard::push(&member.dir) {
                                Ok(g) => g,
                                Err(e) => fatal_exit(e),
                            };
                            if let Err(e) = execute_test(
                                None,
                                name.clone(),
                                fail_fast,
                                verbose,
                                release,
                                all,
                                lock_opts,
                                json,
                                isolate,
                            )
                            .await
                            {
                                if let Some(code) = pace_driver::parse_child_exit_code(&e) {
                                    std::process::exit(code);
                                }
                                fatal_exit(e);
                            }
                        }
                    }
                    Ok(None) => {
                        if let Err(e) = execute_test(
                            filter, name, fail_fast, verbose, release, all, lock_opts, json,
                            isolate,
                        )
                        .await
                        {
                            if let Some(code) = pace_driver::parse_child_exit_code(&e) {
                                std::process::exit(code);
                            }
                            fatal_exit(e);
                        }
                    }
                    Err(e) => fatal_exit(e),
                }
            } else if let Err(e) = execute_test(
                filter, name, fail_fast, verbose, release, all, lock_opts, json, isolate,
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
            json,
        } => {
            if let Err(e) = execute_fmt(paths, stdout, check, json) {
                if e.is_empty() {
                    std::process::exit(1);
                }
                fatal_exit(e);
            }
        }
        Commands::Add {
            packages,
            path,
            dev,
            offline,
            json,
        } => {
            let old_lock = if json {
                commands::api::read_current_lock()
            } else {
                None
            };
            commands::pkg::unwrap_pkg_result(
                pace_pkg::commands::add_dependencies_with_options(
                    &packages,
                    path.as_deref(),
                    dev,
                    offline,
                )
                .await,
            );
            if json {
                let new_lock = commands::api::read_current_lock();
                let diffs = commands::api::sync_current_project_api_stubs_quiet().await;
                println!(
                    "{}",
                    commands::api::render_pkg_command_json(
                        "add",
                        old_lock.as_ref(),
                        new_lock.as_ref(),
                        &diffs,
                    )
                );
            } else {
                commands::api::sync_current_project_api_stubs().await;
            }
        }
        Commands::Install {
            package,
            global,
            path,
            force,
            debug,
            list,
            locked,
            frozen,
            offline,
            no_dev,
            json,
        } => {
            if list {
                commands::pkg::unwrap_pkg_result(commands::install::execute_list_global());
            } else if global || package.is_some() || path.is_some() {
                let lock_opts = LockOptions {
                    locked,
                    frozen,
                    offline,
                };
                commands::pkg::unwrap_pkg_result(
                    commands::install::execute_install_global(
                        package.as_deref(),
                        path.as_deref(),
                        lock_opts,
                        force,
                        debug,
                    )
                    .await,
                );
            } else {
                let old_lock = if json {
                    commands::api::read_current_lock()
                } else {
                    None
                };
                commands::pkg::unwrap_pkg_result(
                    pace_pkg::commands::install_dependencies_with_options(
                        locked, frozen, offline, no_dev,
                    )
                    .await,
                );
                if json {
                    let new_lock = commands::api::read_current_lock();
                    let diffs = commands::api::sync_current_project_api_stubs_quiet().await;
                    println!(
                        "{}",
                        commands::api::render_pkg_command_json(
                            "install",
                            old_lock.as_ref(),
                            new_lock.as_ref(),
                            &diffs,
                        )
                    );
                } else {
                    commands::api::sync_current_project_api_stubs().await;
                }
            }
        }
        Commands::Uninstall { name, json } => {
            if let Err(e) = commands::install::execute_uninstall_global(&name, json) {
                if json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "ok": false,
                            "command": "uninstall",
                            "error": e,
                        })
                    );
                    std::process::exit(1);
                }
                fatal_exit(format!("Error: {}", e));
            }
        }
        Commands::Update {
            package,
            latest,
            dry_run,
            offline,
            json,
        } => {
            let old_lock = if json {
                commands::api::read_current_lock()
            } else {
                None
            };
            commands::pkg::unwrap_pkg_result(
                pace_pkg::commands::update_dependencies_full(
                    package.as_deref(),
                    latest,
                    dry_run,
                    offline,
                )
                .await,
            );
            if !dry_run {
                if json {
                    let new_lock = commands::api::read_current_lock();
                    let diffs = commands::api::sync_current_project_api_stubs_quiet().await;
                    println!(
                        "{}",
                        commands::api::render_pkg_command_json(
                            "update",
                            old_lock.as_ref(),
                            new_lock.as_ref(),
                            &diffs,
                        )
                    );
                } else {
                    commands::api::sync_current_project_api_stubs().await;
                }
            } else if json {
                println!(
                    "{}",
                    commands::api::render_pkg_command_json(
                        "update",
                        old_lock.as_ref(),
                        old_lock.as_ref(),
                        &[],
                    )
                );
            }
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
            json,
        } => {
            commands::pkg::execute_publish(dry_run, allow_dirty, yes, json).await;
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
        Commands::Remove { names, json } => {
            let old_lock = if json {
                commands::api::read_current_lock()
            } else {
                None
            };
            if let Err(e) = pace_pkg::commands::remove_dependencies_with_options(&names, json).await
            {
                if json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "ok": false,
                            "command": "remove",
                            "error": e,
                        })
                    );
                    std::process::exit(1);
                }
                fatal_exit(format!("Error: {}", e));
            }
            if json {
                let new_lock = commands::api::read_current_lock();
                let diffs = commands::api::sync_current_project_api_stubs_quiet().await;
                println!(
                    "{}",
                    commands::api::render_pkg_command_json(
                        "remove",
                        old_lock.as_ref(),
                        new_lock.as_ref(),
                        &diffs,
                    )
                );
            } else {
                commands::api::sync_current_project_api_stubs().await;
            }
        }
        Commands::Clean { cache, json } => {
            let mut cleaned = Vec::new();
            if cache {
                let compiler_cache = pace_driver::cache::pace_cache_root();
                if compiler_cache.exists() {
                    if let Err(e) = std::fs::remove_dir_all(&compiler_cache) {
                        if !json {
                            eprintln!(
                                "Warning: failed to clean compiler cache at {}: {}",
                                compiler_cache.display(),
                                e
                            );
                        }
                    } else {
                        cleaned.push(compiler_cache.display().to_string());
                        if !json {
                            println!("Cleaned compiler cache at {}", compiler_cache.display());
                        }
                    }
                }
            }
            match pace_pkg::commands::clean_with_options(cache, json) {
                Ok(mut pkg_cleaned) => {
                    cleaned.append(&mut pkg_cleaned);
                    if json {
                        println!(
                            "{}",
                            serde_json::json!({
                                "ok": true,
                                "command": "clean",
                                "cache": cache,
                                "cleaned": cleaned,
                            })
                        );
                    }
                }
                Err(e) => {
                    if json {
                        println!(
                            "{}",
                            serde_json::json!({
                                "ok": false,
                                "command": "clean",
                                "cache": cache,
                                "error": e,
                            })
                        );
                        std::process::exit(1);
                    }
                    fatal_exit(format!("Error: {}", e));
                }
            }
        }
        Commands::Context { json } => {
            if let Err(e) = execute_context(json) {
                fatal_exit(e);
            }
        }
        Commands::Doc {
            target,
            lang,
            guide,
            search,
            html,
            json,
            markdown,
            output,
            open,
        } => {
            if let Err(e) = execute_doc(
                target, lang, guide, search, html, json, markdown, output, open,
            )
            .await
            {
                fatal_exit(e);
            }
        }
        Commands::Bindgen {
            header,
            output,
            link,
            prefix,
            header_name,
            json,
        } => {
            execute_bindgen(
                &header,
                output.as_deref(),
                link.as_deref(),
                prefix.as_deref(),
                header_name.as_deref(),
                json,
            );
        }
        Commands::External(args) => {
            execute_external(&args);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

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
    fn test_cli_check_and_test_json_flags() {
        let check_cli = Cli::try_parse_from(["pace", "check", "--locked", "--json"]).unwrap();
        match check_cli.command {
            Commands::Check {
                locked,
                frozen,
                offline,
                json,
                ..
            } => {
                assert!(locked);
                assert!(!frozen);
                assert!(!offline);
                assert!(json);
            }
            _ => panic!("expected Check"),
        }

        let test_cli = Cli::try_parse_from(["pace", "test", "--doc", "--json"]).unwrap();
        match test_cli.command {
            Commands::Test { doc, json, .. } => {
                assert!(doc);
                assert!(json);
            }
            _ => panic!("expected Test"),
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
