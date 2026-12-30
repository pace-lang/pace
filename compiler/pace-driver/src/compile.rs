use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use pace_codegen::CGenerator;
use pace_hir::LoweringContext;
use pace_mir::MirBuilder;
use pace_ty::TypeChecker;

use crate::analysis::{
    analyze_file_in_context, analyze_workspace, find_enclosing_package, find_file_id_in_source_map,
    find_std_package_root, read_package_version,
};
use crate::cache::*;
use crate::link::*;

pub struct CompileOptions<'a> {
    pub file_path: &'a Path,
    pub output_dir: &'a Path,
    pub output_name: &'a str,
    pub run: bool,
    pub check_only: bool,
    pub release: bool,
    pub dependencies: &'a std::collections::HashMap<String, PathBuf>,
    pub is_lib: bool,
    pub capture_output: bool,
    pub workspace_root: Option<&'a Path>,
    pub check_target_file: Option<&'a Path>,
    pub allow_missing_main: bool,
    pub cache_dir: Option<&'a Path>,
    pub run_args: &'a [String],
    pub emit_c: bool,
    pub json_diagnostics: bool,
    pub apply_fixes: bool,
}

const CHILD_EXIT_PREFIX: &str = "__PACE_CHILD_EXIT__:";

/// Extracts the child process exit code if `compile_file` failed because the
/// executed binary exited with a non-zero status.
pub fn parse_child_exit_code(err: &str) -> Option<i32> {
    err.strip_prefix(CHILD_EXIT_PREFIX)
        .and_then(|s| s.trim().parse::<i32>().ok())
}

fn is_relative_link_path(entry: &str) -> bool {
    if entry.is_empty()
        || entry.starts_with('-')
        || entry.starts_with("pkg-config:")
        || entry.starts_with("framework:")
    {
        return false;
    }
    if Path::new(entry).is_absolute() {
        return false;
    }
    entry.contains('/')
        || entry.contains('\\')
        || [".a", ".so", ".dylib", ".lib", ".dll", ".o", ".obj"]
            .iter()
            .any(|ext| entry.ends_with(ext))
}

fn resolve_relative_link_libs(
    hir: &pace_hir::Program,
    source_map: &pace_span::SourceMap,
    link_libs: &[String],
) -> Vec<String> {
    let mut origin_by_lib: std::collections::HashMap<String, Vec<PathBuf>> =
        std::collections::HashMap::new();

    for module in hir.modules.values() {
        for decl in &module.declarations {
            for annot in decl.annotations() {
                if annot.name.as_str() != "link" {
                    continue;
                }
                let Some(args) = &annot.args else {
                    continue;
                };
                let Some((file_path_str, _)) = source_map.get_file(annot.span.file_id) else {
                    continue;
                };
                let file_path = Path::new(file_path_str);
                for arg in args {
                    if arg
                        .label
                        .as_ref()
                        .is_some_and(|l| l.as_str() == "framework")
                    {
                        continue;
                    }
                    if let pace_hir::Expr::StringLiteral(s, _) = &arg.expr {
                        let val = s.trim_matches('"').trim();
                        if !is_relative_link_path(val) {
                            continue;
                        }
                        let roots = origin_by_lib.entry(val.to_string()).or_default();
                        if let Some(dir) = file_path.parent() {
                            let p = dir.to_path_buf();
                            if !roots.contains(&p) {
                                roots.push(p);
                            }
                        }
                        if let Some((_, pkg_root)) = find_enclosing_package(file_path)
                            && !roots.contains(&pkg_root)
                        {
                            roots.push(pkg_root);
                        }
                    }
                }
            }
        }
    }

    link_libs
        .iter()
        .map(|entry| {
            if !is_relative_link_path(entry) {
                return entry.clone();
            }
            if let Some(roots) = origin_by_lib.get(entry.as_str()) {
                for root in roots {
                    let candidate = root.join(entry);
                    if candidate.exists() {
                        return candidate
                            .canonicalize()
                            .unwrap_or(candidate)
                            .to_string_lossy()
                            .to_string();
                    }
                }
            }
            entry.clone()
        })
        .collect()
}

fn run_compiled_binary(
    bin_file: &Path,
    args: &[String],
    capture_output: bool,
) -> Result<String, String> {
    if capture_output {
        let output = Command::new(bin_file)
            .args(args)
            .output()
            .map_err(|e| format!("Failed to run executable: {}", e))?;
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        if !output.status.success() {
            let mut msg = String::new();
            if !stdout.is_empty() {
                msg.push_str(&stdout);
            }
            if !stderr.is_empty() {
                if !msg.is_empty() {
                    msg.push('\n');
                }
                msg.push_str(&stderr);
            }
            if msg.is_empty() {
                msg = "Execution failed with non-zero exit code".to_string();
            }
            return Err(msg);
        }
        Ok(stdout)
    } else {
        let run_status = Command::new(bin_file)
            .args(args)
            .status()
            .map_err(|e| format!("Failed to run executable: {}", e))?;
        if !run_status.success() {
            if let Some(code) = run_status.code() {
                return Err(format!("{}{}", CHILD_EXIT_PREFIX, code));
            }
            return Err("Execution terminated by signal".to_string());
        }
        Ok(String::new())
    }
}

fn is_external_or_stdlib_warning(
    diag: &pace_errors::Diagnostic,
    source_map: &pace_span::SourceMap,
    workspace_root: Option<&Path>,
    target_file_id: Option<pace_span::FileId>,
) -> bool {
    if diag.severity != pace_errors::Severity::Warning {
        return false;
    }
    let Some(span) = diag.span else {
        return false;
    };
    if let Some(target_id) = target_file_id {
        return span.file_id != target_id;
    }
    let Some((path_str, _)) = source_map.get_file(span.file_id) else {
        return false;
    };
    if path_str.starts_with("__pace_std__/") {
        return true;
    }
    if let Some(std_root) = find_std_package_root(None)
        && let Ok(canon_std_src) = std_root.join("src").canonicalize()
        && let Ok(canon_file) = Path::new(path_str).canonicalize()
        && canon_file.starts_with(&canon_std_src)
    {
        let checking_std_pkg = workspace_root
            .and_then(|r| r.canonicalize().ok())
            .zip(std_root.canonicalize().ok())
            .is_some_and(|(wr, sr)| wr == sr);
        if !checking_std_pkg {
            return true;
        }
    }
    if let Some(root) = workspace_root
        && let Ok(canon_root) = root.canonicalize()
        && let Ok(canon_file) = Path::new(path_str).canonicalize()
    {
        return !canon_file.starts_with(canon_root);
    }
    false
}

pub struct BatchCompileOptions<'a> {
    pub files: &'a [PathBuf],
    pub output_dir: &'a Path,
    pub output_name: &'a str,
    pub release: bool,
    pub dependencies: &'a std::collections::HashMap<String, PathBuf>,
    pub workspace_root: Option<&'a Path>,
    pub cache_dir: Option<&'a Path>,
}

/// Runs a compiled binary with `args` and returns captured stdout, or an error
/// containing combined stdout/stderr on non-zero exit.
pub fn run_binary_and_capture(bin_file: &Path, args: &[String]) -> Result<String, String> {
    run_compiled_binary(bin_file, args, true)
}

fn compute_batch_cache_id(opts: &BatchCompileOptions<'_>, is_win32: bool) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(b"batch_v1\n");
    for f in opts.files {
        let abs = f.canonicalize().unwrap_or_else(|_| f.clone());
        h.update(normalize_cache_path(&abs.to_string_lossy()).as_bytes());
        h.update(b"\n");
    }
    h.update([
        if opts.release { 1 } else { 0 },
        if is_win32 { 1 } else { 0 },
    ]);
    let mut deps: Vec<_> = opts.dependencies.iter().collect();
    deps.sort_by(|a, b| a.0.cmp(b.0));
    for (name, path) in deps {
        h.update(name.as_bytes());
        h.update(b"=");
        h.update(normalize_cache_path(&path.to_string_lossy()).as_bytes());
        h.update(b"\n");
    }
    if let Some(root) = opts.workspace_root {
        for manifest in ["pace.toml", "pace.lock"] {
            let p = root.join(manifest);
            if let Ok(bytes) = fs::read(&p) {
                h.update(manifest.as_bytes());
                h.update(bytes.len().to_le_bytes());
                h.update(&bytes);
            }
        }
    }
    hex_digest(h)[..24].to_string()
}

/// Compiles multiple test files into a single harness executable that dispatches
/// by `--pace-test-file <idx>`, returning the path to the compiled binary.
///
/// Reuses the persistent binary cache, pre-parse `.deps` cache, and `tu_objs` cache.
pub fn compile_test_batch(opts: BatchCompileOptions<'_>) -> Result<PathBuf, String> {
    let exe_suffix = std::env::consts::EXE_SUFFIX;
    let entry_cache_id = opts
        .cache_dir
        .map(|_| compute_batch_cache_id(&opts, cfg!(windows)));
    if let (Some(cache_dir), Some(entry_id)) = (opts.cache_dir, entry_cache_id.as_ref())
        && let Some(cached_bin) =
            try_preparse_cache_hit(cache_dir, entry_id, opts.release, cfg!(windows), exe_suffix)
    {
        return Ok(cached_bin);
    }

    let (ast, source_map, diags, _entries) =
        crate::analysis::analyze_test_batch(opts.files, opts.dependencies)?;
    if !diags.is_empty() {
        return Err("Batch compilation failed due to syntax errors".to_string());
    }

    let has_includes = source_map_may_have_includes(&source_map);
    let mut cache_key = opts
        .cache_dir
        .filter(|_| !has_includes)
        .map(|_| compute_compile_cache_key(&source_map, opts.release, cfg!(windows)));
    if let (Some(cache_dir), Some(key)) = (opts.cache_dir, cache_key.as_ref()) {
        let cached_bin = cache_dir.join(format!("{}{}", key, exe_suffix));
        let ok_marker = cache_dir.join(format!("{}.ok", key));
        if cached_bin.is_file() && ok_marker.is_file() {
            if let Some(entry_id) = entry_cache_id.as_ref() {
                write_preparse_cache_deps(
                    cache_dir,
                    entry_id,
                    key,
                    &source_map,
                    &[],
                    opts.release,
                    cfg!(windows),
                );
            }
            return Ok(cached_bin);
        }
    }

    let mut lowerer = LoweringContext::new();
    let mut hir = lowerer.lower_program(ast)?;

    let mut tc = TypeChecker::new();
    tc.is_lib = false;
    tc.allow_missing_main = false;
    let embedded_files =
        crate::includes::resolve_compile_time_includes(&mut hir, &source_map, &mut tc.reporter);
    if tc.reporter.has_errors() {
        return Err("Batch compilation failed due to include errors".to_string());
    }
    if has_includes && opts.cache_dir.is_some() {
        cache_key = Some(compute_compile_cache_key_with_embedded(
            &source_map,
            &embedded_files,
            opts.release,
            cfg!(windows),
        ));
    }
    hir.resolve_traits(&mut tc.reporter);
    if let Err(e) = tc.check_program(&hir) {
        return Err(format!(
            "Batch compilation failed due to type errors: {}",
            e
        ));
    }
    tc.reporter
        .diagnostics
        .retain(|d| !is_external_or_stdlib_warning(d, &source_map, opts.workspace_root, None));
    if tc.reporter.has_errors() {
        let details = tc
            .reporter
            .diagnostics
            .iter()
            .filter(|d| d.severity == pace_errors::Severity::Error)
            .take(5)
            .map(|d| d.message.clone())
            .collect::<Vec<_>>()
            .join("; ");
        return Err(format!(
            "Batch compilation failed due to type errors: {}",
            details
        ));
    }

    let pkg_version = opts
        .files
        .first()
        .and_then(|f| find_enclosing_package(f))
        .and_then(|(_, pkg_dir)| read_package_version(&pkg_dir.join("pace.toml")))
        .or_else(|| std::env::var("PACE_PKG_VERSION").ok());
    let mut mir = MirBuilder::build_program_with_package_version(&hir, &mut tc, pkg_version);
    pace_mir::opt::optimize_program(&mut mir);

    let mut codegen = CGenerator::new();
    fs::create_dir_all(opts.output_dir)
        .map_err(|e| format!("Failed to create output dir: {}", e))?;
    let generated = codegen.generate_modules(&mir, Some(&source_map));

    struct TempBuildDirGuard(std::path::PathBuf);
    impl Drop for TempBuildDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    static NEXT_BATCH_BUILD_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let build_seq = NEXT_BATCH_BUILD_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let build_tmp_dir = pace_temp_dir(&format!(
        "pace-batch-build-{}-{}-{}",
        opts.output_name,
        std::process::id(),
        build_seq
    ));
    let _ = fs::remove_dir_all(&build_tmp_dir);
    fs::create_dir_all(&build_tmp_dir)
        .map_err(|e| format!("Failed to create temp build dir: {}", e))?;
    let _build_tmp_guard = TempBuildDirGuard(build_tmp_dir.clone());
    fs::write(build_tmp_dir.join("pace_program.h"), &generated.header)
        .map_err(|e| format!("Failed to write pace_program.h: {}", e))?;
    for (hdr_name, hdr_src) in &generated.module_headers {
        fs::write(build_tmp_dir.join(hdr_name), hdr_src)
            .map_err(|e| format!("Failed to write {}: {}", hdr_name, e))?;
    }

    let cache_key_for_deps = cache_key.clone();
    let (bin_file, cache_target, atomic_out) =
        if let (Some(cache_dir), Some(key)) = (opts.cache_dir, cache_key) {
            fs::create_dir_all(cache_dir)
                .map_err(|e| format!("Failed to create test cache dir: {}", e))?;
            let final_bin = cache_dir.join(format!("{}{}", key, exe_suffix));
            let tmp_bin = cache_dir.join(format!(
                "{}.tmp.{}.{}{}",
                key,
                std::process::id(),
                build_seq,
                exe_suffix
            ));
            (
                tmp_bin,
                Some((final_bin, cache_dir.join(format!("{}.ok", key)))),
                None,
            )
        } else {
            let final_bin = opts
                .output_dir
                .join(format!("{}{}", opts.output_name, exe_suffix));
            let tmp_bin = opts.output_dir.join(format!(
                "{}.tmp.{}.{}{}",
                opts.output_name,
                std::process::id(),
                build_seq,
                exe_suffix
            ));
            (tmp_bin, None, Some(final_bin))
        };

    let runtime_dir = shared_runtime_dir()?;
    let (compiler, compiler_kind) = resolve_c_compiler_for(opts.release)?;
    let link_libs = resolve_relative_link_libs(&hir, &source_map, &mir.link_libs);
    let link_items = resolve_link_items(&link_libs)?;
    let pch_artifact = ensure_runtime_pch(&compiler, compiler_kind, runtime_dir, opts.release);

    let obj_cache_dir = opts
        .cache_dir
        .map(|d| d.join("tu_objs"))
        .unwrap_or_else(|| pace_cache_root().join("build").join("tu_objs"));
    fs::create_dir_all(&obj_cache_dir)
        .map_err(|e| format!("Failed to create object cache dir: {}", e))?;

    let header_filter = UnitHeaderHasher::new(&generated.header, &compiler, opts.release);

    let obj_ext = if matches!(compiler_kind, CompilerKind::Msvc) {
        "obj"
    } else {
        "o"
    };

    let mod_hdr_map: std::collections::HashMap<&str, &str> = generated
        .module_headers
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let mut obj_files = Vec::with_capacity(generated.units.len());
    let mut dirty_units: Vec<(usize, PathBuf, PathBuf)> = Vec::new();
    for (idx, unit) in generated.units.iter().enumerate() {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        let unit_hdr_hash = header_filter.hash_for_unit(&unit.name, &unit.c_source);
        h.update(unit_hdr_hash.as_bytes());
        for line in unit.c_source.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                break;
            }
            if let Some(hdr) = trimmed
                .strip_prefix("#include \"")
                .and_then(|s| s.strip_suffix('"'))
                && let Some(content) = mod_hdr_map.get(hdr)
            {
                h.update(hdr.as_bytes());
                h.update(content.as_bytes());
            }
        }
        h.update(unit.c_source.as_bytes());
        let tu_hash = hex_digest(h);
        let obj_path = obj_cache_dir.join(format!("{}-{}.{}", unit.name, &tu_hash[..16], obj_ext));
        if obj_path.is_file() {
            touch_mtime(&obj_path);
        } else {
            let c_path = build_tmp_dir.join(format!("{}_{}.c", idx, unit.name));
            fs::write(&c_path, &unit.c_source)
                .map_err(|e| format!("Failed to write {}: {}", c_path.display(), e))?;
            dirty_units.push((idx, c_path, obj_path.clone()));
        }
        obj_files.push(obj_path);
    }

    if !dirty_units.is_empty() {
        compile_dirty_units(
            &dirty_units,
            &obj_cache_dir,
            &build_tmp_dir,
            runtime_dir,
            &compiler,
            compiler_kind,
            pch_artifact.as_ref(),
            opts.release,
            false,
            obj_ext,
            build_seq,
            true,
        )?;
    }

    let mut link_cmd = build_c_link_command(&CLinkSpec {
        compiler: &compiler,
        kind: compiler_kind,
        obj_files: &obj_files,
        bin_file: &bin_file,
        runtime_dir,
        release: opts.release,
        debug_info: false,
        is_windows: cfg!(windows),
        link_items: &link_items,
    });
    let _link_permit = acquire_cc_permit();
    let out = link_cmd
        .output()
        .map_err(|e| format!("Failed to invoke C linker '{}': {}", compiler.display(), e))?;
    if !out.status.success() {
        let _ = fs::remove_file(&bin_file);
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(format!(
            "C linking failed ({}):\n{}",
            compiler.display(),
            stderr
        ));
    }

    let final_bin = if let Some((target_bin, ok_marker)) = cache_target {
        if fs::rename(&bin_file, &target_bin).is_ok() {
            let _ = fs::write(&ok_marker, b"");
            if let Some(cache_dir) = opts.cache_dir
                && let Some(entry_id) = entry_cache_id.as_ref()
                && let Some(key) = cache_key_for_deps.as_ref()
            {
                write_preparse_cache_deps(
                    cache_dir,
                    entry_id,
                    key,
                    &source_map,
                    &embedded_files,
                    opts.release,
                    cfg!(windows),
                );
            }
            target_bin
        } else {
            bin_file
        }
    } else if let Some(target_bin) = atomic_out {
        if fs::rename(&bin_file, &target_bin).is_ok() {
            target_bin
        } else {
            bin_file
        }
    } else {
        bin_file
    };

    Ok(final_bin)
}

pub fn compile_file(opts: CompileOptions) -> Result<(), String> {
    compile_and_capture(opts).map(|_| ())
}

pub fn compile_and_capture(opts: CompileOptions) -> Result<String, String> {
    let exe_suffix = std::env::consts::EXE_SUFFIX;
    let entry_cache_id = opts
        .cache_dir
        .filter(|_| !opts.check_only && !opts.is_lib)
        .map(|_| {
            compute_entry_cache_id(
                opts.file_path,
                opts.release,
                cfg!(windows),
                opts.dependencies,
                opts.workspace_root,
            )
        });
    if let (Some(cache_dir), Some(entry_id)) = (opts.cache_dir, entry_cache_id.as_ref())
        && let Some(cached_bin) =
            try_preparse_cache_hit(cache_dir, entry_id, opts.release, cfg!(windows), exe_suffix)
    {
        if opts.run {
            return run_compiled_binary(&cached_bin, opts.run_args, opts.capture_output);
        }
        return Ok(String::new());
    }

    let empty_overrides = std::collections::HashMap::new();
    let (ast, source_map, diags, effective_is_lib) =
        if opts.check_only && opts.check_target_file.is_some() {
            let ctx = analyze_file_in_context(
                opts.file_path,
                &empty_overrides,
                opts.dependencies,
                opts.workspace_root,
            )?;
            (
                ctx.program,
                ctx.source_map,
                ctx.diagnostics,
                opts.is_lib || ctx.is_lib,
            )
        } else {
            let (ast, source_map, diags) =
                analyze_workspace(opts.file_path, &empty_overrides, opts.dependencies)?;
            (ast, source_map, diags, opts.is_lib)
        };

    if !diags.is_empty() {
        if !opts.capture_output {
            let mut reporter = pace_errors::Reporter::new();
            for diag in diags {
                reporter.report(diag);
            }
            if opts.apply_fixes {
                let summary = reporter.apply_fixes(&source_map);
                if !opts.json_diagnostics && summary.fixes_applied > 0 {
                    eprintln!(
                        "Applied {} fix(es) across {} file(s).",
                        summary.fixes_applied, summary.files_modified
                    );
                }
            }
            if opts.json_diagnostics {
                println!("{}", reporter.to_json(&source_map));
            } else {
                reporter.emit_all(&source_map);
            }
        }
        return Err("Compilation failed due to syntax errors".to_string());
    }

    let has_includes = source_map_may_have_includes(&source_map);
    let mut cache_key = opts
        .cache_dir
        .filter(|_| !opts.check_only && !effective_is_lib && !has_includes)
        .map(|_| compute_compile_cache_key(&source_map, opts.release, cfg!(windows)));
    if let (Some(cache_dir), Some(key)) = (opts.cache_dir, cache_key.as_ref()) {
        let cached_bin = cache_dir.join(format!("{}{}", key, exe_suffix));
        let ok_marker = cache_dir.join(format!("{}.ok", key));
        if cached_bin.is_file() && ok_marker.is_file() {
            if let Some(entry_id) = entry_cache_id.as_ref() {
                write_preparse_cache_deps(
                    cache_dir,
                    entry_id,
                    key,
                    &source_map,
                    &[],
                    opts.release,
                    cfg!(windows),
                );
            }
            if opts.run {
                return run_compiled_binary(&cached_bin, opts.run_args, opts.capture_output);
            }
            return Ok(String::new());
        }
    }

    // 2. Lower to HIR
    let mut lowerer = LoweringContext::new();
    let mut hir = lowerer.lower_program(ast)?;

    // 3. Typecheck
    let mut tc = TypeChecker::new();
    tc.is_lib = effective_is_lib;
    tc.allow_missing_main = opts.allow_missing_main;
    let embedded_files =
        crate::includes::resolve_compile_time_includes(&mut hir, &source_map, &mut tc.reporter);
    if tc.reporter.has_errors() {
        if !opts.capture_output {
            if opts.json_diagnostics {
                println!("{}", tc.reporter.to_json(&source_map));
            } else {
                tc.reporter.emit_all(&source_map);
            }
        }
        return Err("Compilation failed due to include errors".to_string());
    }
    if has_includes && !opts.check_only && !effective_is_lib && opts.cache_dir.is_some() {
        cache_key = Some(compute_compile_cache_key_with_embedded(
            &source_map,
            &embedded_files,
            opts.release,
            cfg!(windows),
        ));
    }
    hir.resolve_traits(&mut tc.reporter);
    let target_file_id = opts
        .check_target_file
        .and_then(|target| find_file_id_in_source_map(&source_map, target));
    if let Err(e) = tc.check_program(&hir) {
        if !opts.capture_output {
            if !tc.reporter.has_errors() {
                tc.reporter.report(pace_errors::Diagnostic::error(e));
            }
            tc.reporter.diagnostics.retain(|d| {
                !is_external_or_stdlib_warning(d, &source_map, opts.workspace_root, target_file_id)
            });
            if opts.apply_fixes {
                let summary = tc.reporter.apply_fixes(&source_map);
                if !opts.json_diagnostics && summary.fixes_applied > 0 {
                    eprintln!(
                        "Applied {} fix(es) across {} file(s).",
                        summary.fixes_applied, summary.files_modified
                    );
                }
            }
            if opts.json_diagnostics {
                println!("{}", tc.reporter.to_json(&source_map));
            } else {
                tc.reporter.emit_all(&source_map);
            }
        }
        return Err("Compilation failed due to type errors.".to_string());
    }

    tc.reporter.diagnostics.retain(|d| {
        !is_external_or_stdlib_warning(d, &source_map, opts.workspace_root, target_file_id)
    });
    if !opts.capture_output && opts.apply_fixes {
        let summary = tc.reporter.apply_fixes(&source_map);
        if !opts.json_diagnostics && summary.fixes_applied > 0 {
            eprintln!(
                "Applied {} fix(es) across {} file(s).",
                summary.fixes_applied, summary.files_modified
            );
        }
    }
    let had_warnings = !tc.reporter.diagnostics.is_empty();
    if !opts.capture_output {
        if opts.json_diagnostics {
            if had_warnings || opts.check_only {
                println!("{}", tc.reporter.to_json(&source_map));
            }
        } else {
            tc.reporter.emit_all(&source_map);
        }
    }
    if tc.reporter.has_errors() {
        return Err("Compilation failed due to type errors.".to_string());
    }

    if opts.check_only {
        if !opts.json_diagnostics {
            println!("Check finished successfully.");
        }
        return Ok(String::new());
    }

    if opts.is_lib {
        if opts.json_diagnostics {
            if !had_warnings && !opts.capture_output {
                println!("[]");
            }
        } else {
            println!("Library built successfully.");
        }
        return Ok(String::new());
    }

    // 4. Build MIR
    let pkg_version = find_enclosing_package(opts.file_path)
        .and_then(|(_, pkg_dir)| read_package_version(&pkg_dir.join("pace.toml")))
        .or_else(|| std::env::var("PACE_PKG_VERSION").ok());
    let mut mir = MirBuilder::build_program_with_package_version(&hir, &mut tc, pkg_version);

    // 4.5 Optimize MIR
    pace_mir::opt::optimize_program(&mut mir);

    // 5. Generate C Code
    let mut codegen = CGenerator::new();

    fs::create_dir_all(opts.output_dir)
        .map_err(|e| format!("Failed to create output dir: {}", e))?;
    if opts.emit_c {
        let c_code = codegen.generate(&mir);
        let c_file = opts.output_dir.join(format!("{}.c", opts.output_name));
        fs::write(&c_file, c_code).map_err(|e| format!("Failed to write C file: {}", e))?;
        if !opts.json_diagnostics {
            println!("Emitted C to {}", c_file.display());
        } else if !had_warnings && !opts.capture_output {
            println!("[]");
        }
        return Ok(String::new());
    }

    let generated = codegen.generate_modules(&mir, Some(&source_map));

    struct TempBuildDirGuard(std::path::PathBuf);
    impl Drop for TempBuildDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    static NEXT_BUILD_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let build_seq = NEXT_BUILD_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let build_tmp_dir = pace_temp_dir(&format!(
        "pace-build-{}-{}-{}",
        opts.output_name,
        std::process::id(),
        build_seq
    ));
    let _ = fs::remove_dir_all(&build_tmp_dir);
    fs::create_dir_all(&build_tmp_dir)
        .map_err(|e| format!("Failed to create temp build dir: {}", e))?;
    let _build_tmp_guard = TempBuildDirGuard(build_tmp_dir.clone());
    fs::write(build_tmp_dir.join("pace_program.h"), &generated.header)
        .map_err(|e| format!("Failed to write pace_program.h: {}", e))?;
    for (hdr_name, hdr_src) in &generated.module_headers {
        fs::write(build_tmp_dir.join(hdr_name), hdr_src)
            .map_err(|e| format!("Failed to write {}: {}", hdr_name, e))?;
    }

    let cache_key_for_deps = cache_key.clone();
    let (bin_file, cache_target, atomic_out) =
        if let (Some(cache_dir), Some(key)) = (opts.cache_dir, cache_key) {
            fs::create_dir_all(cache_dir)
                .map_err(|e| format!("Failed to create test cache dir: {}", e))?;
            let final_bin = cache_dir.join(format!("{}{}", key, exe_suffix));
            let tmp_bin = cache_dir.join(format!(
                "{}.tmp.{}.{}{}",
                key,
                std::process::id(),
                build_seq,
                exe_suffix
            ));
            (
                tmp_bin,
                Some((
                    final_bin,
                    cache_dir.join(format!("{}.ok", key)),
                    had_warnings,
                )),
                None,
            )
        } else {
            let final_bin = opts
                .output_dir
                .join(format!("{}{}", opts.output_name, exe_suffix));
            let tmp_bin = opts.output_dir.join(format!(
                "{}.tmp.{}.{}{}",
                opts.output_name,
                std::process::id(),
                build_seq,
                exe_suffix
            ));
            (tmp_bin, None, Some(final_bin))
        };

    let runtime_dir = shared_runtime_dir()?;
    let (compiler, compiler_kind) = resolve_c_compiler_for(opts.release)?;
    let link_libs = resolve_relative_link_libs(&hir, &source_map, &mir.link_libs);

    let link_items = resolve_link_items(&link_libs)?;
    let pch_artifact = ensure_runtime_pch(&compiler, compiler_kind, runtime_dir, opts.release);

    let obj_cache_dir = opts
        .cache_dir
        .map(|d| d.join("tu_objs"))
        .unwrap_or_else(|| pace_cache_root().join("build").join("tu_objs"));
    fs::create_dir_all(&obj_cache_dir)
        .map_err(|e| format!("Failed to create object cache dir: {}", e))?;

    let header_filter = UnitHeaderHasher::new(&generated.header, &compiler, opts.release);

    let obj_ext = if matches!(compiler_kind, CompilerKind::Msvc) {
        "obj"
    } else {
        "o"
    };

    let mod_hdr_map: std::collections::HashMap<&str, &str> = generated
        .module_headers
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let mut obj_files = Vec::with_capacity(generated.units.len());
    let mut dirty_units: Vec<(usize, PathBuf, PathBuf)> = Vec::new();
    for (idx, unit) in generated.units.iter().enumerate() {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        let unit_hdr_hash = header_filter.hash_for_unit(&unit.name, &unit.c_source);
        h.update(unit_hdr_hash.as_bytes());
        for line in unit.c_source.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                break;
            }
            if let Some(hdr) = trimmed
                .strip_prefix("#include \"")
                .and_then(|s| s.strip_suffix('"'))
                && let Some(content) = mod_hdr_map.get(hdr)
            {
                h.update(hdr.as_bytes());
                h.update(content.as_bytes());
            }
        }
        h.update(unit.c_source.as_bytes());
        let tu_hash = hex_digest(h);
        let obj_path = obj_cache_dir.join(format!("{}-{}.{}", unit.name, &tu_hash[..16], obj_ext));
        if obj_path.is_file() {
            touch_mtime(&obj_path);
        } else {
            let c_path = build_tmp_dir.join(format!("{}_{}.c", idx, unit.name));
            fs::write(&c_path, &unit.c_source)
                .map_err(|e| format!("Failed to write {}: {}", c_path.display(), e))?;
            dirty_units.push((idx, c_path, obj_path.clone()));
        }
        obj_files.push(obj_path);
    }

    let debug_info = !opts.release && !opts.capture_output;
    if !dirty_units.is_empty() {
        compile_dirty_units(
            &dirty_units,
            &obj_cache_dir,
            &build_tmp_dir,
            runtime_dir,
            &compiler,
            compiler_kind,
            pch_artifact.as_ref(),
            opts.release,
            debug_info,
            obj_ext,
            build_seq,
            opts.capture_output,
        )?;
        prune_dir_lru_throttled(&obj_cache_dir, 1024, 512 * 1024 * 1024, false, None);
    }

    let mut link_cmd = build_c_link_command(&CLinkSpec {
        compiler: &compiler,
        kind: compiler_kind,
        obj_files: &obj_files,
        bin_file: &bin_file,
        runtime_dir,
        release: opts.release,
        debug_info,
        is_windows: cfg!(windows),
        link_items: &link_items,
    });
    let _link_permit = acquire_cc_permit();
    if opts.capture_output {
        let out = link_cmd
            .output()
            .map_err(|e| format!("Failed to invoke C linker '{}': {}", compiler.display(), e))?;
        if !out.status.success() {
            let _ = fs::remove_file(&bin_file);
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let combined = match (stdout.is_empty(), stderr.is_empty()) {
                (true, true) => String::new(),
                (false, true) => stdout,
                (true, false) => stderr,
                (false, false) => format!("{}\n{}", stdout, stderr),
            };
            return Err(if combined.is_empty() {
                format!("C linking failed ({})", compiler.display())
            } else {
                format!("C linking failed ({}):\n{}", compiler.display(), combined)
            });
        }
    } else {
        let status = link_cmd
            .status()
            .map_err(|e| format!("Failed to invoke C linker '{}': {}", compiler.display(), e))?;

        if !status.success() {
            let _ = fs::remove_file(&bin_file);
            return Err(format!("C linking failed ({})", compiler.display()));
        }
    }

    let final_bin = if let Some((target_bin, ok_marker, _has_warn)) = cache_target {
        if fs::rename(&bin_file, &target_bin).is_ok() {
            let _ = fs::write(&ok_marker, b"");
            if let Some(cache_dir) = opts.cache_dir
                && let Some(entry_id) = entry_cache_id.as_ref()
                && let Some(key) = cache_key_for_deps.as_ref()
            {
                write_preparse_cache_deps(
                    cache_dir,
                    entry_id,
                    key,
                    &source_map,
                    &embedded_files,
                    opts.release,
                    cfg!(windows),
                );
            }
            target_bin
        } else {
            bin_file
        }
    } else if let Some(target_bin) = atomic_out {
        if fs::rename(&bin_file, &target_bin).is_ok() {
            target_bin
        } else {
            bin_file
        }
    } else {
        bin_file
    };

    if !opts.run {
        if opts.json_diagnostics {
            if !had_warnings && !opts.capture_output {
                println!("[]");
            }
        } else {
            let file_name = opts
                .file_path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy();
            let display_bin = if let Ok(cwd) = std::env::current_dir()
                && let Ok(rel) = final_bin.strip_prefix(&cwd)
            {
                rel.to_path_buf()
            } else if final_bin.starts_with(std::env::temp_dir())
                && let Some(name) = final_bin.file_name()
            {
                PathBuf::from(name)
            } else {
                final_bin.clone()
            };
            println!("build {} into {}", file_name, display_bin.display());
        }
    }

    let result = if opts.run {
        run_compiled_binary(&final_bin, opts.run_args, opts.capture_output)
    } else {
        Ok(String::new())
    };

    if let Some(cache_dir) = opts.cache_dir
        && !opts.check_only
        && !effective_is_lib
    {
        prune_dir_lru_throttled(cache_dir, 256, 512 * 1024 * 1024, true, Some(&final_bin));
    }

    result
}

/// Extracts all numeric HIR type IDs referenced in Pace-generated C symbols
/// (`pace_<N>`, `struct_<N>`, `enum_<N>`, `dyn_<N>`) inside `text`.
fn extract_pace_type_ids(text: &str, out: &mut std::collections::HashSet<u32>) {
    const PREFIXES: &[&str] = &["pace_", "struct_", "enum_", "dyn_"];
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    while i < len {
        let mut matched_end = None;
        for p in PREFIXES {
            let pb = p.as_bytes();
            if i + pb.len() < len
                && &bytes[i..i + pb.len()] == pb
                && bytes[i + pb.len()].is_ascii_digit()
            {
                matched_end = Some(i + pb.len());
                break;
            }
        }
        if let Some(start) = matched_end {
            let mut end = start;
            while end < len && bytes[end].is_ascii_digit() {
                end += 1;
            }
            if let Ok(id) = text[start..end].parse::<u32>() {
                out.insert(id);
            }
            i = end;
        } else {
            i += 1;
        }
    }
}

/// Computes per-unit header hashes from `pace_program.h` using the transitive
/// closure of `pace_<id>` types referenced by each translation unit, so changes
/// to unrelated user/test modules do not invalidate cached `.o` files.
pub(crate) struct UnitHeaderHasher<'a> {
    base_hash: sha2::Sha256,
    full_hash: String,
    /// `(chunk_text, chunk_hash_ids, is_always_included)`
    chunks: Vec<(&'a str, std::collections::HashSet<u32>, bool)>,
    id_to_chunks: std::collections::HashMap<u32, Vec<usize>>,
}

impl<'a> UnitHeaderHasher<'a> {
    pub(crate) fn new(header: &'a str, compiler: &Path, release: bool) -> Self {
        use sha2::{Digest, Sha256};
        let mut base_hash = Sha256::new();
        base_hash.update(toolchain_cache_prefix().as_bytes());
        base_hash.update(compiler.to_string_lossy().as_bytes());
        base_hash.update([if release { 1u8 } else { 0u8 }]);
        if let Ok(cflags) = std::env::var("CFLAGS") {
            base_hash.update(cflags.as_bytes());
        }
        let mut full = base_hash.clone();
        full.update(header.as_bytes());
        let full_hash = hex_digest(full);

        // Split header into top-level brace-balanced chunks.
        let mut chunks: Vec<(&'a str, std::collections::HashSet<u32>, bool)> = Vec::new();
        let mut id_to_chunks: std::collections::HashMap<u32, Vec<usize>> =
            std::collections::HashMap::new();

        let mut chunk_start = 0usize;
        let mut brace_depth = 0i32;
        let mut offset = 0usize;
        for line in header.split_inclusive('\n') {
            for ch in line.bytes() {
                if ch == b'{' {
                    brace_depth += 1;
                } else if ch == b'}' {
                    brace_depth -= 1;
                }
            }
            offset += line.len();
            if brace_depth <= 0 {
                brace_depth = 0;
                let text = &header[chunk_start..offset];
                chunk_start = offset;
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let mut ids = std::collections::HashSet::new();
                extract_pace_type_ids(trimmed, &mut ids);
                // Always include preprocessor directives and runtime-only declarations
                // that don't reference any module-specific HIR type ID.
                let is_preamble = trimmed.starts_with('#') || ids.is_empty();
                let is_closure_env = trimmed.starts_with("struct __Env_");
                let is_fixed_rt_helper = trimmed.starts_with("void* pace_make_dyn_trait(")
                    || trimmed.starts_with("const void* pace_trait_vtable_lookup(")
                    || trimmed.starts_with("void* pace_any_to_dyn(");
                let is_extern_decl = trimmed.starts_with("extern ");
                let is_fn_proto = is_preamble
                    && !is_fixed_rt_helper
                    && !trimmed.starts_with('#')
                    && !trimmed.starts_with("typedef ")
                    && !trimmed.starts_with("struct ")
                    && !trimmed.starts_with("static ")
                    && !trimmed.starts_with("/*")
                    && trimmed.ends_with(");");
                let idx = chunks.len();
                if !is_preamble {
                    for &id in &ids {
                        id_to_chunks.entry(id).or_default().push(idx);
                    }
                }
                chunks.push((
                    text,
                    ids,
                    is_preamble && !is_fn_proto && !is_extern_decl && !is_closure_env,
                ));
            }
        }
        if chunk_start < header.len() {
            let text = &header[chunk_start..];
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                let mut ids = std::collections::HashSet::new();
                extract_pace_type_ids(trimmed, &mut ids);
                let is_preamble = trimmed.starts_with('#') || ids.is_empty();
                let idx = chunks.len();
                if !is_preamble {
                    for &id in &ids {
                        id_to_chunks.entry(id).or_default().push(idx);
                    }
                }
                chunks.push((text, ids, is_preamble));
            }
        }

        Self {
            base_hash,
            full_hash,
            chunks,
            id_to_chunks,
        }
    }

    pub(crate) fn hash_for_unit(&self, unit_name: &str, c_source: &str) -> String {
        use sha2::Digest;
        if unit_name == "__entry" {
            return self.full_hash.clone();
        }
        let mut needed_ids = std::collections::HashSet::new();
        extract_pace_type_ids(c_source, &mut needed_ids);

        let mut included = vec![false; self.chunks.len()];
        let mut stack: Vec<u32> = needed_ids.iter().copied().collect();
        while let Some(id) = stack.pop() {
            if let Some(chunk_idxs) = self.id_to_chunks.get(&id) {
                for &ci in chunk_idxs {
                    if !included[ci] {
                        included[ci] = true;
                        for &other_id in &self.chunks[ci].1 {
                            if needed_ids.insert(other_id) {
                                stack.push(other_id);
                            }
                        }
                    }
                }
            }
        }

        let mut h = self.base_hash.clone();
        for (ci, (text, _, always)) in self.chunks.iter().enumerate() {
            if *always || included[ci] {
                h.update(text.as_bytes());
            }
        }
        hex_digest(h)
    }
}

struct TuSingleflightGuard {
    map: &'static std::sync::Mutex<
        std::collections::HashMap<
            PathBuf,
            std::sync::Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
        >,
    >,
    key: PathBuf,
    state: std::sync::Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
}

impl Drop for TuSingleflightGuard {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.state;
        let mut done = lock.lock().unwrap_or_else(|e| e.into_inner());
        *done = true;
        cvar.notify_all();
        drop(done);
        let mut m = self.map.lock().unwrap_or_else(|e| e.into_inner());
        m.remove(&self.key);
    }
}

/// Acquires singleflight ownership for compiling `obj_path`.
/// Returns `Some(guard)` if this caller must compile it, or `None` if another
/// thread finished compiling it and `obj_path` now exists on disk.
fn acquire_tu_singleflight(obj_path: &Path) -> Option<TuSingleflightGuard> {
    type SfEntry = std::sync::Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>;
    static TU_FLIGHT: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<PathBuf, SfEntry>>,
    > = std::sync::OnceLock::new();
    let map = TU_FLIGHT.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()));

    loop {
        if obj_path.is_file() {
            touch_mtime(obj_path);
            return None;
        }
        let existing = {
            let mut m = map.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(entry) = m.get(obj_path) {
                Some(entry.clone())
            } else {
                let entry =
                    std::sync::Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
                m.insert(obj_path.to_path_buf(), entry.clone());
                return Some(TuSingleflightGuard {
                    map,
                    key: obj_path.to_path_buf(),
                    state: entry,
                });
            }
        };
        if let Some(entry) = existing {
            let (lock, cvar) = &*entry;
            let mut done = lock.lock().unwrap_or_else(|e| e.into_inner());
            while !*done {
                done = cvar.wait(done).unwrap_or_else(|e| e.into_inner());
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn compile_dirty_units(
    dirty_units: &[(usize, PathBuf, PathBuf)],
    obj_cache_dir: &Path,
    build_tmp_dir: &Path,
    runtime_dir: &Path,
    compiler: &Path,
    compiler_kind: CompilerKind,
    pch_artifact: Option<&PchArtifact>,
    release: bool,
    debug_info: bool,
    obj_ext: &str,
    build_seq: u64,
    capture_output: bool,
) -> Result<(), String> {
    let max_workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, 16)
        .min(dirty_units.len());
    let next_idx = std::sync::atomic::AtomicUsize::new(0);
    let first_err: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let pid = std::process::id();

    std::thread::scope(|s| {
        for _ in 0..max_workers {
            s.spawn(|| {
                loop {
                    if first_err
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .is_some()
                    {
                        break;
                    }
                    let i = next_idx.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if i >= dirty_units.len() {
                        break;
                    }
                    let (unit_idx, ref c_path, ref obj_path) = dirty_units[i];
                    let Some(_sf_guard) = acquire_tu_singleflight(obj_path) else {
                        continue;
                    };
                    let tmp_obj = obj_cache_dir.join(format!(
                        ".tmp.{}.{}.{}.{}",
                        pid, build_seq, unit_idx, obj_ext
                    ));
                    let mut cmd = build_c_object_command(&CObjectCompileSpec {
                        compiler,
                        kind: compiler_kind,
                        c_file: c_path,
                        obj_file: &tmp_obj,
                        include_dir: build_tmp_dir,
                        runtime_dir,
                        release,
                        debug_info,
                    });
                    if let Some(pch) = pch_artifact {
                        match pch {
                            PchArtifact::GccIncludeDir(dir) => {
                                cmd.arg("-include").arg(dir.join("pace_runtime.h"));
                            }
                            PchArtifact::ClangPchFile(file) => {
                                cmd.arg("-include-pch").arg(file);
                            }
                        }
                    }
                    let _cc_permit = acquire_cc_permit();
                    let res = if capture_output {
                        match cmd.output() {
                            Ok(out) if out.status.success() => Ok(()),
                            Ok(out) => {
                                let _ = fs::remove_file(&tmp_obj);
                                let stderr =
                                    String::from_utf8_lossy(&out.stderr).trim().to_string();
                                let stdout =
                                    String::from_utf8_lossy(&out.stdout).trim().to_string();
                                let combined = match (stdout.is_empty(), stderr.is_empty()) {
                                    (true, true) => String::new(),
                                    (false, true) => stdout,
                                    (true, false) => stderr,
                                    (false, false) => format!("{}\n{}", stdout, stderr),
                                };
                                Err(if combined.is_empty() {
                                    format!("C compilation failed ({})", compiler.display())
                                } else {
                                    format!(
                                        "C compilation failed ({}):\n{}",
                                        compiler.display(),
                                        combined
                                    )
                                })
                            }
                            Err(e) => Err(format!(
                                "Failed to invoke C compiler '{}': {}",
                                compiler.display(),
                                e
                            )),
                        }
                    } else {
                        match cmd.status() {
                            Ok(st) if st.success() => Ok(()),
                            Ok(_) => {
                                let _ = fs::remove_file(&tmp_obj);
                                Err(format!("C compilation failed ({})", compiler.display()))
                            }
                            Err(e) => Err(format!(
                                "Failed to invoke C compiler '{}': {}",
                                compiler.display(),
                                e
                            )),
                        }
                    };
                    match res {
                        Ok(()) => {
                            if let Err(e) = fs::rename(&tmp_obj, obj_path) {
                                let _ = fs::remove_file(&tmp_obj);
                                if !obj_path.is_file() {
                                    let mut guard =
                                        first_err.lock().unwrap_or_else(|e| e.into_inner());
                                    if guard.is_none() {
                                        *guard = Some(format!(
                                            "Failed to store cached object {}: {}",
                                            obj_path.display(),
                                            e
                                        ));
                                    }
                                }
                            }
                        }
                        Err(err) => {
                            let mut guard = first_err.lock().unwrap_or_else(|e| e.into_inner());
                            if guard.is_none() {
                                *guard = Some(err);
                            }
                        }
                    }
                }
            });
        }
    });

    if let Some(err) = first_err.into_inner().unwrap_or_else(|e| e.into_inner()) {
        return Err(err);
    }
    Ok(())
}

struct CcPermit {
    state: &'static (std::sync::Mutex<usize>, std::sync::Condvar),
}

impl Drop for CcPermit {
    fn drop(&mut self) {
        let (lock, cvar) = self.state;
        let mut avail = lock.lock().unwrap_or_else(|e| e.into_inner());
        *avail += 1;
        cvar.notify_one();
    }
}

fn acquire_cc_permit() -> CcPermit {
    static CC_SEM: std::sync::OnceLock<(std::sync::Mutex<usize>, std::sync::Condvar)> =
        std::sync::OnceLock::new();
    let state = CC_SEM.get_or_init(|| {
        let limit = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .clamp(1, 16);
        (std::sync::Mutex::new(limit), std::sync::Condvar::new())
    });
    let (lock, cvar) = state;
    let mut avail = lock.lock().unwrap_or_else(|e| e.into_inner());
    while *avail == 0 {
        avail = cvar.wait(avail).unwrap_or_else(|e| e.into_inner());
    }
    *avail -= 1;
    CcPermit { state }
}
