use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const RUNTIME_LIB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/libpace_rt.a"));
const RUNTIME_HEADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/pace_runtime.h"));

use pace_codegen::CGenerator;
use pace_hir::LoweringContext;
use pace_lexer::Lexer;
use pace_mir::MirBuilder;
use pace_parser::Parser;
use pace_ty::TypeChecker;

#[derive(Debug, Default)]
struct DependencyGraph {
    edges: std::collections::HashMap<String, Vec<String>>,
}

impl DependencyGraph {
    fn add_edge(&mut self, from: String, to: String) {
        self.edges.entry(from).or_default().push(to);
    }

    fn topological_sort(&self, modules: &[String]) -> Result<Vec<String>, String> {
        let mut order = Vec::new();
        let mut visited = std::collections::HashSet::new();
        let mut temp_mark = std::collections::HashSet::new();

        fn visit(
            node: &str,
            edges: &std::collections::HashMap<String, Vec<String>>,
            visited: &mut std::collections::HashSet<String>,
            temp_mark: &mut std::collections::HashSet<String>,
            order: &mut Vec<String>,
        ) -> Result<(), String> {
            if temp_mark.contains(node) {
                return Err(format!(
                    "Circular dependency detected involving module '{}'",
                    node
                ));
            }
            if !visited.contains(node) {
                temp_mark.insert(node.to_string());
                if let Some(deps) = edges.get(node) {
                    for dep in deps {
                        visit(dep, edges, visited, temp_mark, order)?;
                    }
                }
                temp_mark.remove(node);
                visited.insert(node.to_string());
                order.push(node.to_string());
            }
            Ok(())
        }

        // Sort the input modules to ensure deterministic traversal when there are multiple disconnected components
        let mut sorted_modules = modules.to_vec();
        sorted_modules.sort();

        for node in &sorted_modules {
            if !visited.contains(node) {
                visit(node, &self.edges, &mut visited, &mut temp_mark, &mut order)?;
            }
        }
        Ok(order)
    }
}

/// Sanitizes a file stem or module name into a valid C identifier.
/// Replaces any characters that are not ASCII alphanumeric or '_' with '_',
/// and prepends an '_' if the identifier begins with an ASCII digit.
pub fn sanitize_module_name(name: &str) -> String {
    let mut sanitized = String::with_capacity(name.len());
    for (i, c) in name.chars().enumerate() {
        if c.is_ascii_alphanumeric() || c == '_' {
            if i == 0 && c.is_ascii_digit() {
                sanitized.push('_');
            }
            sanitized.push(c);
        } else {
            sanitized.push('_');
        }
    }
    if sanitized.is_empty() {
        "unknown".to_string()
    } else {
        sanitized
    }
}

#[allow(clippy::too_many_arguments)]
fn get_virtual_stdlib_module(name: &str) -> Option<&'static str> {
    match name {
        "io" => Some(include_str!("../std/io.pace")),
        "math" => Some(include_str!("../std/math.pace")),
        "os" => Some(include_str!("../std/os.pace")),
        "env" => Some(include_str!("../std/env.pace")),
        "process" => Some(include_str!("../std/process.pace")),
        "time" => Some(include_str!("../std/time.pace")),
        "test" => Some(include_str!("../std/test.pace")),
        _ => None,
    }
}

fn parse_file_and_imports(
    file_path: &Path,
    module_name_opt: Option<String>,
    current_pkg: Option<&str>,
    visited: &mut std::collections::HashMap<PathBuf, String>,
    modules: &mut std::collections::HashMap<pace_span::Symbol, pace_ast::Module>,
    deps: &mut DependencyGraph,
    dependencies: &std::collections::HashMap<String, PathBuf>,
    source_map: &mut pace_span::SourceMap,
    overrides: &std::collections::HashMap<PathBuf, String>,
    all_diags: &mut Vec<pace_errors::Diagnostic>,
) -> Result<String, String> {
    let canonical = file_path
        .canonicalize()
        .unwrap_or_else(|_| file_path.to_path_buf());
    if let Some(existing_mod) = visited.get(&canonical) {
        return Ok(existing_mod.clone());
    }

    let virtual_name = file_path
        .to_str()
        .and_then(|s| s.strip_prefix("__pace_std__/"))
        .and_then(|s| s.strip_suffix(".pace"));

    let source = if let Some(vname) = virtual_name {
        get_virtual_stdlib_module(vname)
            .ok_or_else(|| format!("Unknown virtual stdlib module: {}", vname))?
            .to_string()
    } else if let Some(text) = overrides
        .get(file_path)
        .or_else(|| overrides.get(&canonical))
    {
        text.clone()
    } else {
        fs::read_to_string(file_path)
            .map_err(|e| format!("Failed to read {}: {}", file_path.display(), e))?
    };
    let file_id = source_map.add_file(file_path.display().to_string(), source.clone());
    let lexer = Lexer::new(&source, file_id);
    let mut parser = Parser::new(lexer);

    let (mut ast, diags, comments) = parser.parse_program();
    all_diags.extend(diags);

    if virtual_name.is_none()
        && file_path
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|n| n.ends_with(".test.pace"))
    {
        let already_imports_test = ast.iter().any(|d| {
            matches!(d, pace_ast::Decl::Import { path, .. } if path.len() == 1 && path[0].name == "test")
        });
        if !already_imports_test {
            ast.insert(
                0,
                pace_ast::Decl::Import {
                    path: vec![pace_ast::Ident {
                        name: pace_span::intern("test"),
                        span: pace_span::Span::DUMMY,
                    }],
                    alias: None,
                    span: pace_span::Span::DUMMY,
                },
            );
        }
    }

    let mut module_decls = Vec::new();
    let raw_module_name = module_name_opt.unwrap_or_else(|| {
        file_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown")
            .to_string()
    });
    let module_name = sanitize_module_name(&raw_module_name);
    visited.insert(canonical, module_name.clone());


    for decl in ast {
        module_decls.push(decl.clone());

        if let pace_ast::Decl::Import { path, .. } = &decl {
            let first_ident = &path[0].name;

            // Try to resolve locally relative to current file
            let mut import_path = file_path
                .parent()
                .ok_or_else(|| format!("Invalid file path: {:?}", file_path))?
                .to_path_buf();
            for (i, ident) in path.iter().enumerate() {
                if i == path.len() - 1 {
                    import_path.push(format!("{}.pace", ident.name));
                } else {
                    import_path.push(ident.name);
                }
            }
            if !import_path.exists() {
                let mut lib_fallback = file_path
                    .parent()
                    .ok_or_else(|| format!("Invalid file path: {:?}", file_path))?
                    .to_path_buf();
                for ident in path.iter() {
                    lib_fallback.push(ident.name);
                }
                lib_fallback.push("lib.pace");
                if lib_fallback.exists() {
                    import_path = lib_fallback;
                }
            }

            let mut target_pkg: Option<String> = None;
            if !import_path.exists()
                && let Some(pkg_path) = dependencies.get(&first_ident.to_string())
            {
                target_pkg = Some(first_ident.to_string());
                let mut resolved_path = pkg_path.join("src");
                for (i, ident) in path.iter().skip(1).enumerate() {
                    if i == path.len() - 2 {
                        resolved_path.push(format!("{}.pace", ident.name));
                    } else {
                        resolved_path.push(ident.name);
                    }
                }
                if path.len() == 1 {
                    resolved_path.push("lib.pace");
                } else if !resolved_path.exists() {
                    let mut sub_lib = pkg_path.join("src");
                    for ident in path.iter().skip(1) {
                        sub_lib.push(ident.name);
                    }
                    sub_lib.push("lib.pace");
                    if sub_lib.exists() {
                        resolved_path = sub_lib;
                    }
                }
                import_path = resolved_path;
            }

            let mut is_stdlib_import = false;
            if !import_path.exists()
                && path.len() == 1
                && get_virtual_stdlib_module(first_ident.as_str()).is_some()
            {
                import_path = PathBuf::from(format!("__pace_std__/{}.pace", first_ident));
                is_stdlib_import = true;
            } else if !import_path.exists() {
                return Err(format!(
                    "Could not resolve import {:?} (tried {})",
                    path.iter()
                        .map(|i| i.name.as_str())
                        .collect::<Vec<_>>()
                        .join("."),
                    import_path.display()
                ));
            }

            let base_imported_name = path
                .iter()
                .map(|i| i.name.as_str())
                .collect::<Vec<_>>()
                .join("_");
            let next_pkg: Option<&str> = if is_stdlib_import {
                None
            } else if target_pkg.is_some() {
                target_pkg.as_deref()
            } else {
                current_pkg
            };
            let imported_module_name = if target_pkg.is_none()
                && !is_stdlib_import
                && let Some(pkg) = current_pkg
            {
                format!("{}__{}", pkg, base_imported_name)
            } else {
                base_imported_name.clone()
            };

            let actual_imported_mod = parse_file_and_imports(
                &import_path,
                Some(imported_module_name.clone()),
                next_pkg,
                visited,
                modules,
                deps,
                dependencies,
                source_map,
                overrides,
                all_diags,
            )?;
            deps.add_edge(module_name.clone(), actual_imported_mod.clone());
            if actual_imported_mod != base_imported_name
                && let Some(pace_ast::Decl::Import { path, .. }) = module_decls.last_mut()
            {
                let span = path.first().map(|i| i.span).unwrap_or(pace_span::Span::DUMMY);
                *path = vec![pace_ast::Ident {
                    name: pace_span::intern(&actual_imported_mod),
                    span,
                }];
            }
        }
    }

    modules.insert(
        pace_span::intern(&module_name),
        pace_ast::Module {
            name: pace_span::intern(&module_name),
            file_id,
            declarations: module_decls,
            comments,
        },
    );

    Ok(module_name)
}

pub fn analyze_workspace(
    file_path: &Path,
    overrides: &std::collections::HashMap<PathBuf, String>,
    dependencies: &std::collections::HashMap<String, PathBuf>,
) -> Result<
    (
        pace_ast::Program,
        pace_span::SourceMap,
        Vec<pace_errors::Diagnostic>,
    ),
    String,
> {
    if !file_path.exists() && !overrides.contains_key(file_path) {
        return Err(format!("File not found: {}", file_path.display()));
    }

    let mut visited = std::collections::HashMap::new();
    let mut modules = std::collections::HashMap::<pace_span::Symbol, pace_ast::Module>::new();
    let mut source_map = pace_span::SourceMap::new();
    let mut deps = DependencyGraph::default();
    let mut all_diags = Vec::new();

    parse_file_and_imports(
        file_path,
        None,
        None,
        &mut visited,
        &mut modules,
        &mut deps,
        dependencies,
        &mut source_map,
        overrides,
        &mut all_diags,
    )?;

    let module_names: Vec<pace_span::Symbol> = modules.keys().cloned().collect();
    let module_names_str: Vec<String> = module_names.iter().map(|n| n.to_string()).collect();
    let module_order_str = deps.topological_sort(&module_names_str)?;
    let module_order: Vec<pace_span::Symbol> = module_order_str
        .into_iter()
        .map(|s| pace_span::intern(&s))
        .collect();

    let ast = pace_ast::Program {
        modules,
        module_order,
        span: pace_span::Span::DUMMY,
    };

    Ok((ast, source_map, all_diags))
}

#[derive(Debug)]
pub struct ContextAnalysis {
    pub program: pace_ast::Program,
    pub source_map: pace_span::SourceMap,
    pub diagnostics: Vec<pace_errors::Diagnostic>,
    pub entry_path: PathBuf,
    pub is_lib: bool,
}

/// Resolves a filesystem path to its `FileId` inside `source_map`, handling relative paths and symlinks.
pub fn find_file_id_in_source_map(
    source_map: &pace_span::SourceMap,
    file_path: &Path,
) -> Option<pace_span::FileId> {
    if let Some(id) = source_map.get_file_id(&file_path.display().to_string()) {
        return Some(id);
    }
    let canonical_target = file_path.canonicalize().ok()?;
    for (id, path_str) in source_map.iter_files() {
        if !path_str.starts_with("__pace_std__/")
            && Path::new(path_str).canonicalize().ok().as_ref() == Some(&canonical_target)
        {
            return Some(id);
        }
    }
    None
}

fn collect_pace_files_recursive(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|ent| ent.path())).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_pace_files_recursive(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "pace") {
            out.push(path);
        }
    }
}

fn read_source_with_overrides(
    path: &Path,
    canonical: &Path,
    overrides: &std::collections::HashMap<PathBuf, String>,
) -> Option<String> {
    if let Some(text) = overrides.get(path).or_else(|| overrides.get(canonical)) {
        return Some(text.clone());
    }
    fs::read_to_string(path).ok()
}

fn file_mentions_import(
    candidate: &Path,
    canonical_candidate: &Path,
    target_tokens: &[String],
    overrides: &std::collections::HashMap<PathBuf, String>,
) -> bool {
    let Some(content) = read_source_with_overrides(candidate, canonical_candidate, overrides) else {
        return false;
    };
    content.lines().any(|line| {
        let trimmed = line.trim_start();
        trimmed.starts_with("import ")
            && target_tokens.iter().any(|tok| trimmed.contains(tok.as_str()))
    })
}

fn collect_importer_candidates(
    file_path: &Path,
    canonical_target: &Path,
    overrides: &std::collections::HashMap<PathBuf, String>,
    workspace_root: Option<&Path>,
) -> Vec<PathBuf> {
    let mut target_tokens = Vec::new();
    if let Some(stem) = file_path.file_stem().and_then(|s| s.to_str()) {
        if !stem.is_empty() {
            target_tokens.push(stem.to_string());
        }
        if stem == "lib"
            && let Some(parent_name) = file_path
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
        {
            target_tokens.push(parent_name.to_string());
        }
    }

    let mut raw_candidates = Vec::new();
    let mut seen_canonical = std::collections::HashSet::new();
    seen_canonical.insert(canonical_target.to_path_buf());

    let mut push_unique = |p: PathBuf, require_import_hint: bool| {
        let canon = p.canonicalize().unwrap_or_else(|_| p.clone());
        if !p.exists() && !overrides.contains_key(&p) && !overrides.contains_key(&canon) {
            return;
        }
        if !seen_canonical.insert(canon.clone()) {
            return;
        }
        if !require_import_hint
            || file_mentions_import(&p, &canon, &target_tokens, overrides)
        {
            raw_candidates.push(p);
        }
    };

    if let Some(root) = workspace_root {
        let src_dir = root.join("src");
        let in_src = file_path.starts_with(&src_dir)
            || canonical_target.starts_with(src_dir.canonicalize().unwrap_or_else(|_| src_dir.clone()));
        if in_src {
            push_unique(src_dir.join("main.pace"), false);
            push_unique(src_dir.join("lib.pace"), false);
        }
        let mut src_files = Vec::new();
        collect_pace_files_recursive(&src_dir, &mut src_files);
        for p in src_files {
            push_unique(p, true);
        }
        let mut test_files = Vec::new();
        collect_pace_files_recursive(&root.join("tests"), &mut test_files);
        for p in test_files {
            push_unique(p, true);
        }
    } else if let Some(parent) = file_path.parent() {
        let mut sibling_files = Vec::new();
        collect_pace_files_recursive(parent, &mut sibling_files);
        // Check non-test files before test files so callers in src modules take precedence.
        sibling_files.sort_by_key(|p| {
            (
                p.to_string_lossy().ends_with(".test.pace"),
                p.to_path_buf(),
            )
        });
        for p in sibling_files {
            push_unique(p, true);
        }
    }

    raw_candidates
}

/// Analyzes `file_path` from its importing package entry point (`src/main.pace`, `src/lib.pace`,
/// or a caller in the same project/directory) when possible so cross-file references are visible.
pub fn analyze_file_in_context(
    file_path: &Path,
    overrides: &std::collections::HashMap<PathBuf, String>,
    dependencies: &std::collections::HashMap<String, PathBuf>,
    workspace_root: Option<&Path>,
) -> Result<ContextAnalysis, String> {
    let canonical_target = file_path
        .canonicalize()
        .unwrap_or_else(|_| file_path.to_path_buf());
    let file_is_lib = file_path.file_name().is_some_and(|n| n == "lib.pace");
    let is_test_file = file_path.to_string_lossy().ends_with(".test.pace");

    if !is_test_file {
        let candidates =
            collect_importer_candidates(file_path, &canonical_target, overrides, workspace_root);
        for candidate in candidates {
            if let Ok((program, source_map, diagnostics)) =
                analyze_workspace(&candidate, overrides, dependencies)
                && find_file_id_in_source_map(&source_map, file_path).is_some()
            {
                let entry_is_lib = candidate.file_name().is_some_and(|n| n == "lib.pace");
                return Ok(ContextAnalysis {
                    program,
                    source_map,
                    diagnostics,
                    entry_path: candidate,
                    is_lib: entry_is_lib || file_is_lib,
                });
            }
        }
    }

    let (program, source_map, diagnostics) =
        analyze_workspace(file_path, overrides, dependencies)?;
    Ok(ContextAnalysis {
        program,
        source_map,
        diagnostics,
        entry_path: file_path.to_path_buf(),
        is_lib: file_is_lib,
    })
}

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
    if let Some(root) = workspace_root
        && let Ok(canon_root) = root.canonicalize()
        && let Ok(canon_file) = Path::new(path_str).canonicalize()
    {
        return !canon_file.starts_with(canon_root);
    }
    false
}

pub fn compile_file(opts: CompileOptions) -> Result<(), String> {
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
        let mut reporter = pace_errors::Reporter::new();
        for diag in diags {
            reporter.report(diag);
        }
        reporter.emit_all(&source_map);
        return Err("Compilation failed due to syntax errors".to_string());
    }

    // 2. Lower to HIR
    let mut lowerer = LoweringContext::new();
    let mut hir = lowerer.lower_program(ast)?;

    // 3. Typecheck
    let mut tc = TypeChecker::new();
    tc.is_lib = effective_is_lib;
    tc.allow_missing_main = opts.allow_missing_main;
    hir.resolve_traits(&mut tc.reporter);
    let target_file_id = opts
        .check_target_file
        .and_then(|target| find_file_id_in_source_map(&source_map, target));
    if let Err(e) = tc.check_program(&hir) {
        if !tc.reporter.has_errors() {
            let mut reporter = pace_errors::Reporter::new();
            reporter.report(pace_errors::Diagnostic::error(e));
            reporter.emit_all(&source_map);
        }
        tc.reporter.diagnostics.retain(|d| {
            !is_external_or_stdlib_warning(d, &source_map, opts.workspace_root, target_file_id)
        });
        tc.reporter.emit_all(&source_map);
        return Err("Compilation failed due to type errors.".to_string());
    }

    tc.reporter.diagnostics.retain(|d| {
        !is_external_or_stdlib_warning(d, &source_map, opts.workspace_root, target_file_id)
    });
    tc.reporter.emit_all(&source_map);
    if tc.reporter.has_errors() {
        return Err("Compilation failed due to type errors.".to_string());
    }

    if opts.check_only {
        println!("Check finished successfully.");
        return Ok(());
    }

    if opts.is_lib {
        println!("Library built successfully.");
        return Ok(());
    }

    // 4. Build MIR
    let mut mir = MirBuilder::build_program(&hir, &mut tc);

    // 4.5 Optimize MIR
    pace_mir::opt::ConstantFolder::new().optimize_program(&mut mir);
    pace_mir::opt::Devirtualizer::new().optimize_program(&mut mir);
    pace_mir::opt::EscapeAnalyzer::new().optimize_program(&mut mir);
    pace_mir::opt::DceOptimizer::new().optimize_program(&mut mir);

    // 5. Generate C Code
    let mut codegen = CGenerator::new();
    let c_code = codegen.generate(&mir);

    fs::create_dir_all(opts.output_dir)
        .map_err(|e| format!("Failed to create output dir: {}", e))?;
    let c_file = opts.output_dir.join(format!("{}.c", opts.output_name));
    fs::write(&c_file, c_code).map_err(|e| format!("Failed to write C file: {}", e))?;

    let bin_file = opts.output_dir.join(opts.output_name);

    // Find runtime paths (unique per compile invocation to avoid parallel test races)
    static RT_TMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let tmp_id = RT_TMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp_dir = std::env::temp_dir().join(format!("pace-rt-{}-{}", std::process::id(), tmp_id));
    let _tmp_guard = std::mem::DropGuard::new(tmp_dir.clone(), |dir| {
        let _ = fs::remove_dir_all(&dir);
    });
    fs::create_dir_all(&tmp_dir).map_err(|e| format!("Failed to create tmp dir: {}", e))?;
    let tmp_lib = tmp_dir.join("libpace_rt.a");
    let tmp_header = tmp_dir.join("pace_runtime.h");
    fs::write(&tmp_lib, RUNTIME_LIB).map_err(|e| format!("Failed to write libpace_rt.a: {}", e))?;
    fs::write(&tmp_header, RUNTIME_HEADER)
        .map_err(|e| format!("Failed to write pace_runtime.h: {}", e))?;

    let runtime_dir = tmp_dir.clone();
    let lib_dir = tmp_dir.clone();

    let mut gcc_cmd = Command::new("gcc");
    if opts.release {
        gcc_cmd.arg("-O3");
    }

    let gcc_res = gcc_cmd
        .arg(format!("-I{}", runtime_dir.display()))
        .arg(c_file)
        .arg("-L")
        .arg(lib_dir)
        .arg("-lpace_rt")
        .arg("-lpthread")
        .arg("-lm")
        .arg("-o")
        .arg(&bin_file)
        .status();

    // Clean up temporary runtime directory immediately after gcc linking
    let _ = fs::remove_dir_all(&tmp_dir);

    let status = gcc_res.map_err(|e| format!("Failed to invoke gcc: {}", e))?;

    if !status.success() {
        return Err("GCC compilation failed".to_string());
    }

    if !opts.run {
        let file_name = opts.file_path.file_name().unwrap_or_default().to_string_lossy();
        let bin_name = bin_file.file_name().unwrap_or_default().to_string_lossy();
        println!("build {} into ./build/{}", file_name, bin_name);
    }

    if opts.run {
        if opts.capture_output {
            let output = Command::new(&bin_file)
                .output()
                .map_err(|e| format!("Failed to run executable: {}", e))?;
            if !output.status.success() {
                let stdout = String::from_utf8_lossy(&output.stdout);
                let stderr = String::from_utf8_lossy(&output.stderr);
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
        } else {
            let run_status = Command::new(&bin_file)
                .status()
                .map_err(|e| format!("Failed to run executable: {}", e))?;
            if !run_status.success() {
                return Err("Execution failed".to_string());
            }
        }
    }

    Ok(())
}

pub fn format_file(file_path: &Path, write: bool) -> Result<bool, String> {
    if !file_path.exists() {
        return Err(format!("File not found: {}", file_path.display()));
    }

    let source = fs::read_to_string(file_path)
        .map_err(|e| format!("Failed to read {}: {}", file_path.display(), e))?;

    let mut source_map = pace_span::SourceMap::new();
    let file_id = source_map.add_file(file_path.display().to_string(), source.clone());

    let lexer = Lexer::new(&source, file_id);
    let mut parser = Parser::new(lexer);

    let (ast, diags, comments) = parser.parse_program();
    if !diags.is_empty() {
        let mut reporter = pace_errors::Reporter::new();
        for diag in diags {
            reporter.report(diag);
        }
        reporter.emit_all(&source_map);
        return Err(format!("Syntax error in {}", file_path.display()));
    }

    let raw_stem = file_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown");
    let module = pace_ast::Module {
        name: pace_span::intern(&sanitize_module_name(raw_stem)),
        file_id,
        declarations: ast,
        comments,
    };

    let formatted = pace_fmt::format_module(&module);

    let changed = source != formatted;

    if write {
        if changed {
            fs::write(file_path, formatted)
                .map_err(|e| format!("Failed to write {}: {}", file_path.display(), e))?;
        }
    } else {
        println!("{}", formatted);
    }

    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_module_name_dots_and_hyphens() {
        assert_eq!(sanitize_module_name("destructors.test"), "destructors_test");
        assert_eq!(sanitize_module_name("my-awesome-lib"), "my_awesome_lib");
        assert_eq!(sanitize_module_name("foo.bar-baz_1"), "foo_bar_baz_1");
    }

    #[test]
    fn test_sanitize_module_name_leading_digit_and_symbols() {
        assert_eq!(sanitize_module_name("123app"), "_123app");
        assert_eq!(sanitize_module_name("@scope/pkg"), "_scope_pkg");
        assert_eq!(sanitize_module_name(""), "unknown");
    }
}

