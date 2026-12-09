pub mod doc;

use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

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
        let mut stack = Vec::new();

        fn visit(
            node: &str,
            edges: &std::collections::HashMap<String, Vec<String>>,
            visited: &mut std::collections::HashSet<String>,
            temp_mark: &mut std::collections::HashSet<String>,
            stack: &mut Vec<String>,
            order: &mut Vec<String>,
        ) -> Result<(), String> {
            if temp_mark.contains(node) {
                let start = stack.iter().position(|m| m == node).unwrap_or(0);
                let mut cycle: Vec<&str> = stack[start..].iter().map(|s| s.as_str()).collect();
                cycle.push(node);
                return Err(format!("Circular import detected: {}", cycle.join(" -> ")));
            }
            if !visited.contains(node) {
                temp_mark.insert(node.to_string());
                stack.push(node.to_string());
                if let Some(deps) = edges.get(node) {
                    for dep in deps {
                        visit(dep, edges, visited, temp_mark, stack, order)?;
                    }
                }
                stack.pop();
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
                visit(
                    node,
                    &self.edges,
                    &mut visited,
                    &mut temp_mark,
                    &mut stack,
                    &mut order,
                )?;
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

const STD_MODULE_NAMES: [&str; 23] = [
    "io",
    "math",
    "os",
    "env",
    "process",
    "time",
    "test",
    "json",
    "json/value",
    "json/encode",
    "json/parser",
    "datetime",
    "net",
    "http",
    "http/types",
    "http/client",
    "http/server",
    "tls",
    "ws",
    "path",
    "url",
    "cli",
    "log",
];

type CachedStdModule = (
    pace_span::FileId,
    Vec<pace_ast::Decl>,
    Vec<(pace_span::Span, String)>,
);

struct StdSnapshot {
    base_source_map: pace_span::SourceMap,
    modules: std::collections::HashMap<&'static str, CachedStdModule>,
}

fn std_snapshot() -> &'static StdSnapshot {
    static SNAPSHOT: OnceLock<StdSnapshot> = OnceLock::new();
    SNAPSHOT.get_or_init(|| {
        let mut base_source_map = pace_span::SourceMap::new();
        let mut modules = std::collections::HashMap::with_capacity(STD_MODULE_NAMES.len());
        for name in STD_MODULE_NAMES {
            if let Some(src) = get_virtual_stdlib_module(name) {
                let path = format!("__pace_std__/{}.pace", name);
                let file_id = base_source_map.add_file(path, src.to_string());
                let lexer = Lexer::new(src, file_id);
                let mut parser = Parser::new(lexer);
                let (ast, _diags, comments) = parser.parse_program();
                modules.insert(name, (file_id, ast, comments));
            }
        }
        StdSnapshot {
            base_source_map,
            modules,
        }
    })
}

#[allow(clippy::too_many_arguments)]
fn get_virtual_stdlib_module(name: &str) -> Option<&'static str> {
    match name {
        "io" => Some(include_str!("../../../std/src/io.pace")),
        "math" => Some(include_str!("../../../std/src/math.pace")),
        "os" => Some(include_str!("../../../std/src/os.pace")),
        "env" => Some(include_str!("../../../std/src/env.pace")),
        "process" => Some(include_str!("../../../std/src/process.pace")),
        "time" => Some(include_str!("../../../std/src/time.pace")),
        "test" => Some(include_str!("../../../std/src/test.pace")),
        "json" => Some(include_str!("../../../std/src/json.pace")),
        "json/value" => Some(include_str!("../../../std/src/json/value.pace")),
        "json/encode" => Some(include_str!("../../../std/src/json/encode.pace")),
        "json/parser" => Some(include_str!("../../../std/src/json/parser.pace")),
        "datetime" => Some(include_str!("../../../std/src/datetime.pace")),
        "net" => Some(include_str!("../../../std/src/net.pace")),
        "tls" => Some(include_str!("../../../std/src/tls.pace")),
        "ws" => Some(include_str!("../../../std/src/ws.pace")),
        "http" => Some(include_str!("../../../std/src/http.pace")),
        "http/types" => Some(include_str!("../../../std/src/http/types.pace")),
        "http/client" => Some(include_str!("../../../std/src/http/client.pace")),
        "http/server" => Some(include_str!("../../../std/src/http/server.pace")),
        "path" => Some(include_str!("../../../std/src/path.pace")),
        "url" => Some(include_str!("../../../std/src/url.pace")),
        "cli" => Some(include_str!("../../../std/src/cli.pace")),
        "log" => Some(include_str!("../../../std/src/log.pace")),
        _ => None,
    }
}

/// Returns `true` if `path` resides inside a directory named `test`.
pub fn is_in_test_dir(path: &Path) -> bool {
    path.parent().is_some_and(|parent| {
        parent
            .components()
            .any(|c| matches!(c, Component::Normal(name) if name == "test"))
    })
}

/// Returns `true` if `path` lives under a `negative/` fixture directory or declares `// expect-error:`.
pub fn is_compile_fail_fixture(path: &Path, source: &str) -> bool {
    let in_negative_dir = path.parent().is_some_and(|parent| {
        parent
            .components()
            .any(|c| matches!(c, Component::Normal(name) if name == "negative"))
    });
    if in_negative_dir {
        return true;
    }
    source
        .lines()
        .any(|line| line.trim_start().starts_with("// expect-error:"))
}

/// Parses `source` and returns `true` if it defines a top-level `fn main(...)`.
pub fn has_top_level_main(source: &str, path: &Path) -> bool {
    let mut sm = pace_span::SourceMap::new();
    let file_id = sm.add_file(path.display().to_string(), source.to_string());
    let lexer = Lexer::new(source, file_id);
    let mut parser = Parser::new(lexer);
    let (ast, _diags, _comments) = parser.parse_program();
    ast.iter()
        .any(|decl| matches!(decl, pace_ast::Decl::Function { name, .. } if name.name == "main"))
}

/// Returns `true` if `path` is a runnable Pace test entry point inside a `test/` directory.
pub fn is_test_entry_file(path: &Path) -> bool {
    if !path.is_file()
        || !path.extension().is_some_and(|ext| ext == "pace")
        || !is_in_test_dir(path)
    {
        return false;
    }
    let Ok(source) = fs::read_to_string(path) else {
        return false;
    };
    !is_compile_fail_fixture(path, &source) && has_top_level_main(&source, path)
}

#[allow(clippy::too_many_arguments)]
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

    let (file_id, mut ast, comments, source) = if let Some(vname) = virtual_name {
        let snap = std_snapshot();
        if let Some((fid, cached_ast, cached_comments)) = snap.modules.get(vname) {
            (*fid, cached_ast.clone(), cached_comments.clone(), String::new())
        } else {
            return Err(format!("Unknown virtual stdlib module: {}", vname));
        }
    } else {
        let source = if let Some(text) = overrides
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
        let (ast, diags, comments) = parser.parse_program();
        all_diags.extend(diags);
        (file_id, ast, comments, source)
    };

    let mut injected_auto_test = false;
    if virtual_name.is_none()
        && is_in_test_dir(file_path)
        && !is_compile_fail_fixture(file_path, &source)
    {
        let already_imports_test = ast.iter().any(|d| {
            matches!(
                d,
                pace_ast::Decl::Import { path, .. }
                    if (path.len() == 2 && path[0].name == "std" && path[1].name == "test")
                        || (path.len() == 1 && path[0].name == "test")
            )
        });
        if !already_imports_test {
            ast.insert(
                0,
                pace_ast::Decl::Import {
                    path: vec![
                        pace_ast::Ident {
                            name: pace_span::intern("std"),
                            span: pace_span::Span::DUMMY,
                        },
                        pace_ast::Ident {
                            name: pace_span::intern("test"),
                            span: pace_span::Span::DUMMY,
                        },
                    ],
                    alias: None,
                    filter: None,
                    is_export: false,
                    span: pace_span::Span::DUMMY,
                },
            );
            injected_auto_test = true;
        }
    }

    let mut module_decls = Vec::new();
    let raw_module_name = module_name_opt.unwrap_or_else(|| {
        let stem = file_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown");
        let sanitized_stem = sanitize_module_name(stem);
        if is_in_test_dir(file_path)
            && (sanitized_stem == "test"
                || dependencies.contains_key(stem)
                || dependencies.contains_key(&sanitized_stem))
        {
            format!("__test_entry_{}", stem)
        } else {
            stem.to_string()
        }
    });
    let module_name = sanitize_module_name(&raw_module_name);
    visited.insert(canonical.clone(), module_name.clone());

    for (decl_idx, decl) in ast.into_iter().enumerate() {
        let is_synthetic_auto_test = injected_auto_test && decl_idx == 0;
        module_decls.push(decl.clone());

        if let pace_ast::Decl::Import { path, .. } = &decl {
            let first_ident = &path[0].name;

            let mut is_stdlib_import = false;
            let mut import_path;
            let mut target_pkg: Option<String> = None;

            if path.len() >= 2 && first_ident.as_str() == "std" {
                let sub_name = path[1..]
                    .iter()
                    .map(|i| i.name.as_str())
                    .collect::<Vec<_>>()
                    .join("/");
                if get_virtual_stdlib_module(&sub_name).is_some() {
                    import_path = PathBuf::from(format!("__pace_std__/{}.pace", sub_name));
                    is_stdlib_import = true;
                } else {
                    return Err(format!(
                        "Unknown standard library module 'std.{}'",
                        sub_name.replace('/', ".")
                    ));
                }
            } else {
                // Try to resolve locally relative to current file
                let parent_dir = file_path
                    .parent()
                    .ok_or_else(|| format!("Invalid file path: {:?}", file_path))?;
                import_path = parent_dir.to_path_buf();
                for (i, ident) in path.iter().enumerate() {
                    if i == path.len() - 1 {
                        import_path.push(format!("{}.pace", ident.name));
                    } else {
                        import_path.push(ident.name);
                    }
                }
                let resolves_to_self = |candidate: &Path| {
                    candidate.canonicalize().ok().as_ref() == Some(&canonical)
                };
                let mut local_found = !is_synthetic_auto_test
                    && import_path.exists()
                    && !resolves_to_self(&import_path);
                if !is_synthetic_auto_test && !local_found {
                    let mut lib_fallback = parent_dir.to_path_buf();
                    for ident in path.iter() {
                        lib_fallback.push(ident.name);
                    }
                    lib_fallback.push("lib.pace");
                    if lib_fallback.exists() && !resolves_to_self(&lib_fallback) {
                        import_path = lib_fallback;
                        local_found = true;
                    }
                }

                let mut resolved_path_exists = local_found;
                if !is_synthetic_auto_test
                    && !resolved_path_exists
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
                    resolved_path_exists = import_path.exists();
                }

                if !resolved_path_exists {
                    if path.len() == 1 && get_virtual_stdlib_module(first_ident.as_str()).is_some()
                    {
                        return Err(format!(
                            "Could not resolve import '{}'. Built-in standard library modules must use the 'std.' prefix (e.g., 'import std.{}').",
                            first_ident, first_ident
                        ));
                    }
                    return Err(format!(
                        "Could not resolve import {:?} (tried {})",
                        path.iter()
                            .map(|i| i.name.as_str())
                            .collect::<Vec<_>>()
                            .join("."),
                        import_path.display()
                    ));
                }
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
    let mut source_map = std_snapshot().base_source_map.clone();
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
        collect_pace_files_recursive(&root.join("test"), &mut test_files);
        test_files.sort_by_key(|p| (!is_test_entry_file(p), p.to_path_buf()));
        for p in test_files {
            push_unique(p, true);
        }
    } else if let Some(parent) = file_path.parent() {
        let mut sibling_files = Vec::new();
        collect_pace_files_recursive(parent, &mut sibling_files);
        // Check non-test files before test files, and test entry points before helper barrels.
        sibling_files.sort_by_key(|p| (is_in_test_dir(p), !is_test_entry_file(p), p.to_path_buf()));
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
    let is_test_entry = is_in_test_dir(file_path)
        && read_source_with_overrides(file_path, &canonical_target, overrides).is_some_and(|src| {
            !is_compile_fail_fixture(file_path, &src) && has_top_level_main(&src, file_path)
        });

    if !is_test_entry {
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
    pub cache_dir: Option<&'a Path>,
    pub run_args: &'a [String],
    pub emit_c: bool,
    pub json_diagnostics: bool,
}

fn hex_digest(h: Sha256) -> String {
    h.finalize().iter().map(|b| format!("{:02x}", b)).collect()
}

fn runtime_hash_prefix() -> &'static str {
    static RT_HASH: OnceLock<String> = OnceLock::new();
    RT_HASH.get_or_init(|| {
        let mut h = Sha256::new();
        h.update(env!("CARGO_PKG_VERSION").as_bytes());
        h.update(RUNTIME_LIB);
        h.update(RUNTIME_HEADER);
        hex_digest(h)
    })
}

fn toolchain_cache_prefix() -> &'static str {
    static TC_HASH: OnceLock<String> = OnceLock::new();
    TC_HASH.get_or_init(|| {
        let mut h = Sha256::new();
        h.update(runtime_hash_prefix().as_bytes());
        if let Ok(exe) = std::env::current_exe()
            && let Ok(meta) = fs::metadata(&exe)
        {
            h.update(meta.len().to_le_bytes());
            if let Ok(mtime) = meta.modified()
                && let Ok(dur) = mtime.duration_since(std::time::UNIX_EPOCH)
            {
                h.update(dur.as_nanos().to_le_bytes());
            }
        }
        if let Some(cc) = std::env::var_os("CC") {
            h.update(cc.to_string_lossy().as_bytes());
        }
        for name in STD_MODULE_NAMES {
            if let Some(src) = get_virtual_stdlib_module(name) {
                h.update(name.as_bytes());
                h.update(src.len().to_le_bytes());
                h.update(src.as_bytes());
            }
        }
        hex_digest(h)
    })
}

fn shared_runtime_dir() -> Result<&'static PathBuf, String> {
    static RT_DIR: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    let res = RT_DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("pace-rt-{}", &runtime_hash_prefix()[..16]));
        fs::create_dir_all(&dir)
            .map_err(|e| format!("Failed to create shared runtime dir: {}", e))?;
        let pid = std::process::id();
        let mut runtime_files = vec![
            ("libpace_rt.a", RUNTIME_LIB),
            ("pace_runtime.h", RUNTIME_HEADER),
        ];
        if cfg!(windows) {
            runtime_files.push(("pace_rt.lib", RUNTIME_LIB));
        }
        for (name, bytes) in runtime_files {
            let target = dir.join(name);
            if !target.is_file() {
                let tmp = dir.join(format!("{}.tmp.{}", name, pid));
                fs::write(&tmp, bytes)
                    .map_err(|e| format!("Failed to write {}: {}", name, e))?;
                let _ = fs::rename(&tmp, &target);
            }
        }
        Ok(dir)
    });
    res.as_ref().map_err(Clone::clone)
}

enum PchArtifact {
    GccIncludeDir(PathBuf),
    ClangPchFile(PathBuf),
}

fn ensure_runtime_pch(
    compiler: &Path,
    kind: CompilerKind,
    runtime_dir: &Path,
    release: bool,
) -> Option<PchArtifact> {
    if !matches!(kind, CompilerKind::GnuLike) {
        return None;
    }
    type PchCacheMap = std::collections::HashMap<(PathBuf, bool), Option<PchArtifact>>;
    static PCH_CACHE: OnceLock<std::sync::Mutex<PchCacheMap>> = OnceLock::new();
    let cache = PCH_CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()));
    let cache_key = (compiler.to_path_buf(), release);
    if let Ok(guard) = cache.lock()
        && let Some(cached) = guard.get(&cache_key)
    {
        return cached.as_ref().map(|a| match a {
            PchArtifact::GccIncludeDir(p) => PchArtifact::GccIncludeDir(p.clone()),
            PchArtifact::ClangPchFile(p) => PchArtifact::ClangPchFile(p.clone()),
        });
    }

    let ver_out = Command::new(compiler).arg("--version").output().ok()?;
    let ver_str = String::from_utf8_lossy(&ver_out.stdout).to_lowercase();
    let is_clang = ver_str.contains("clang");
    let is_gcc = !is_clang && (ver_str.contains("gcc") || ver_str.contains("free software foundation"));
    if !is_clang && !is_gcc {
        return None;
    }

    let mut h = Sha256::new();
    h.update(compiler.to_string_lossy().as_bytes());
    h.update(ver_out.stdout);
    let comp_hash = &hex_digest(h)[..12];
    let pch_dir = runtime_dir.join(format!(
        "pch_{}_{}",
        comp_hash,
        if release { "rel" } else { "dbg" }
    ));
    fs::create_dir_all(&pch_dir).ok()?;

    let hdr_path = pch_dir.join("pace_runtime.h");
    let pid = std::process::id();
    if !hdr_path.is_file() {
        let tmp_hdr = pch_dir.join(format!("pace_runtime.h.tmp.{}", pid));
        if fs::write(&tmp_hdr, RUNTIME_HEADER).is_ok() {
            let _ = fs::rename(&tmp_hdr, &hdr_path);
        }
    }

    let (target_pch, tmp_pch, artifact) = if is_clang {
        let p = pch_dir.join("pace_runtime.pch");
        (
            p.clone(),
            pch_dir.join(format!("pace_runtime.pch.tmp.{}", pid)),
            PchArtifact::ClangPchFile(p),
        )
    } else {
        let p = pch_dir.join("pace_runtime.h.gch");
        (
            p.clone(),
            pch_dir.join(format!("pace_runtime.h.gch.tmp.{}", pid)),
            PchArtifact::GccIncludeDir(pch_dir.clone()),
        )
    };

    if !target_pch.is_file() {
        let mut cmd = Command::new(compiler);
        if release {
            cmd.arg("-O3")
                .arg("-ffunction-sections")
                .arg("-fdata-sections");
        } else {
            cmd.arg("-O0");
        }
        cmd.arg("-x")
            .arg("c-header")
            .arg(&hdr_path)
            .arg("-o")
            .arg(&tmp_pch);
        let ok = cmd
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !ok {
            let _ = fs::remove_file(&tmp_pch);
            if let Ok(mut guard) = cache.lock() {
                guard.insert(cache_key, None);
            }
            return None;
        }
        let _ = fs::rename(&tmp_pch, &target_pch);
    }

    if let Ok(mut guard) = cache.lock() {
        let stored = match &artifact {
            PchArtifact::GccIncludeDir(p) => PchArtifact::GccIncludeDir(p.clone()),
            PchArtifact::ClangPchFile(p) => PchArtifact::ClangPchFile(p.clone()),
        };
        guard.insert(cache_key, Some(stored));
    }
    Some(artifact)
}

fn normalize_cache_path(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    normalized
        .strip_prefix("./")
        .unwrap_or(&normalized)
        .to_string()
}

fn compute_entry_cache_id(
    file_path: &Path,
    release: bool,
    is_win32: bool,
    dependencies: &std::collections::HashMap<String, PathBuf>,
    workspace_root: Option<&Path>,
) -> String {
    let abs = file_path
        .canonicalize()
        .unwrap_or_else(|_| file_path.to_path_buf());
    let mut h = Sha256::new();
    h.update(normalize_cache_path(&abs.to_string_lossy()).as_bytes());
    h.update([if release { 1 } else { 0 }, if is_win32 { 1 } else { 0 }]);
    let mut deps: Vec<_> = dependencies.iter().collect();
    deps.sort_by(|a, b| a.0.cmp(b.0));
    for (name, path) in deps {
        h.update(name.as_bytes());
        h.update(b"=");
        h.update(normalize_cache_path(&path.to_string_lossy()).as_bytes());
        h.update(b"\n");
    }
    if let Some(root) = workspace_root {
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

fn compute_disk_files_hash(paths: &[String], release: bool, is_win32: bool) -> Option<String> {
    let mut h = Sha256::new();
    h.update(toolchain_cache_prefix().as_bytes());
    h.update([if release { 1 } else { 0 }, if is_win32 { 1 } else { 0 }]);
    for p in paths {
        let bytes = fs::read(p).ok()?;
        h.update(normalize_cache_path(p).as_bytes());
        h.update(bytes.len().to_le_bytes());
        h.update(&bytes);
    }
    Some(hex_digest(h)[..24].to_string())
}

fn try_preparse_cache_hit(
    cache_dir: &Path,
    entry_id: &str,
    release: bool,
    is_win32: bool,
    exe_suffix: &str,
) -> Option<PathBuf> {
    let deps_path = cache_dir.join(format!("{}.deps", entry_id));
    let content = fs::read_to_string(deps_path).ok()?;
    let mut lines = content.lines();
    let compile_key = lines.next()?.strip_prefix("key=")?;
    let expected_disk_hash = lines.next()?.strip_prefix("disk_hash=")?;
    let paths: Vec<String> = lines.map(|s| s.to_string()).collect();
    if paths.is_empty() {
        return None;
    }
    let actual_disk_hash = compute_disk_files_hash(&paths, release, is_win32)?;
    if actual_disk_hash != expected_disk_hash {
        return None;
    }
    let cached_bin = cache_dir.join(format!("{}{}", compile_key, exe_suffix));
    let ok_marker = cache_dir.join(format!("{}.ok", compile_key));
    if cached_bin.is_file() && ok_marker.is_file() {
        Some(cached_bin)
    } else {
        None
    }
}

fn write_preparse_cache_deps(
    cache_dir: &Path,
    entry_id: &str,
    compile_key: &str,
    source_map: &pace_span::SourceMap,
    release: bool,
    is_win32: bool,
) {
    let mut paths: Vec<String> = source_map
        .iter_files()
        .filter(|&(_, p)| Path::new(p).is_file()).map(|(_, p)| p.to_string())
        .collect();
    paths.sort();
    paths.dedup();
    let Some(disk_hash) = compute_disk_files_hash(&paths, release, is_win32) else {
        return;
    };
    let mut out = format!("key={}\ndisk_hash={}\n", compile_key, disk_hash);
    for p in paths {
        out.push_str(&p);
        out.push('\n');
    }
    let deps_path = cache_dir.join(format!("{}.deps", entry_id));
    let tmp_path = cache_dir.join(format!("{}.deps.tmp.{}", entry_id, std::process::id()));
    if fs::write(&tmp_path, out).is_ok() {
        let _ = fs::rename(&tmp_path, &deps_path);
    }
}

fn compute_compile_cache_key(
    source_map: &pace_span::SourceMap,
    release: bool,
    is_win32: bool,
) -> String {
    let mut h = Sha256::new();
    h.update(toolchain_cache_prefix().as_bytes());
    h.update([if release { 1 } else { 0 }, if is_win32 { 1 } else { 0 }]);
    let mut files: Vec<_> = source_map.iter_files().collect();
    files.sort_by_key(|(id, _)| id.0);
    for (id, path) in files {
        h.update(normalize_cache_path(path).as_bytes());
        if let Some(src) = source_map.get_source(id) {
            h.update(src.len().to_le_bytes());
            h.update(src.as_bytes());
        }
    }
    hex_digest(h)[..24].to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CompilerKind {
    GnuLike,
    Msvc,
}

fn compiler_kind_for(executable: &Path) -> CompilerKind {
    let stem = executable
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(stem.as_str(), "cl" | "clang-cl") {
        CompilerKind::Msvc
    } else {
        CompilerKind::GnuLike
    }
}

fn find_executable_in_path(
    candidate: &str,
    path_var: Option<&std::ffi::OsStr>,
    is_windows: bool,
) -> Option<PathBuf> {
    if candidate.contains('/') || candidate.contains('\\') {
        let p = PathBuf::from(candidate);
        if p.is_file() {
            return Some(p);
        }
        if is_windows && !candidate.to_ascii_lowercase().ends_with(".exe") {
            let with_exe = PathBuf::from(format!("{}.exe", candidate));
            if with_exe.is_file() {
                return Some(with_exe);
            }
        }
        return None;
    }

    let path_var = path_var?;
    for dir in std::env::split_paths(path_var) {
        let direct = dir.join(candidate);
        if direct.is_file() {
            return Some(direct);
        }
        if is_windows && !candidate.to_ascii_lowercase().ends_with(".exe") {
            let with_exe = dir.join(format!("{}.exe", candidate));
            if with_exe.is_file() {
                return Some(with_exe);
            }
        }
    }
    None
}

fn resolve_c_compiler_with(
    cc_env: Option<&str>,
    path_var: Option<&std::ffi::OsStr>,
    is_windows: bool,
    is_msvc_env: bool,
) -> Result<(PathBuf, CompilerKind), String> {
    if let Some(cc) = cc_env.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(found) = find_executable_in_path(cc, path_var, is_windows) {
            let kind = compiler_kind_for(&found);
            return Ok((found, kind));
        }
        return Err(format!(
            "C compiler '{}' specified by CC was not found",
            cc
        ));
    }

    let candidates: &[&str] = if is_windows && is_msvc_env {
        &["cl.exe", "clang-cl.exe", "clang.exe", "cc.exe", "gcc.exe"]
    } else if is_windows {
        &["cc.exe", "gcc.exe", "clang.exe", "cl.exe"]
    } else {
        &["cc", "clang", "gcc"]
    };

    for candidate in candidates {
        if let Some(found) = find_executable_in_path(candidate, path_var, is_windows) {
            let kind = compiler_kind_for(&found);
            return Ok((found, kind));
        }
    }

    Err(format!(
        "No C compiler found in PATH (tried: {}). Set CC or install a C compiler.",
        candidates.join(", ")
    ))
}

fn resolve_c_compiler() -> Result<(PathBuf, CompilerKind), String> {
    let cc_env = std::env::var("CC").ok();
    let path_var = std::env::var_os("PATH");
    resolve_c_compiler_with(
        cc_env.as_deref(),
        path_var.as_deref(),
        cfg!(windows),
        cfg!(target_env = "msvc"),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum LinkItem {
    /// Library search directory (`-L<dir>` / `/LIBPATH:<dir>`).
    SearchPath(String),
    /// Library by name (`-l<name>` / `<name>.lib`).
    LibName(String),
    /// Direct library file path (`libfoo.a`, `sqlite3.lib`, `/path/to/libfoo.so`).
    LibFile(String),
    /// Apple framework (`-framework <name>`).
    Framework(String),
    /// Raw compiler/linker flag (e.g. `-pthread`, `-Wl,-rpath,...`).
    RawFlag(String),
}

/// Split a shell-style flag string (e.g. `pkg-config --libs` output) into tokens,
/// preserving quoted substrings and backslash-escaped characters.
fn split_shell_flags(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut quote: Option<char> = None;
    let mut chars = input.chars().peekable();

    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else if c == '\\' && q == '"' {
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                } else {
                    current.push(c);
                }
            }
            None => {
                if c.is_whitespace() {
                    if in_token {
                        tokens.push(std::mem::take(&mut current));
                        in_token = false;
                    }
                } else if c == '\'' || c == '"' {
                    quote = Some(c);
                    in_token = true;
                } else if c == '\\' {
                    in_token = true;
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                } else {
                    in_token = true;
                    current.push(c);
                }
            }
        }
    }
    if in_token {
        tokens.push(current);
    }
    tokens
}

fn is_library_file_or_path(tok: &str) -> bool {
    if tok.contains('/') || tok.contains('\\') {
        return true;
    }
    let lower = tok.to_ascii_lowercase();
    const LIB_EXTS: &[&str] = &[".a", ".so", ".dylib", ".lib", ".dll", ".tbd", ".o", ".obj"];
    if LIB_EXTS.iter().any(|ext| lower.ends_with(ext)) {
        return true;
    }
    Path::new(tok).is_dir()
}

fn parse_linker_tokens(tokens: &[String]) -> Vec<LinkItem> {
    let mut items = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let tok = tokens[i].trim();
        if tok.is_empty() {
            i += 1;
            continue;
        }
        if tok == "-L" && i + 1 < tokens.len() {
            items.push(LinkItem::SearchPath(tokens[i + 1].trim().to_string()));
            i += 2;
        } else if let Some(dir) = tok.strip_prefix("-L") {
            let dir = dir.trim();
            if !dir.is_empty() {
                items.push(LinkItem::SearchPath(dir.to_string()));
            }
            i += 1;
        } else if tok.len() > 9
            && (tok[..9].eq_ignore_ascii_case("/LIBPATH:")
                || tok[..9].eq_ignore_ascii_case("-LIBPATH:"))
        {
            let dir = tok[9..].trim();
            if !dir.is_empty() {
                items.push(LinkItem::SearchPath(dir.to_string()));
            }
            i += 1;
        } else if tok == "-l" && i + 1 < tokens.len() {
            let lib = tokens[i + 1].trim();
            if !lib.is_empty() {
                items.push(LinkItem::LibName(lib.to_string()));
            }
            i += 2;
        } else if let Some(lib) = tok.strip_prefix("-l") {
            let lib = lib.trim();
            if !lib.is_empty() {
                items.push(LinkItem::LibName(lib.to_string()));
            }
            i += 1;
        } else if tok == "-framework" && i + 1 < tokens.len() {
            let fw = tokens[i + 1].trim();
            if !fw.is_empty() {
                items.push(LinkItem::Framework(fw.to_string()));
            }
            i += 2;
        } else if tok.starts_with('-') {
            items.push(LinkItem::RawFlag(tok.to_string()));
            i += 1;
        } else if is_library_file_or_path(tok) {
            if Path::new(tok).is_dir() {
                items.push(LinkItem::SearchPath(tok.to_string()));
            } else {
                items.push(LinkItem::LibFile(tok.to_string()));
            }
            i += 1;
        } else {
            items.push(LinkItem::LibName(tok.to_string()));
            i += 1;
        }
    }
    items
}

fn resolve_pkg_config(pkg_config_bin: &str, spec: &str) -> Result<Vec<LinkItem>, String> {
    let pkgs: Vec<&str> = spec.split_whitespace().collect();
    if pkgs.is_empty() {
        return Err("@link(\"pkg-config:...\") requires at least one package name".to_string());
    }
    let output = match Command::new(pkg_config_bin)
        .arg("--libs")
        .args(&pkgs)
        .output()
    {
        Ok(out) => out,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // Portable fallback when pkg-config is absent (e.g. Windows MSVC or minimal containers).
            return Ok(pkgs
                .into_iter()
                .map(|p| LinkItem::LibName(p.to_string()))
                .collect());
        }
        Err(e) => {
            return Err(format!(
                "Failed to run '{}' for @link(\"pkg-config:{}\"): {}",
                pkg_config_bin, spec, e
            ));
        }
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("pkg-config --libs {} failed", pkgs.join(" "))
        } else {
            format!("pkg-config --libs {} failed: {}", pkgs.join(" "), stderr)
        });
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let tokens = split_shell_flags(&stdout);
    Ok(parse_linker_tokens(&tokens))
}

fn resolve_link_items_with(
    link_libs: &[String],
    pkg_config_bin: &str,
) -> Result<Vec<LinkItem>, String> {
    let mut items = Vec::new();
    let mut pending_tokens = Vec::new();

    for raw in link_libs {
        let entry = raw.trim();
        if entry.is_empty() {
            continue;
        }
        if let Some(spec) = entry.strip_prefix("pkg-config:") {
            if !pending_tokens.is_empty() {
                items.extend(parse_linker_tokens(&pending_tokens));
                pending_tokens.clear();
            }
            items.extend(resolve_pkg_config(pkg_config_bin, spec.trim())?);
        } else if entry.starts_with('-') && entry.contains(char::is_whitespace) {
            pending_tokens.extend(split_shell_flags(entry));
        } else {
            pending_tokens.push(entry.to_string());
        }
    }
    if !pending_tokens.is_empty() {
        items.extend(parse_linker_tokens(&pending_tokens));
    }
    Ok(items)
}

fn resolve_link_items(link_libs: &[String]) -> Result<Vec<LinkItem>, String> {
    let pkg_config_bin = std::env::var("PKG_CONFIG")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "pkg-config".to_string());
    resolve_link_items_with(link_libs, &pkg_config_bin)
}

#[allow(clippy::too_many_arguments)]
fn build_c_compile_command(
    compiler: &Path,
    kind: CompilerKind,
    c_file: &Path,
    bin_file: &Path,
    runtime_dir: &Path,
    release: bool,
    is_windows: bool,
    link_items: &[LinkItem],
) -> Command {
    let mut cmd = Command::new(compiler);
    match kind {
        CompilerKind::Msvc => {
            cmd.arg("/nologo").arg("/std:c11");
            if release {
                cmd.arg("/O2");
            } else {
                cmd.arg("/Od");
            }
            let obj_file = c_file.with_extension("obj");
            cmd.arg(format!("/I{}", runtime_dir.display()))
                .arg(c_file)
                .arg(format!("/Fo:{}", obj_file.display()))
                .arg(format!("/Fe:{}", bin_file.display()))
                .arg("/link")
                .arg(runtime_dir.join("pace_rt.lib"))
                .arg("kernel32.lib")
                .arg("advapi32.lib")
                .arg("bcrypt.lib");
            for item in link_items {
                match item {
                    LinkItem::SearchPath(dir) => {
                        cmd.arg(format!("/LIBPATH:{}", dir));
                    }
                    LinkItem::LibName(lib) => {
                        let lib_arg = if lib.ends_with(".lib") {
                            lib.clone()
                        } else {
                            format!("{}.lib", lib)
                        };
                        cmd.arg(lib_arg);
                    }
                    LinkItem::LibFile(path) => {
                        cmd.arg(path);
                    }
                    LinkItem::Framework(_) => {}
                    LinkItem::RawFlag(flag) => {
                        if flag.starts_with('/') {
                            cmd.arg(flag);
                        }
                    }
                }
            }
            if link_items
                .iter()
                .any(|item| matches!(item, LinkItem::LibName(l) if l == "libssl" || l == "libcrypto"))
            {
                for dir in find_windows_openssl_lib_dirs() {
                    cmd.arg(format!("/LIBPATH:{}", dir.display()));
                }
            }
        }
        CompilerKind::GnuLike => {
            if release {
                cmd.arg("-O3")
                    .arg("-ffunction-sections")
                    .arg("-fdata-sections");
                if cfg!(target_os = "macos") {
                    cmd.arg("-Wl,-dead_strip");
                } else {
                    cmd.arg("-Wl,--gc-sections").arg("-s");
                }
            } else {
                cmd.arg("-O0").arg("-pipe");
            }
            cmd.arg(format!("-I{}", runtime_dir.display()))
                .arg(c_file)
                .arg("-L")
                .arg(runtime_dir)
                .arg("-lpace_rt");
            if !is_windows {
                cmd.arg("-lpthread").arg("-lm");
            }
            if cfg!(target_os = "macos")
                && link_items.iter().any(|item| {
                    matches!(item, LinkItem::LibName(l) if l == "ssl" || l == "crypto")
                })
            {
                for dir in find_macos_openssl_lib_dirs() {
                    cmd.arg(format!("-L{}", dir.display()));
                }
            }
            for item in link_items {
                match item {
                    LinkItem::SearchPath(dir) => {
                        cmd.arg(format!("-L{}", dir));
                    }
                    LinkItem::LibName(lib) => {
                        cmd.arg(format!("-l{}", lib));
                    }
                    LinkItem::LibFile(path) => {
                        cmd.arg(path);
                    }
                    LinkItem::Framework(name) => {
                        cmd.arg("-framework").arg(name);
                    }
                    LinkItem::RawFlag(flag) => {
                        cmd.arg(flag);
                    }
                }
            }
            cmd.arg("-o").arg(bin_file);
        }
    }
    cmd
}

fn find_macos_openssl_lib_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(dir) = std::env::var("OPENSSL_LIB_DIR") {
        let p = PathBuf::from(dir);
        if p.is_dir() {
            dirs.push(p);
        }
    }
    if let Ok(dir) = std::env::var("OPENSSL_DIR") {
        let p = PathBuf::from(dir).join("lib");
        if p.is_dir() {
            dirs.push(p);
        }
    }
    for candidate in [
        "/opt/homebrew/opt/openssl@3/lib",
        "/opt/homebrew/opt/openssl/lib",
        "/usr/local/opt/openssl@3/lib",
        "/usr/local/opt/openssl/lib",
    ] {
        let p = PathBuf::from(candidate);
        if p.is_dir() {
            dirs.push(p);
        }
    }
    dirs
}

fn find_windows_openssl_lib_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(dir) = std::env::var("OPENSSL_LIB_DIR") {
        let p = PathBuf::from(dir);
        if p.is_dir() {
            dirs.push(p);
        }
    }
    if let Ok(dir) = std::env::var("OPENSSL_DIR") {
        let base = PathBuf::from(dir);
        for sub in ["lib/VC/x64/MD", "lib"] {
            let p = base.join(sub);
            if p.is_dir() {
                dirs.push(p);
            }
        }
    }
    for candidate in [
        r"C:\Program Files\OpenSSL\lib\VC\x64\MD",
        r"C:\Program Files\OpenSSL\lib",
        r"C:\Program Files\OpenSSL-Win64\lib\VC\x64\MD",
        r"C:\Program Files\OpenSSL-Win64\lib",
        r"C:\vcpkg\installed\x64-windows\lib",
    ] {
        let p = PathBuf::from(candidate);
        if p.is_dir() {
            dirs.push(p);
        }
    }
    dirs
}

const CHILD_EXIT_PREFIX: &str = "__PACE_CHILD_EXIT__:";

/// Extracts the child process exit code if `compile_file` failed because the
/// executed binary exited with a non-zero status.
pub fn parse_child_exit_code(err: &str) -> Option<i32> {
    err.strip_prefix(CHILD_EXIT_PREFIX)
        .and_then(|s| s.trim().parse::<i32>().ok())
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
    if let Some(root) = workspace_root
        && let Ok(canon_root) = root.canonicalize()
        && let Ok(canon_file) = Path::new(path_str).canonicalize()
    {
        return !canon_file.starts_with(canon_root);
    }
    false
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
            if opts.json_diagnostics {
                println!("{}", reporter.to_json(&source_map));
            } else {
                reporter.emit_all(&source_map);
            }
        }
        return Err("Compilation failed due to syntax errors".to_string());
    }

    let cache_key = opts
        .cache_dir
        .filter(|_| !opts.check_only && !effective_is_lib)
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
    hir.resolve_traits(&mut tc.reporter);
    let target_file_id = opts
        .check_target_file
        .and_then(|target| find_file_id_in_source_map(&source_map, target));
    if let Err(e) = tc.check_program(&hir) {
        if !opts.capture_output {
            if !tc.reporter.has_errors() {
                let mut reporter = pace_errors::Reporter::new();
                reporter.report(pace_errors::Diagnostic::error(e));
                reporter.emit_all(&source_map);
            }
            tc.reporter.diagnostics.retain(|d| {
                !is_external_or_stdlib_warning(d, &source_map, opts.workspace_root, target_file_id)
            });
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
        println!("Library built successfully.");
        return Ok(String::new());
    }

    // 4. Build MIR
    let mut mir = MirBuilder::build_program(&hir, &mut tc);

    // 4.5 Optimize MIR
    pace_mir::opt::optimize_program(&mut mir);

    // 5. Generate C Code
    let mut codegen = CGenerator::new();
    let c_code = codegen.generate(&mir);
    let uses_tls = c_code.contains("pace_tls_");

    fs::create_dir_all(opts.output_dir)
        .map_err(|e| format!("Failed to create output dir: {}", e))?;
    let c_file = opts.output_dir.join(format!("{}.c", opts.output_name));
    fs::write(&c_file, c_code).map_err(|e| format!("Failed to write C file: {}", e))?;
    if opts.emit_c {
        println!("Emitted C to {}", c_file.display());
        return Ok(String::new());
    }

    let cache_key_for_deps = cache_key.clone();
    let (bin_file, cache_target) = if let (Some(cache_dir), Some(key)) = (opts.cache_dir, cache_key) {
        fs::create_dir_all(cache_dir)
            .map_err(|e| format!("Failed to create test cache dir: {}", e))?;
        let final_bin = cache_dir.join(format!("{}{}", key, exe_suffix));
        let tmp_bin = cache_dir.join(format!("{}.tmp.{}{}", key, std::process::id(), exe_suffix));
        (tmp_bin, Some((final_bin, cache_dir.join(format!("{}.ok", key)), had_warnings)))
    } else {
        (
            opts.output_dir
                .join(format!("{}{}", opts.output_name, exe_suffix)),
            None,
        )
    };

    let runtime_dir = shared_runtime_dir()?;
    let (compiler, compiler_kind) = resolve_c_compiler()?;
    let mut link_libs = mir.link_libs.clone();
    if uses_tls {
        let tls_libs: [&str; 2] = if cfg!(windows) && matches!(compiler_kind, CompilerKind::Msvc) {
            ["libssl", "libcrypto"]
        } else {
            ["ssl", "crypto"]
        };
        for lib in tls_libs {
            if !link_libs.iter().any(|l| l == lib) {
                link_libs.push(lib.to_string());
            }
        }
    }

    let link_items = resolve_link_items(&link_libs)?;

    let mut c_cmd = build_c_compile_command(
        &compiler,
        compiler_kind,
        &c_file,
        &bin_file,
        runtime_dir,
        opts.release,
        cfg!(windows),
        &link_items,
    );
    if let Some(pch) = ensure_runtime_pch(&compiler, compiler_kind, runtime_dir, opts.release) {
        match pch {
            PchArtifact::GccIncludeDir(dir) => {
                c_cmd.arg("-include").arg(dir.join("pace_runtime.h"));
            }
            PchArtifact::ClangPchFile(file) => {
                c_cmd.arg("-include-pch").arg(file);
            }
        }
    }
    if opts.capture_output {
        let out = c_cmd
            .output()
            .map_err(|e| format!("Failed to invoke C compiler '{}': {}", compiler.display(), e))?;
        if !out.status.success() {
            let _ = fs::remove_file(&bin_file);
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(if stderr.is_empty() {
                format!("C compilation failed ({})", compiler.display())
            } else {
                format!("C compilation failed ({}):\n{}", compiler.display(), stderr)
            });
        }
    } else {
        let status = c_cmd
            .status()
            .map_err(|e| format!("Failed to invoke C compiler '{}': {}", compiler.display(), e))?;

        if !status.success() {
            let _ = fs::remove_file(&bin_file);
            return Err(format!(
                "C compilation failed ({})",
                compiler.display()
            ));
        }
    }

    let final_bin = if let Some((target_bin, ok_marker, _has_warn)) = cache_target {
        if fs::rename(&bin_file, &target_bin).is_ok() {
            let _ = fs::write(&ok_marker, b"");
            if let (Some(cache_dir), Some(entry_id), Some(key)) =
                (opts.cache_dir, entry_cache_id.as_ref(), cache_key_for_deps.as_ref())
            {
                write_preparse_cache_deps(
                    cache_dir,
                    entry_id,
                    key,
                    &source_map,
                    opts.release,
                    cfg!(windows),
                );
            }
            target_bin
        } else {
            bin_file
        }
    } else {
        bin_file
    };

    if !opts.run {
        let file_name = opts.file_path.file_name().unwrap_or_default().to_string_lossy();
        let display_bin = std::env::current_dir()
            .ok()
            .and_then(|cwd| final_bin.strip_prefix(&cwd).ok().map(|p| p.to_path_buf()))
            .unwrap_or_else(|| final_bin.clone());
        println!("build {} into {}", file_name, display_bin.display());
    }

    if opts.run {
        return run_compiled_binary(&final_bin, opts.run_args, opts.capture_output);
    }

    Ok(String::new())
}

pub fn format_source(source: &str, file_path: &Path) -> Result<String, String> {
    let mut source_map = std_snapshot().base_source_map.clone();
    let file_id = source_map.add_file(file_path.display().to_string(), source.to_string());

    let lexer = Lexer::new(source, file_id);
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

    Ok(pace_fmt::format_module(&module))
}

pub fn format_file(file_path: &Path, write: bool) -> Result<bool, String> {
    if !file_path.exists() {
        return Err(format!("File not found: {}", file_path.display()));
    }

    let source = fs::read_to_string(file_path)
        .map_err(|e| format!("Failed to read {}: {}", file_path.display(), e))?;
    let formatted = format_source(&source, file_path)?;
    let changed = source != formatted;

    if write {
        if changed {
            fs::write(file_path, formatted)
                .map_err(|e| format!("Failed to write {}: {}", file_path.display(), e))?;
        }
    } else {
        print!("{}", formatted);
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

    #[test]
    fn test_negative_compile_error_suite() {
        let neg_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../test/negative");
        let mut files = Vec::new();
        collect_pace_files_recursive(&neg_dir, &mut files);
        assert!(
            !files.is_empty(),
            "Expected negative tests under {}",
            neg_dir.display()
        );

        let overrides = std::collections::HashMap::new();
        let deps = std::collections::HashMap::new();

        for file in files {
            let src = fs::read_to_string(&file).unwrap();
            let expected_errors: Vec<String> = src
                .lines()
                .filter_map(|line| {
                    line.trim()
                        .strip_prefix("// expect-error:")
                        .map(|s| s.trim().to_string())
                })
                .collect();
            let expected_warnings: Vec<String> = src
                .lines()
                .filter_map(|line| {
                    line.trim()
                        .strip_prefix("// expect-warning:")
                        .map(|s| s.trim().to_string())
                })
                .collect();
            assert!(
                !expected_errors.is_empty() || !expected_warnings.is_empty(),
                "Negative test {} must declare at least one `// expect-error:` or `// expect-warning:` comment",
                file.display()
            );

            let (ast, _sm, parse_diags) =
                analyze_workspace(&file, &overrides, &deps).expect("workspace parse failed");
            let mut rendered = Vec::new();
            let mut failed = false;
            for d in &parse_diags {
                if d.severity == pace_errors::Severity::Error {
                    failed = true;
                }
                rendered.push(match d.code {
                    Some(c) => format!("[{}] {}", c.as_str(), d.message),
                    None => d.message.clone(),
                });
            }

            if parse_diags.is_empty() {
                let mut lowerer = LoweringContext::new();
                match lowerer.lower_program(ast) {
                    Ok(mut hir) => {
                        let mut tc = TypeChecker::new();
                        hir.resolve_traits(&mut tc.reporter);
                        let res = tc.check_program(&hir);
                        if res.is_err() || tc.reporter.has_errors() {
                            failed = true;
                        }
                        for d in &tc.reporter.diagnostics {
                            rendered.push(match d.code {
                                Some(c) => format!("[{}] {}", c.as_str(), d.message),
                                None => d.message.clone(),
                            });
                        }
                        if let Err(err_msg) = res {
                            rendered.push(err_msg);
                        }
                    }
                    Err(err_msg) => {
                        failed = true;
                        rendered.push(err_msg);
                    }
                }
            }

            if !expected_errors.is_empty() {
                assert!(
                    failed,
                    "Negative test {} unexpectedly succeeded; diagnostics={:?}",
                    file.display(),
                    rendered
                );
            }
            let joined = rendered.join("\n");
            for exp in expected_errors.iter().chain(expected_warnings.iter()) {
                assert!(
                    joined.contains(exp.as_str()),
                    "Negative test {} missing expected error '{}'. Actual diagnostics:\n{}",
                    file.display(),
                    exp,
                    joined
                );
            }
        }
    }

    #[test]
    fn test_fmt_roundtrip_all_tests() {
        let tests_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../test");
        let mut files = Vec::new();
        for sub in ["corelib", "language", "runtime"] {
            collect_pace_files_recursive(&tests_root.join(sub), &mut files);
        }
        assert!(
            files.len() >= 30,
            "Expected test files under {}",
            tests_root.display()
        );

        for file in files {
            let src = fs::read_to_string(&file).unwrap();
            let formatted_once = format_source(&src, &file)
                .unwrap_or_else(|e| panic!("First format failed for {}: {}", file.display(), e));
            let formatted_twice = format_source(&formatted_once, &file).unwrap_or_else(|e| {
                panic!(
                    "Formatted output failed to re-parse for {}: {}",
                    file.display(),
                    e
                )
            });
            assert_eq!(
                formatted_twice,
                formatted_once,
                "pace fmt is not idempotent for {}",
                file.display()
            );
        }
    }

    #[test]
    fn test_circular_import_diagnostic() {
        let mut graph = DependencyGraph::default();
        graph.add_edge("a".to_string(), "b".to_string());
        graph.add_edge("b".to_string(), "c".to_string());
        graph.add_edge("c".to_string(), "a".to_string());
        let err = graph
            .topological_sort(&["a".to_string(), "b".to_string(), "c".to_string()])
            .unwrap_err();
        assert_eq!(err, "Circular import detected: a -> b -> c -> a");
    }

    #[test]
    fn test_selective_import_errors() {
        let dir = std::env::temp_dir().join("pace_selective_import_err_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("mod_a.pace"),
            "fn alpha() -> int { return 1 }\nfn beta() -> int { return 2 }\n",
        )
        .unwrap();

        let check_err = |path: &PathBuf| -> String {
            let overrides = std::collections::HashMap::new();
            let deps = std::collections::HashMap::new();
            let (ast, _, _) = analyze_workspace(path, &overrides, &deps).unwrap();
            let mut lowerer = LoweringContext::new();
            let mut hir = lowerer.lower_program(ast).unwrap();
            let mut tc = TypeChecker::new();
            hir.resolve_traits(&mut tc.reporter);
            tc.check_program(&hir).unwrap_err()
        };

        // 1. show non-existent symbol
        let show_missing = dir.join("show_missing.pace");
        fs::write(&show_missing, "import mod_a show nope\nfn main() {}\n").unwrap();
        let err1 = check_err(&show_missing);
        assert!(
            err1.contains("does not export symbol 'nope'"),
            "unexpected error: {}",
            err1
        );

        // 2. hide on alias blocks access
        let alias_hidden = dir.join("alias_hidden.pace");
        fs::write(
            &alias_hidden,
            "import mod_a as m hide beta\nfn main() { let _ = m.beta() }\n",
        )
        .unwrap();
        let err2 = check_err(&alias_hidden);
        assert!(
            err2.contains("type errors") || err2.contains("hidden"),
            "unexpected error: {}",
            err2
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_dir_detection_helpers_and_auto_import_collision_safety() {
        let base = std::env::temp_dir().join(format!("pace_driver_testdir_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let test_dir = base.join("test");
        let neg_dir = test_dir.join("negative");
        let src_dir = base.join("src");
        fs::create_dir_all(&neg_dir).unwrap();
        fs::create_dir_all(&src_dir).unwrap();

        let helper = test_dir.join("helper.pace");
        let entry = test_dir.join("test.pace");
        let pkg_named_entry = test_dir.join("my_pkg.pace");
        let pkg_lib = src_dir.join("lib.pace");
        let neg_file = neg_dir.join("bad.pace");
        let inline_neg = test_dir.join("inline_neg.pace");
        let src_test_named = src_dir.join("test.pace");

        fs::write(&helper, "fn helperFn() -> int { return 1 }\n").unwrap();
        fs::write(&entry, "fn main() {\n    assertEq<int>(1, 1)\n}\n").unwrap();
        fs::write(&pkg_lib, "fn pkgVal() -> int { return 7 }\n").unwrap();
        fs::write(
            &pkg_named_entry,
            "import my_pkg\nfn main() {\n    assertEq<int>(pkgVal(), 7)\n}\n",
        )
        .unwrap();
        fs::write(&neg_file, "fn main() {}\n").unwrap();
        fs::write(&inline_neg, "// expect-error: [E001]\nfn main() {}\n").unwrap();
        fs::write(&src_test_named, "fn main() {}\n").unwrap();

        assert!(is_in_test_dir(&entry));
        assert!(is_in_test_dir(&helper));
        assert!(!is_in_test_dir(&src_test_named));

        assert!(!is_test_entry_file(&helper));
        assert!(is_test_entry_file(&entry));
        assert!(is_test_entry_file(&pkg_named_entry));
        assert!(!is_test_entry_file(&neg_file));
        assert!(!is_test_entry_file(&inline_neg));
        assert!(!is_test_entry_file(&src_test_named));

        // Verify test/test.pace auto-imports std/test without self-cycle or module collision.
        let overrides = std::collections::HashMap::new();
        let mut deps = std::collections::HashMap::new();
        deps.insert("my_pkg".to_string(), base.clone());
        let (ast_test, _sm1, diags1) = analyze_workspace(&entry, &overrides, &deps).unwrap();
        assert!(diags1.is_empty(), "unexpected diags: {:?}", diags1);
        let mut lower1 = LoweringContext::new();
        let mut hir1 = lower1.lower_program(ast_test).unwrap();
        let mut tc1 = TypeChecker::new();
        hir1.resolve_traits(&mut tc1.reporter);
        tc1.check_program(&hir1).unwrap();

        // Verify test/my_pkg.pace can import package `my_pkg` cleanly.
        let (ast_pkg, _sm2, diags2) =
            analyze_workspace(&pkg_named_entry, &overrides, &deps).unwrap();
        assert!(diags2.is_empty(), "unexpected diags: {:?}", diags2);
        let mut lower2 = LoweringContext::new();
        let mut hir2 = lower2.lower_program(ast_pkg).unwrap();
        let mut tc2 = TypeChecker::new();
        hir2.resolve_traits(&mut tc2.reporter);
        tc2.check_program(&hir2).unwrap();

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_resolve_c_compiler_and_build_commands() {
        let base = std::env::temp_dir().join(format!("pace_cc_resolve_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let dir1 = base.join("bin1");
        let dir2 = base.join("bin2");
        fs::create_dir_all(&dir1).unwrap();
        fs::create_dir_all(&dir2).unwrap();

        fs::write(dir1.join("gcc"), "").unwrap();
        fs::write(dir2.join("cc"), "").unwrap();
        fs::write(dir2.join("clang"), "").unwrap();
        fs::write(dir2.join("cl.exe"), "").unwrap();

        let path_var = std::env::join_paths([&dir1, &dir2]).unwrap();

        // Unix prefers cc -> clang -> gcc even if gcc is earlier in PATH
        let (cc_path, cc_kind) =
            resolve_c_compiler_with(None, Some(path_var.as_os_str()), false, false).unwrap();
        assert_eq!(cc_path, dir2.join("cc"));
        assert_eq!(cc_kind, CompilerKind::GnuLike);

        // Windows MSVC prefers cl.exe over clang/gcc
        let (msvc_path, msvc_kind) =
            resolve_c_compiler_with(None, Some(path_var.as_os_str()), true, true).unwrap();
        assert_eq!(msvc_path, dir2.join("cl.exe"));
        assert_eq!(msvc_kind, CompilerKind::Msvc);

        // Explicit CC override wins
        let (override_path, override_kind) =
            resolve_c_compiler_with(Some("clang"), Some(path_var.as_os_str()), false, false)
                .unwrap();
        assert_eq!(override_path, dir2.join("clang"));
        assert_eq!(override_kind, CompilerKind::GnuLike);

        // Invalid CC returns an explicit error
        assert!(
            resolve_c_compiler_with(Some("missing-cc"), Some(path_var.as_os_str()), false, false)
                .is_err()
        );

        let rt_dir = base.join("rt");
        let c_file = base.join("out/app.c");
        let msvc_bin = base.join("out/app.exe");
        let msvc_links = resolve_link_items(&["sqlite3".to_string()]).unwrap();
        let msvc_cmd = build_c_compile_command(
            &msvc_path,
            CompilerKind::Msvc,
            &c_file,
            &msvc_bin,
            &rt_dir,
            true,
            true,
            &msvc_links,
        );
        let msvc_args: Vec<String> = msvc_cmd
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert!(msvc_args.contains(&"/nologo".to_string()));
        assert!(msvc_args.contains(&"/O2".to_string()));
        assert!(msvc_args.iter().any(|a| a.starts_with("/Fo:") && a.ends_with("app.obj")));
        assert!(msvc_args.iter().any(|a| a.starts_with("/Fe:") && a.ends_with("app.exe")));
        assert!(msvc_args.contains(&"sqlite3.lib".to_string()));
        assert!(!msvc_args.contains(&"-lpthread".to_string()));

        let unix_bin = base.join("out/app");
        let gnu_links = resolve_link_items(&["sqlite3".to_string()]).unwrap();
        let gnu_cmd = build_c_compile_command(
            &cc_path,
            CompilerKind::GnuLike,
            &c_file,
            &unix_bin,
            &rt_dir,
            false,
            false,
            &gnu_links,
        );
        let gnu_args: Vec<String> = gnu_cmd
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert!(gnu_args.contains(&"-O0".to_string()));
        assert!(gnu_args.contains(&"-pipe".to_string()));
        assert!(gnu_args.contains(&"-lpthread".to_string()));
        assert!(gnu_args.contains(&"-lm".to_string()));
        assert!(gnu_args.contains(&"-lsqlite3".to_string()));

        let gnu_rel_cmd = build_c_compile_command(
            &cc_path,
            CompilerKind::GnuLike,
            &c_file,
            &unix_bin,
            &rt_dir,
            true,
            false,
            &[],
        );
        let gnu_rel_args: Vec<String> = gnu_rel_cmd
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert!(gnu_rel_args.contains(&"-O3".to_string()));
        assert!(gnu_rel_args.contains(&"-ffunction-sections".to_string()));
        assert!(gnu_rel_args.contains(&"-fdata-sections".to_string()));
        if cfg!(target_os = "macos") {
            assert!(gnu_rel_args.contains(&"-Wl,-dead_strip".to_string()));
        } else {
            assert!(gnu_rel_args.contains(&"-Wl,--gc-sections".to_string()));
            assert!(gnu_rel_args.contains(&"-s".to_string()));
        }

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_portable_link_items_and_pkg_config() {
        let base = std::env::temp_dir().join(format!("pace_portable_link_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let lib_dir = base.join("custom_lib_dir");
        fs::create_dir_all(&lib_dir).unwrap();

        // 1. Plain names, -l<name>, -L<dir>, /LIBPATH:<dir>, file paths, dir paths, frameworks
        let raw_links = vec![
            "m".to_string(),
            "-lsqlite3".to_string(),
            "-L/opt/homebrew/lib".to_string(),
            "-L /usr/local/lib".to_string(),
            format!("/LIBPATH:{}", lib_dir.display()),
            lib_dir.to_string_lossy().to_string(),
            "/tmp/libfoo.a".to_string(),
            "-framework CoreFoundation".to_string(),
            "-Wl,-rpath,/opt/lib".to_string(),
        ];
        let items = resolve_link_items_with(&raw_links, "pkg-config").unwrap();
        assert_eq!(
            items,
            vec![
                LinkItem::LibName("m".to_string()),
                LinkItem::LibName("sqlite3".to_string()),
                LinkItem::SearchPath("/opt/homebrew/lib".to_string()),
                LinkItem::SearchPath("/usr/local/lib".to_string()),
                LinkItem::SearchPath(lib_dir.to_string_lossy().to_string()),
                LinkItem::SearchPath(lib_dir.to_string_lossy().to_string()),
                LinkItem::LibFile("/tmp/libfoo.a".to_string()),
                LinkItem::Framework("CoreFoundation".to_string()),
                LinkItem::RawFlag("-Wl,-rpath,/opt/lib".to_string()),
            ]
        );

        let cc_path = PathBuf::from("cc");
        let c_file = base.join("app.c");
        let gnu_cmd = build_c_compile_command(
            &cc_path,
            CompilerKind::GnuLike,
            &c_file,
            &base.join("app"),
            &base,
            false,
            false,
            &items,
        );
        let gnu_args: Vec<String> = gnu_cmd
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert!(gnu_args.contains(&"-lm".to_string()));
        assert!(gnu_args.contains(&"-lsqlite3".to_string()));
        assert!(!gnu_args.contains(&"-l-lsqlite3".to_string()));
        assert!(gnu_args.contains(&"-L/opt/homebrew/lib".to_string()));
        assert!(gnu_args.contains(&"-L/usr/local/lib".to_string()));
        assert!(gnu_args.contains(&"/tmp/libfoo.a".to_string()));
        assert!(gnu_args.windows(2).any(|w| w == ["-framework", "CoreFoundation"]));
        assert!(gnu_args.contains(&"-Wl,-rpath,/opt/lib".to_string()));

        let msvc_cmd = build_c_compile_command(
            &PathBuf::from("cl.exe"),
            CompilerKind::Msvc,
            &c_file,
            &base.join("app.exe"),
            &base,
            false,
            true,
            &items,
        );
        let msvc_args: Vec<String> = msvc_cmd
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert!(msvc_args.contains(&"m.lib".to_string()));
        assert!(msvc_args.contains(&"sqlite3.lib".to_string()));
        assert!(msvc_args.contains(&"/LIBPATH:/opt/homebrew/lib".to_string()));
        assert!(msvc_args.contains(&"/LIBPATH:/usr/local/lib".to_string()));
        assert!(msvc_args.contains(&"/tmp/libfoo.a".to_string()));
        assert!(!msvc_args.contains(&"-framework".to_string()));
        assert!(!msvc_args.contains(&"CoreFoundation".to_string()));
        assert!(!msvc_args.contains(&"-Wl,-rpath,/opt/lib".to_string()));

        // 2. Missing pkg-config binary falls back to LibName
        let fallback = resolve_link_items_with(
            &["pkg-config:sqlite3".to_string()],
            "/nonexistent-pkg-config-bin",
        )
        .unwrap();
        assert_eq!(fallback, vec![LinkItem::LibName("sqlite3".to_string())]);

        // 3. Empty pkg-config spec returns an error
        assert!(resolve_link_items_with(&["pkg-config:".to_string()], "pkg-config").is_err());

        // 4. Fake pkg-config script with quoted path & -L/-l flags
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let fake_pc = base.join("fake-pkg-config");
            fs::write(
                &fake_pc,
                "#!/bin/sh\nif [ \"$1\" = \"--libs\" ] && [ \"$2\" = \"sqlite3\" ]; then\n  echo '-L\"/opt/my libs/sqlite\" -lsqlite3 -pthread'\n  exit 0\nfi\necho 'Package not found' >&2\nexit 1\n",
            )
            .unwrap();
            let mut perms = fs::metadata(&fake_pc).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&fake_pc, perms).unwrap();

            let pc_items = resolve_link_items_with(
                &["pkg-config:sqlite3".to_string()],
                &fake_pc.to_string_lossy(),
            )
            .unwrap();
            assert_eq!(
                pc_items,
                vec![
                    LinkItem::SearchPath("/opt/my libs/sqlite".to_string()),
                    LinkItem::LibName("sqlite3".to_string()),
                    LinkItem::RawFlag("-pthread".to_string()),
                ]
            );

            let pc_err = resolve_link_items_with(
                &["pkg-config:missing_pkg".to_string()],
                &fake_pc.to_string_lossy(),
            )
            .unwrap_err();
            assert!(pc_err.contains("Package not found"), "{}", pc_err);
        }

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_std_namespace_prefix_and_no_collision() {
        let base = std::env::temp_dir().join(format!("pace_std_prefix_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        let main_only_std = base.join("main_bare.pace");
        fs::write(&main_only_std, "import io\nfn main() {}\n").unwrap();
        let err = analyze_workspace(
            &main_only_std,
            &std::collections::HashMap::new(),
            &std::collections::HashMap::new(),
        )
        .unwrap_err();
        assert!(err.contains("import std.io"), "{}", err);

        // Local `io.pace` coexists with `import std.io`
        fs::write(base.join("io.pace"), "fn localIo() -> int { return 99 }\n").unwrap();
        let main_both = base.join("main_both.pace");
        fs::write(
            &main_both,
            "import io\nimport std.io as std_io\nfn main() {\n    let _x = localIo()\n    let _e = std_io.File.exists(\"nope\")\n}\n",
        )
        .unwrap();
        let (ast, _sm, diags) = analyze_workspace(
            &main_both,
            &std::collections::HashMap::new(),
            &std::collections::HashMap::new(),
        )
        .unwrap();
        assert!(diags.is_empty(), "unexpected diags: {:?}", diags);
        let mut lower = LoweringContext::new();
        let mut hir = lower.lower_program(ast).unwrap();
        let mut tc = TypeChecker::new();
        hir.resolve_traits(&mut tc.reporter);
        tc.check_program(&hir).unwrap();

        let _ = fs::remove_dir_all(&base);
    }
}

