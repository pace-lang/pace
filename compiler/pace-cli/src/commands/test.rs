use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::project::{
    LockOptions, get_project_info, load_dotenv_files, resolve_package_deps_for_root,
    resolve_package_deps_for_toml,
};

pub(crate) fn is_negative_test_path(path: &Path) -> bool {
    path.components().any(|c| c.as_os_str() == "negative")
}

pub(crate) fn should_descend_test_scan(entry: &walkdir::DirEntry) -> bool {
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

pub(crate) fn discover_test_files(
    current_dir: &Path,
    filter: Option<&str>,
    all: bool,
) -> Vec<PathBuf> {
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

pub(crate) async fn execute_doc_tests(
    filter: Option<String>,
    fail_fast: bool,
    verbose: bool,
    release: bool,
    lock_opts: LockOptions,
    json: bool,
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
        if json {
            println!(
                "{}",
                serde_json::json!({
                    "passed": 0,
                    "failed": 0,
                    "duration_ms": 0.0,
                    "tests": []
                })
            );
        } else {
            println!("No doc examples found.");
        }
        return Ok(());
    }

    if !json {
        println!(
            "\x1b[1mpace test --doc\x1b[0m v{}",
            env!("CARGO_PKG_VERSION")
        );
        println!("Running {} doc example(s)...\n", examples.len());
    }

    let suite_start = std::time::Instant::now();
    let tmp_root =
        pace_driver::cache::pace_temp_dir(&format!("pace-doctest-{}", std::process::id()));
    let _ = fs::create_dir_all(&tmp_root);
    let _guard = std::mem::DropGuard::new(tmp_root.clone(), |dir| {
        let _ = fs::remove_dir_all(&dir);
    });
    let doctest_cache = pace_driver::cache::pace_cache_root().join("doctest");
    let deps = std::sync::Arc::new(deps);
    let ws_root = std::sync::Arc::new(ws_root);

    let concurrency = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let semaphore = std::sync::Arc::new(tokio::sync::Semaphore::new(concurrency));
    let aborted = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut join_set = tokio::task::JoinSet::new();

    for (idx, ex) in examples.into_iter().enumerate() {
        let ex_file = tmp_root.join(format!("doctest_{}.pace", idx));
        let ex_out = tmp_root.join(format!("out_{}", idx));
        let deps = deps.clone();
        let ws_root = ws_root.clone();
        let doctest_cache = doctest_cache.clone();
        let sem = semaphore.clone();
        let aborted_flag = aborted.clone();

        join_set.spawn(async move {
            let Ok(_permit) = sem.acquire_owned().await else {
                return (
                    idx,
                    ex,
                    Some((
                        Err("Doc test runner semaphore closed".to_string()),
                        std::time::Duration::ZERO,
                    )),
                );
            };
            if fail_fast && aborted_flag.load(std::sync::atomic::Ordering::Relaxed) {
                return (idx, ex, None);
            }
            let _ = fs::create_dir_all(&ex_out);
            if let Err(e) = fs::write(&ex_file, &ex.code) {
                if fail_fast {
                    aborted_flag.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                return (
                    idx,
                    ex,
                    Some((Err(e.to_string()), std::time::Duration::ZERO)),
                );
            }
            let start = std::time::Instant::now();
            let res = tokio::task::spawn_blocking(move || {
                pace_driver::compile_and_capture(pace_driver::CompileOptions {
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
                    cache_dir: Some(&doctest_cache),
                    run_args: &[],
                    emit_c: false,
                    json_diagnostics: false,
                    apply_fixes: false,
                })
            })
            .await
            .unwrap_or_else(|e| Err(format!("Task panicked: {}", e)));
            let elapsed = start.elapsed();
            if res.is_err() && fail_fast {
                aborted_flag.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            (idx, ex, Some((res, elapsed)))
        });
    }

    let mut passed = 0usize;
    let mut failed = 0usize;
    let mut json_results: Vec<(usize, serde_json::Value)> = Vec::new();

    while let Some(joined) = join_set.join_next().await {
        let (idx, ex, outcome) =
            joined.map_err(|e| format!("Doc test runner join error: {}", e))?;
        let Some((res, elapsed)) = outcome else {
            continue;
        };
        let duration_ms = elapsed.as_secs_f64() * 1000.0;
        match res {
            Ok(out) => {
                passed += 1;
                if json {
                    json_results.push((
                        idx,
                        serde_json::json!({
                            "name": format!("{} ({}:{})", ex.item_name, ex.file, ex.line),
                            "file": ex.file,
                            "line": ex.line,
                            "status": "passed",
                            "duration_ms": duration_ms,
                            "stdout": if verbose { Some(out.trim_end()) } else { None },
                            "error": serde_json::Value::Null,
                        }),
                    ));
                } else {
                    println!(
                        "  \x1b[32m✓\x1b[0m {} ({}:{}) ({:.1}ms)",
                        ex.item_name, ex.file, ex.line, duration_ms
                    );
                    if verbose && !out.trim().is_empty() {
                        println!("{}", out.trim_end());
                    }
                }
            }
            Err(e) => {
                failed += 1;
                if json {
                    json_results.push((
                        idx,
                        serde_json::json!({
                            "name": format!("{} ({}:{})", ex.item_name, ex.file, ex.line),
                            "file": ex.file,
                            "line": ex.line,
                            "status": "failed",
                            "duration_ms": duration_ms,
                            "error": e,
                        }),
                    ));
                } else {
                    println!(
                        "  \x1b[31m✗\x1b[0m {} ({}:{}) ({:.1}ms)\n    {}",
                        ex.item_name,
                        ex.file,
                        ex.line,
                        duration_ms,
                        e.replace('\n', "\n    ")
                    );
                }
            }
        }
    }

    let total_ms = suite_start.elapsed().as_secs_f64() * 1000.0;
    if json {
        json_results.sort_by_key(|(idx, _)| *idx);
        let tests: Vec<serde_json::Value> = json_results.into_iter().map(|(_, v)| v).collect();
        println!(
            "{}",
            serde_json::json!({
                "passed": passed,
                "failed": failed,
                "duration_ms": total_ms,
                "tests": tests,
            })
        );
        if failed > 0 {
            return Err(format!("{} doc test(s) failed", failed));
        }
        return Ok(());
    }

    println!();
    if failed > 0 {
        println!("\x1b[31m{} failed\x1b[0m, {} passed", failed, passed);
        return Err(format!("{} doc test(s) failed", failed));
    }
    println!("\x1b[32m{} passed\x1b[0m", passed);
    Ok(())
}

fn file_has_async_main(path: &Path) -> bool {
    let Ok(src) = fs::read_to_string(path) else {
        return false;
    };
    src.lines().any(|line| {
        let t = line.trim_start();
        if t.starts_with("//") {
            return false;
        }
        t.starts_with("async fn main")
            && t["async fn main".len()..]
                .chars()
                .next()
                .is_none_or(|c| c == '(' || c == '<' || c.is_whitespace())
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn execute_test(
    filter: Option<String>,
    name_filter: Option<String>,
    fail_fast: bool,
    verbose: bool,
    release: bool,
    all: bool,
    lock_opts: LockOptions,
    json: bool,
    isolate: bool,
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

    if !json {
        println!("\x1b[1mpace test\x1b[0m v{}", env!("CARGO_PKG_VERSION"));
        println!("Running {} test file(s)...\n", test_files.len());
    }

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

    // Group tests by (package root, is_async_main) so sync tests run on the full
    // OS thread stack while async tests share an async harness binary.
    let mut groups: std::collections::BTreeMap<(Option<PathBuf>, bool), Vec<(usize, PathBuf)>> =
        std::collections::BTreeMap::new();
    for (idx, test_file) in test_files.iter().enumerate() {
        let test_dir = test_file.parent().unwrap_or(&current_dir);
        let test_root =
            pace_pkg::find_manifest(test_dir).and_then(|p| p.parent().map(|r| r.to_path_buf()));
        let is_async = file_has_async_main(test_file);
        groups
            .entry((test_root, is_async))
            .or_default()
            .push((idx, test_file.clone()));
    }

    let mut per_file_items: Vec<(usize, PathBuf, Option<PathBuf>)> = Vec::new();
    let mut batch_build_set = tokio::task::JoinSet::new();
    for ((test_root, _is_async), group_entries) in groups {
        if !isolate && group_entries.len() >= 2 {
            let deps_cache = package_deps_cache.clone();
            let batch_out_dir = output_dir.join(format!("batch_{}", group_entries[0].0));
            let batch_cache = test_cache_dir.clone();
            let batch_root = test_root.clone();
            let batch_name = format!("test_batch_{}", group_entries[0].0);
            batch_build_set.spawn(async move {
                let deps_res = if let Some(ref root) = batch_root {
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
                    resolved.clone()
                } else {
                    Ok(std::collections::HashMap::new())
                };

                let Ok(deps) = deps_res else {
                    return (batch_root, group_entries, Err("deps failed".to_string()));
                };
                let batch_files: Vec<PathBuf> =
                    group_entries.iter().map(|(_, p)| p.clone()).collect();
                let batch_root_for_build = batch_root.clone();
                let res = tokio::task::spawn_blocking(move || {
                    pace_driver::compile_test_batch(pace_driver::BatchCompileOptions {
                        files: &batch_files,
                        output_dir: &batch_out_dir,
                        output_name: &batch_name,
                        release,
                        dependencies: &deps,
                        workspace_root: batch_root_for_build.as_deref(),
                        cache_dir: Some(&batch_cache),
                    })
                })
                .await
                .unwrap_or_else(|e| Err(format!("Batch task panicked: {}", e)));
                (batch_root, group_entries, res)
            });
        } else {
            // Single file or --isolate mode: compile separately.
            for (idx, test_file) in group_entries {
                per_file_items.push((idx, test_file, test_root.clone()));
            }
        }
    }

    while let Some(joined) = batch_build_set.join_next().await {
        let Ok((test_root, group_entries, batch_bin_res)) = joined else {
            continue;
        };
        match batch_bin_res {
            Ok(batch_bin) => {
                let batch_bin = std::sync::Arc::new(batch_bin);
                for (batch_idx, (_orig_idx, test_file)) in group_entries.into_iter().enumerate() {
                    let rel_path = test_file
                        .strip_prefix(&current_dir)
                        .unwrap_or(&test_file)
                        .to_path_buf();
                    let bin = batch_bin.clone();
                    let sem = semaphore.clone();
                    let aborted_flag = aborted.clone();
                    let mut run_args =
                        vec!["--pace-test-file".to_string(), batch_idx.to_string()];
                    if let Some(pat) = &name_filter {
                        run_args.push("--pace-test-name".to_string());
                        run_args.push(pat.clone());
                    }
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
                        let start = std::time::Instant::now();
                        let res = tokio::task::spawn_blocking(move || {
                            pace_driver::run_binary_and_capture(&bin, &run_args)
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
            }
            Err(err) => {
                if verbose && !json {
                    eprintln!("  \x1b[2m[batch fallback] {}\x1b[0m", err);
                }
                // Batch compile failed: fall back to per-file compile for exact error attribution.
                for (idx, test_file) in group_entries {
                    per_file_items.push((idx, test_file, test_root.clone()));
                }
            }
        }
    }

    for (idx, test_file, test_root) in per_file_items {
        let rel_path = test_file
            .strip_prefix(&current_dir)
            .unwrap_or(&test_file)
            .to_path_buf();
        let test_name = test_file
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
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
                    apply_fixes: false,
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
    let mut json_results: Vec<(String, serde_json::Value)> = Vec::new();
    let mut total_skipped: usize = 0;
    let mut total_todo: usize = 0;

    while let Some(joined) = join_set.join_next().await {
        let (rel_path, outcome) = joined.map_err(|e| format!("Test runner join error: {}", e))?;
        let Some((res, duration)) = outcome else {
            continue;
        };
        let duration_ms = duration.as_secs_f64() * 1000.0;
        let duration_str = format!("{:.1}ms", duration_ms);

        match res {
            Ok(stdout) => {
                if json {
                    let name = rel_path.display().to_string();
                    let parsed = parse_test_cases(&stdout);
                    total_skipped += parsed.skipped;
                    total_todo += parsed.todo;
                    json_results.push((
                        name.clone(),
                        serde_json::json!({
                            "name": name,
                            "status": "passed",
                            "duration_ms": duration_ms,
                            "skipped": parsed.skipped,
                            "todo": parsed.todo,
                            "cases": parsed.cases,
                            "stdout": if verbose { Some(stdout.trim_end()) } else { None },
                            "error": serde_json::Value::Null,
                        }),
                    ));
                } else {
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
                }
                passed += 1;
            }
            Err(e) => {
                if json {
                    let name = rel_path.display().to_string();
                    let source = fs::read_to_string(current_dir.join(&rel_path)).ok();
                    let parsed =
                        parse_test_cases_with_file(&e, Some(&name), source.as_deref());
                    total_skipped += parsed.skipped;
                    total_todo += parsed.todo;
                    json_results.push((
                        name.clone(),
                        serde_json::json!({
                            "name": name,
                            "status": "failed",
                            "duration_ms": duration_ms,
                            "skipped": parsed.skipped,
                            "todo": parsed.todo,
                            "cases": parsed.cases,
                            "error": e,
                        }),
                    ));
                } else {
                    println!(
                        "  \x1b[31m✗\x1b[0m {} \x1b[2m({})\x1b[0m",
                        rel_path.display(),
                        duration_str
                    );
                    failures.push((rel_path, duration_str, e));
                }
                failed += 1;
            }
        }
    }

    let total_duration = suite_start.elapsed();
    if json {
        json_results.sort_by(|(a, _), (b, _)| a.cmp(b));
        let tests: Vec<serde_json::Value> = json_results.into_iter().map(|(_, v)| v).collect();
        println!(
            "{}",
            serde_json::json!({
                "passed": passed,
                "failed": failed,
                "skipped": total_skipped,
                "todo": total_todo,
                "duration_ms": total_duration.as_secs_f64() * 1000.0,
                "tests": tests,
            })
        );
        if failed > 0 {
            return Err(format!("{} test(s) failed", failed));
        }
        return Ok(());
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

struct ParsedTestOutput {
    cases: Vec<serde_json::Value>,
    skipped: usize,
    todo: usize,
}

fn parse_case_duration_ms(line_body: &str) -> (String, Option<f64>) {
    if let Some(open) = line_body.rfind(" (")
        && let Some(ms_str) = line_body[open + 2..].strip_suffix("ms)")
        && let Ok(ms) = ms_str.parse::<f64>()
    {
        return (line_body[..open].to_string(), Some(ms));
    }
    (line_body.to_string(), None)
}

fn extract_pace_location(line: &str) -> Option<(String, usize)> {
    let idx = line.find(".pace:")?;
    let file_start = line[..idx]
        .rfind(|c: char| c.is_whitespace() || c == '(' || c == '"' || c == '\'')
        .map(|i| i + 1)
        .unwrap_or(0);
    let file = &line[file_start..idx + 5];
    if file.is_empty() {
        return None;
    }
    let after = &line[idx + 6..];
    let digits_end = after
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(after.len());
    if digits_end == 0 {
        return None;
    }
    let line_no = after[..digits_end].parse::<usize>().ok()?;
    Some((file.to_string(), line_no))
}

fn find_test_case_line(source: &str, case_name: &str) -> Option<usize> {
    let base_name = if let Some(pos) = case_name.rfind(" [")
        && case_name.ends_with(']')
        && case_name[pos + 2..case_name.len() - 1]
            .chars()
            .all(|c| c.is_ascii_digit())
    {
        &case_name[..pos]
    } else {
        case_name
    };
    let needles = [
        format!("test(\"{}\"", base_name),
        format!("testAsync(\"{}\"", base_name),
        format!("testEach(\"{}\"", base_name),
    ];
    for (idx, line) in source.lines().enumerate() {
        let trimmed = line.trim_start();
        if needles.iter().any(|n| trimmed.starts_with(n.as_str())) {
            return Some(idx + 1);
        }
    }
    None
}

fn parse_test_cases(output: &str) -> ParsedTestOutput {
    parse_test_cases_with_file(output, None, None)
}

fn parse_test_cases_with_file(
    output: &str,
    file_name: Option<&str>,
    source: Option<&str>,
) -> ParsedTestOutput {
    let mut cases = Vec::new();
    let mut skipped = 0;
    let mut todo = 0;
    let mut pending_failure_lines: Vec<&str> = Vec::new();
    for raw in output.lines() {
        let trimmed = raw.trim();
        if let Some(rest) = trimmed.strip_prefix("✓ ") {
            pending_failure_lines.clear();
            let (name, duration_ms) = parse_case_duration_ms(rest);
            cases.push(serde_json::json!({
                "name": name,
                "status": "passed",
                "duration_ms": duration_ms,
            }));
        } else if let Some(rest) = trimmed.strip_prefix("✗ ") {
            let (name, duration_ms) = parse_case_duration_ms(rest);
            let explicit_loc = pending_failure_lines
                .iter()
                .rev()
                .find_map(|l| extract_pace_location(l));
            pending_failure_lines.clear();
            let loc = explicit_loc.or_else(|| {
                let f = file_name?;
                let src = source?;
                let line = find_test_case_line(src, &name)?;
                Some((f.to_string(), line))
            });
            let mut case_obj = serde_json::json!({
                "name": name,
                "status": "failed",
                "duration_ms": duration_ms,
            });
            if let Some((file, line)) = loc
                && let Some(map) = case_obj.as_object_mut()
            {
                map.insert("file".to_string(), serde_json::json!(file));
                map.insert("line".to_string(), serde_json::json!(line));
                map.insert(
                    "location".to_string(),
                    serde_json::json!(format!("{}:{}", file, line)),
                );
            }
            cases.push(case_obj);
        } else if let Some(rest) = trimmed.strip_prefix("○ ") {
            pending_failure_lines.clear();
            if let Some(name) = rest.strip_suffix(" (skipped)") {
                skipped += 1;
                cases.push(serde_json::json!({
                    "name": name,
                    "status": "skipped",
                }));
            } else if let Some(name) = rest.strip_suffix(" (todo)") {
                todo += 1;
                cases.push(serde_json::json!({
                    "name": name,
                    "status": "todo",
                }));
            }
        } else if !trimmed.is_empty() && !trimmed.starts_with("Summary: ") {
            pending_failure_lines.push(trimmed);
        }
    }
    ParsedTestOutput {
        cases,
        skipped,
        todo,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_individual_test_cases_and_counts() {
        let sample = "\
    ✓ adds numbers (0ms)\n\
    ✗ breaks on edge case (12.5ms)\n\
    ○ skipped case (skipped)\n\
    ○ planned feature (todo)\n\
    Summary: 1 passed, 1 failed, 1 skipped, 1 todo\n";
        let parsed = parse_test_cases(sample);
        assert_eq!(parsed.cases.len(), 4);
        assert_eq!(parsed.skipped, 1);
        assert_eq!(parsed.todo, 1);
        assert_eq!(parsed.cases[0]["name"], "adds numbers");
        assert_eq!(parsed.cases[0]["status"], "passed");
        assert_eq!(parsed.cases[0]["duration_ms"], 0.0);
        assert_eq!(parsed.cases[1]["name"], "breaks on edge case");
        assert_eq!(parsed.cases[1]["status"], "failed");
        assert_eq!(parsed.cases[1]["duration_ms"], 12.5);
        assert_eq!(parsed.cases[2]["status"], "skipped");
        assert_eq!(parsed.cases[3]["status"], "todo");
    }

    #[test]
    fn extracts_failure_locations_from_error_or_source() {
        let src = "\
import std.test\n\
fn main() {\n\
    test(\"source fallback\", () => {\n\
        assertEq(1, 2)\n\
    })\n\
    testEach(\"table case\", [1, 2], (x) => {\n\
        assertEq(x, 0)\n\
    })\n\
}\n";
        let sample = "\
      FAIL: expected 1 == 2\n\
    ✗ source fallback (1.0ms)\n\
      PANIC: boom at test/demo_test.pace:42:5\n\
    ✗ explicit panic (2.0ms)\n\
      FAIL: mismatch\n\
    ✗ table case [1] (0.5ms)\n";
        let parsed = parse_test_cases_with_file(sample, Some("test/demo_test.pace"), Some(src));
        assert_eq!(parsed.cases[0]["file"], "test/demo_test.pace");
        assert_eq!(parsed.cases[0]["line"], 3);
        assert_eq!(parsed.cases[0]["location"], "test/demo_test.pace:3");
        assert_eq!(parsed.cases[1]["file"], "test/demo_test.pace");
        assert_eq!(parsed.cases[1]["line"], 42);
        assert_eq!(parsed.cases[1]["location"], "test/demo_test.pace:42");
        assert_eq!(parsed.cases[2]["file"], "test/demo_test.pace");
        assert_eq!(parsed.cases[2]["line"], 6);
        assert_eq!(parsed.cases[2]["location"], "test/demo_test.pace:6");
    }
}
