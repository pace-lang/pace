pub mod cache;
pub mod doc;
mod link;

use cache::*;
use link::*;

use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

const RUNTIME_LIB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/libpace_rt.a.gz"));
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

fn read_package_name(manifest_path: &Path) -> Option<String> {
    let content = fs::read_to_string(manifest_path).ok()?;
    let mut in_pkg_section = false;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with('[') {
            in_pkg_section = trimmed == "[package]";
            continue;
        }
        if (in_pkg_section || !content.contains("[package]"))
            && let Some(rest) = trimmed.strip_prefix("name")
        {
            let rest = rest.trim_start();
            if let Some(val) = rest.strip_prefix('=') {
                let val = val.trim().trim_matches('"').trim_matches('\'');
                if !val.is_empty() {
                    return Some(val.to_string());
                }
            }
        }
    }
    None
}

fn find_enclosing_package(file_path: &Path) -> Option<(String, PathBuf)> {
    let mut cur = if file_path.is_dir() {
        Some(file_path)
    } else {
        file_path.parent()
    };
    while let Some(dir) = cur {
        let manifest = dir.join("pace.toml");
        if manifest.is_file()
            && let Some(name) = read_package_name(&manifest)
        {
            return Some((name, dir.to_path_buf()));
        }
        cur = dir.parent();
    }
    None
}

fn is_pace_std_root(dir: &Path) -> bool {
    let manifest = dir.join("pace.toml");
    manifest.is_file()
        && dir.join("src/lib.pace").is_file()
        && read_package_name(&manifest).as_deref() == Some("pace_std")
}

fn walk_up_for_std(start: &Path) -> Option<PathBuf> {
    let mut cur = if start.is_dir() {
        Some(start)
    } else {
        start.parent()
    };
    while let Some(dir) = cur {
        if is_pace_std_root(dir) {
            return Some(dir.to_path_buf());
        }
        let std_sub = dir.join("std");
        if is_pace_std_root(&std_sub) {
            return Some(std_sub);
        }
        let pace_std_sub = dir.join("pace/std");
        if is_pace_std_root(&pace_std_sub) {
            return Some(pace_std_sub);
        }
        cur = dir.parent();
    }
    None
}

pub(crate) fn find_std_package_root(hint: Option<&Path>) -> Option<PathBuf> {
    if let Some(env_dir) = std::env::var_os("PACE_STD_DIR") {
        let p = PathBuf::from(env_dir);
        if is_pace_std_root(&p) {
            return Some(p);
        }
    }
    if let Some(h) = hint
        && let Some(found) = walk_up_for_std(h)
    {
        return Some(found);
    }
    if let Ok(cwd) = std::env::current_dir()
        && let Some(found) = walk_up_for_std(&cwd)
    {
        return Some(found);
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(found) = walk_up_for_std(&exe)
    {
        return Some(found);
    }
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        let home_std = home.join(".pace/std");
        if is_pace_std_root(&home_std) {
            return Some(home_std);
        }
    }
    let compile_time_std = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../std");
    if is_pace_std_root(&compile_time_std) {
        return Some(compile_time_std);
    }
    None
}

fn resolve_module_in_src(
    src_dir: &Path,
    segments: &[&str],
    self_canonical: &Path,
) -> Option<PathBuf> {
    if segments.is_empty() {
        let lib = src_dir.join("lib.pace");
        if lib.is_file() && lib.canonicalize().ok().as_deref() != Some(self_canonical) {
            return Some(lib);
        }
        return None;
    }
    let mut direct = src_dir.to_path_buf();
    for (i, seg) in segments.iter().enumerate() {
        if i == segments.len() - 1 {
            direct.push(format!("{}.pace", seg));
        } else {
            direct.push(seg);
        }
    }
    if direct.is_file() && direct.canonicalize().ok().as_deref() != Some(self_canonical) {
        return Some(direct);
    }
    let mut sub_lib = src_dir.to_path_buf();
    for seg in segments {
        sub_lib.push(seg);
    }
    sub_lib.push("lib.pace");
    if sub_lib.is_file() && sub_lib.canonicalize().ok().as_deref() != Some(self_canonical) {
        return Some(sub_lib);
    }
    None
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

struct ImportParseState<'a> {
    visited: &'a mut std::collections::HashMap<PathBuf, String>,
    modules: &'a mut std::collections::HashMap<pace_span::Symbol, pace_ast::Module>,
    deps: &'a mut DependencyGraph,
    dependencies: &'a std::collections::HashMap<String, PathBuf>,
    source_map: &'a mut pace_span::SourceMap,
    overrides: &'a std::collections::HashMap<PathBuf, String>,
    all_diags: &'a mut Vec<pace_errors::Diagnostic>,
}

fn parse_file_and_imports(
    file_path: &Path,
    module_name_opt: Option<String>,
    current_pkg: Option<&str>,
    state: &mut ImportParseState<'_>,
) -> Result<String, String> {
    let canonical = file_path
        .canonicalize()
        .unwrap_or_else(|_| file_path.to_path_buf());
    if let Some(existing_mod) = state.visited.get(&canonical) {
        return Ok(existing_mod.clone());
    }

    let source = if let Some(text) = state
        .overrides
        .get(file_path)
        .or_else(|| state.overrides.get(&canonical))
    {
        text.clone()
    } else {
        fs::read_to_string(file_path)
            .map_err(|e| format!("Failed to read {}: {}", file_path.display(), e))?
    };
    let file_id = state
        .source_map
        .add_file(file_path.display().to_string(), source.clone());
    let lexer = Lexer::new(&source, file_id);
    let mut parser = Parser::new(lexer);
    let (mut ast, diags, comments) = parser.parse_program();
    state.all_diags.extend(diags);

    let mut injected_auto_test = false;
    if is_in_test_dir(file_path) && !is_compile_fail_fixture(file_path, &source) {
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
                || state.dependencies.contains_key(stem)
                || state.dependencies.contains_key(&sanitized_stem))
        {
            format!("__test_entry_{}", stem)
        } else {
            stem.to_string()
        }
    });
    let module_name = sanitize_module_name(&raw_module_name);
    state.visited.insert(canonical.clone(), module_name.clone());

    for (decl_idx, decl) in ast.into_iter().enumerate() {
        let is_synthetic_auto_test = injected_auto_test && decl_idx == 0;
        module_decls.push(decl.clone());

        if let pace_ast::Decl::Import { path, span, .. } = &decl {
            let first_ident = &path[0].name;

            let mut is_stdlib_import = false;
            let mut import_path;
            let mut target_pkg: Option<String> = None;

            if first_ident.as_str() == "std" {
                let sub_segments: Vec<&str> = path[1..].iter().map(|i| i.name.as_str()).collect();
                let sub_name = sub_segments.join("/");
                let is_internal_submod = sub_segments.first().is_some_and(|s| s.starts_with('_'));
                let Some(std_root) = find_std_package_root(Some(file_path)) else {
                    state.all_diags.push(
                        pace_errors::Diagnostic::error(
                            "Could not locate Pace standard library package ('pace_std')"
                                .to_string(),
                        )
                        .with_span(*span)
                        .with_code(pace_errors::ErrorCode::UnresolvedImport)
                        .with_hint("set PACE_STD_DIR to the pace/std directory"),
                    );
                    continue;
                };
                let importer_in_std = std_root
                    .canonicalize()
                    .ok()
                    .is_some_and(|cr| canonical.starts_with(&cr));

                if is_internal_submod && !importer_in_std {
                    state.all_diags.push(
                        pace_errors::Diagnostic::error(format!(
                            "Standard library module 'std.{}' is internal to pace_std",
                            sub_name.replace('/', ".")
                        ))
                        .with_span(*span)
                        .with_code(pace_errors::ErrorCode::UnresolvedImport),
                    );
                    continue;
                }

                if let Some(resolved_std) =
                    resolve_module_in_src(&std_root.join("src"), &sub_segments, &canonical)
                {
                    import_path = resolved_std;
                    is_stdlib_import = true;
                } else {
                    let display = if sub_name.is_empty() {
                        "std".to_string()
                    } else {
                        format!("std.{}", sub_name.replace('/', "."))
                    };
                    state.all_diags.push(
                        pace_errors::Diagnostic::error(format!(
                            "Unknown standard library module '{}'",
                            display
                        ))
                        .with_span(*span)
                        .with_code(pace_errors::ErrorCode::UnresolvedImport)
                        .with_hint(
                            "check the standard library module name (e.g., 'std.io', 'std.json', 'std.http')",
                        ),
                    );
                    continue;
                }
            } else {
                // 1. Try to resolve locally relative to current file
                let parent_dir = file_path
                    .parent()
                    .ok_or_else(|| format!("Invalid file path: {:?}", file_path))?;
                let segs: Vec<&str> = path.iter().map(|i| i.name.as_str()).collect();
                import_path = parent_dir.to_path_buf();
                for (i, seg) in segs.iter().enumerate() {
                    if i == segs.len() - 1 {
                        import_path.push(format!("{}.pace", seg));
                    } else {
                        import_path.push(seg);
                    }
                }
                let resolves_to_self =
                    |candidate: &Path| candidate.canonicalize().ok().as_ref() == Some(&canonical);
                let mut local_found = !is_synthetic_auto_test
                    && import_path.exists()
                    && !resolves_to_self(&import_path);
                if !is_synthetic_auto_test && !local_found {
                    let mut lib_fallback = parent_dir.to_path_buf();
                    for seg in &segs {
                        lib_fallback.push(seg);
                    }
                    lib_fallback.push("lib.pace");
                    if lib_fallback.exists() && !resolves_to_self(&lib_fallback) {
                        import_path = lib_fallback;
                        local_found = true;
                    }
                }

                // 2. Try enclosing package's own `src/` root (`import <pkg>.<mod>` or `import <mod>`)
                let mut resolved_path_exists = local_found;
                if !is_synthetic_auto_test
                    && !resolved_path_exists
                    && let Some((pkg_name, pkg_root)) = find_enclosing_package(file_path)
                {
                    let pkg_src = pkg_root.join("src");
                    if first_ident.as_str() == pkg_name {
                        if let Some(found) = resolve_module_in_src(&pkg_src, &segs[1..], &canonical)
                        {
                            import_path = found;
                            resolved_path_exists = true;
                            target_pkg = Some(pkg_name);
                        }
                    } else if let Some(found) = resolve_module_in_src(&pkg_src, &segs, &canonical) {
                        import_path = found;
                        resolved_path_exists = true;
                    }
                }

                // 3. Try declared dependencies (`state.dependencies`)
                if !is_synthetic_auto_test
                    && !resolved_path_exists
                    && let Some(pkg_path) = state.dependencies.get(&first_ident.to_string())
                {
                    target_pkg = Some(first_ident.to_string());
                    if let Some(found) =
                        resolve_module_in_src(&pkg_path.join("src"), &segs[1..], &canonical)
                    {
                        import_path = found;
                        resolved_path_exists = true;
                    } else {
                        import_path = pkg_path
                            .join("src")
                            .join(format!("{}.pace", segs[1..].join("/")));
                    }
                }

                if !resolved_path_exists {
                    if path.len() == 1
                        && let Some(std_root) = find_std_package_root(Some(file_path))
                        && resolve_module_in_src(
                            &std_root.join("src"),
                            &[first_ident.as_str()],
                            &canonical,
                        )
                        .is_some()
                    {
                        state.all_diags.push(
                            pace_errors::Diagnostic::error(format!(
                                "Could not resolve import '{}'",
                                first_ident
                            ))
                            .with_span(*span)
                            .with_code(pace_errors::ErrorCode::UnresolvedImport)
                            .with_hint(format!(
                                "built-in standard library modules must use the 'std.' prefix: 'import std.{}'",
                                first_ident
                            )),
                        );
                        continue;
                    }
                    let import_name = path
                        .iter()
                        .map(|i| i.name.as_str())
                        .collect::<Vec<_>>()
                        .join(".");
                    state.all_diags.push(
                        pace_errors::Diagnostic::error(format!(
                            "Could not resolve import '{}' (tried {})",
                            import_name,
                            import_path.display()
                        ))
                        .with_span(*span)
                        .with_code(pace_errors::ErrorCode::UnresolvedImport),
                    );
                    continue;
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

            let actual_imported_mod = match parse_file_and_imports(
                &import_path,
                Some(imported_module_name.clone()),
                next_pkg,
                state,
            ) {
                Ok(m) => m,
                Err(err) => {
                    state.all_diags.push(
                        pace_errors::Diagnostic::error(err)
                            .with_span(*span)
                            .with_code(pace_errors::ErrorCode::UnresolvedImport),
                    );
                    continue;
                }
            };
            state
                .deps
                .add_edge(module_name.clone(), actual_imported_mod.clone());
            if actual_imported_mod != base_imported_name
                && let Some(pace_ast::Decl::Import { path, .. }) = module_decls.last_mut()
            {
                let span = path
                    .first()
                    .map(|i| i.span)
                    .unwrap_or(pace_span::Span::DUMMY);
                *path = vec![pace_ast::Ident {
                    name: pace_span::intern(&actual_imported_mod),
                    span,
                }];
            }
        }
    }

    state.modules.insert(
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

    let mut state = ImportParseState {
        visited: &mut visited,
        modules: &mut modules,
        deps: &mut deps,
        dependencies,
        source_map: &mut source_map,
        overrides,
        all_diags: &mut all_diags,
    };

    parse_file_and_imports(file_path, None, None, &mut state)?;

    let module_names: Vec<pace_span::Symbol> = modules.keys().cloned().collect();
    let module_names_str: Vec<String> = module_names.iter().map(|n| n.to_string()).collect();
    let module_order_str = match deps.topological_sort(&module_names_str) {
        Ok(order) => order,
        Err(err) => {
            all_diags.push(
                pace_errors::Diagnostic::error(err)
                    .with_code(pace_errors::ErrorCode::CircularImport),
            );
            let mut fallback = module_names_str;
            fallback.sort();
            fallback
        }
    };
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
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|ent| ent.path()))
        .collect();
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
    let Some(content) = read_source_with_overrides(candidate, canonical_candidate, overrides)
    else {
        return false;
    };
    content.lines().any(|line| {
        let trimmed = line.trim_start();
        trimmed.starts_with("import ")
            && target_tokens
                .iter()
                .any(|tok| trimmed.contains(tok.as_str()))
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
        if !require_import_hint || file_mentions_import(&p, &canon, &target_tokens, overrides) {
            raw_candidates.push(p);
        }
    };

    if let Some(root) = workspace_root {
        let src_dir = root.join("src");
        let in_src = file_path.starts_with(&src_dir)
            || canonical_target
                .starts_with(src_dir.canonicalize().unwrap_or_else(|_| src_dir.clone()));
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

    let (program, source_map, diagnostics) = analyze_workspace(file_path, overrides, dependencies)?;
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

    fs::create_dir_all(opts.output_dir)
        .map_err(|e| format!("Failed to create output dir: {}", e))?;
    if opts.emit_c {
        let c_code = codegen.generate(&mir);
        let c_file = opts.output_dir.join(format!("{}.c", opts.output_name));
        fs::write(&c_file, c_code).map_err(|e| format!("Failed to write C file: {}", e))?;
        println!("Emitted C to {}", c_file.display());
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
    let build_tmp_dir = std::env::temp_dir().join(format!(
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

    let cache_key_for_deps = cache_key.clone();
    let (bin_file, cache_target) = if let (Some(cache_dir), Some(key)) = (opts.cache_dir, cache_key)
    {
        fs::create_dir_all(cache_dir)
            .map_err(|e| format!("Failed to create test cache dir: {}", e))?;
        let final_bin = cache_dir.join(format!("{}{}", key, exe_suffix));
        let tmp_bin = cache_dir.join(format!("{}.tmp.{}{}", key, std::process::id(), exe_suffix));
        (
            tmp_bin,
            Some((
                final_bin,
                cache_dir.join(format!("{}.ok", key)),
                had_warnings,
            )),
        )
    } else {
        (
            opts.output_dir
                .join(format!("{}{}", opts.output_name, exe_suffix)),
            None,
        )
    };

    let runtime_dir = shared_runtime_dir()?;
    let (compiler, compiler_kind) = resolve_c_compiler()?;
    let link_libs = mir.link_libs.clone();

    let link_items = resolve_link_items(&link_libs)?;
    let pch_artifact = ensure_runtime_pch(&compiler, compiler_kind, runtime_dir, opts.release);

    let obj_cache_dir = opts
        .cache_dir
        .map(|d| d.join("tu_objs"))
        .unwrap_or_else(|| opts.output_dir.join(".pace-cache"));
    fs::create_dir_all(&obj_cache_dir)
        .map_err(|e| format!("Failed to create object cache dir: {}", e))?;

    let (header_hash, std_header_hash) = {
        use sha2::{Digest, Sha256};
        let mut base = Sha256::new();
        base.update(toolchain_cache_prefix().as_bytes());
        base.update(compiler.to_string_lossy().as_bytes());
        base.update([if opts.release { 1u8 } else { 0u8 }]);
        if let Ok(cflags) = std::env::var("CFLAGS") {
            base.update(cflags.as_bytes());
        }
        let mut full = base.clone();
        full.update(generated.header.as_bytes());

        let mut std_h = base;
        for line in generated.header.lines() {
            if is_std_relevant_header_line(line) {
                std_h.update(line.as_bytes());
                std_h.update(b"\n");
            }
        }
        (hex_digest(full), hex_digest(std_h))
    };

    let obj_ext = if matches!(compiler_kind, CompilerKind::Msvc) {
        "obj"
    } else {
        "o"
    };

    let mut obj_files = Vec::with_capacity(generated.units.len());
    let mut dirty_units: Vec<(usize, PathBuf, PathBuf)> = Vec::new();
    for (idx, unit) in generated.units.iter().enumerate() {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        let unit_hdr_hash = if unit.name == "std" || unit.name.starts_with("std_") {
            &std_header_hash
        } else {
            &header_hash
        };
        h.update(unit_hdr_hash.as_bytes());
        h.update(unit.c_source.as_bytes());
        let tu_hash = hex_digest(h);
        let obj_path = obj_cache_dir.join(format!("{}-{}.{}", unit.name, &tu_hash[..16], obj_ext));
        if !obj_path.is_file() {
            let c_path = build_tmp_dir.join(format!("{}_{}.c", idx, unit.name));
            fs::write(&c_path, &unit.c_source)
                .map_err(|e| format!("Failed to write {}: {}", c_path.display(), e))?;
            dirty_units.push((idx, c_path, obj_path.clone()));
        }
        obj_files.push(obj_path);
    }

    if !dirty_units.is_empty() {
        let max_workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .clamp(1, 8)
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
                        let tmp_obj = obj_cache_dir.join(format!(
                            ".tmp.{}.{}.{}.{}",
                            pid, build_seq, unit_idx, obj_ext
                        ));
                        let mut cmd = build_c_object_command(&CObjectCompileSpec {
                            compiler: &compiler,
                            kind: compiler_kind,
                            c_file: c_path,
                            obj_file: &tmp_obj,
                            include_dir: &build_tmp_dir,
                            runtime_dir,
                            release: opts.release,
                        });
                        if let Some(ref pch) = pch_artifact {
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
                        let res = if opts.capture_output {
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
        if opts.cache_dir.is_some() {
            prune_obj_cache(&obj_cache_dir, 512, 256 * 1024 * 1024);
        }
    }

    let mut link_cmd = build_c_link_command(&CLinkSpec {
        compiler: &compiler,
        kind: compiler_kind,
        obj_files: &obj_files,
        bin_file: &bin_file,
        runtime_dir,
        release: opts.release,
        is_windows: cfg!(windows),
        link_items: &link_items,
    });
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
            if let (Some(cache_dir), Some(entry_id), Some(key)) = (
                opts.cache_dir,
                entry_cache_id.as_ref(),
                cache_key_for_deps.as_ref(),
            ) {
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
        let file_name = opts
            .file_path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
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
    let mut source_map = pace_span::SourceMap::new();
    let file_id = source_map.add_file(file_path.display().to_string(), source.to_string());

    let lexer = Lexer::new(source, file_id);
    let mut parser = Parser::new(lexer);

    let (ast, diags, comments) = parser.parse_program();
    if !diags.is_empty() {
        let mut reporter = pace_errors::Reporter::new();
        for mut diag in diags {
            match diag.span {
                None => {
                    diag.span = Some(pace_span::Span::new(file_id, 0, 0));
                }
                Some(s) if s.file_id == pace_span::FileId::DUMMY => {
                    diag.span = Some(pace_span::Span::new(file_id, s.start, s.end));
                }
                _ => {}
            }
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

fn is_std_relevant_header_line(line: &str) -> bool {
    let t = line.trim();
    if t.is_empty()
        || t.starts_with('#')
        || t.starts_with("typedef ")
        || t.starts_with("struct ")
        || t.starts_with("static ")
        || t.starts_with("/*")
        || t == "}"
        || t == "};"
    {
        return true;
    }
    if t.contains("pace_main(") {
        return false;
    }
    // Keep runtime/std symbols and vtable/trait plumbing; exclude user module prototypes/globals.
    t.contains("std_") || t.contains("pace_") || t.contains("Pace") || !t.ends_with(';')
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

fn prune_obj_cache(dir: &Path, max_files: usize, max_bytes: u64) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(PathBuf, u64, std::time::SystemTime)> = Vec::new();
    let mut total_bytes = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with(".tmp.") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let len = meta.len();
        let mtime = meta.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        total_bytes = total_bytes.saturating_add(len);
        files.push((path, len, mtime));
    }
    if files.len() <= max_files && total_bytes <= max_bytes {
        return;
    }
    files.sort_by_key(|(_, _, mtime)| *mtime);
    let mut count = files.len();
    for (path, len, _) in files {
        if count <= max_files && total_bytes <= max_bytes {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            count = count.saturating_sub(1);
            total_bytes = total_bytes.saturating_sub(len);
        }
    }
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
    fn test_std_namespace_prefix_and_no_collision() {
        let base = std::env::temp_dir().join(format!("pace_std_prefix_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        let main_only_std = base.join("main_bare.pace");
        fs::write(&main_only_std, "import io\nfn main() {}\n").unwrap();
        let (_ast, _sm, diags) = analyze_workspace(
            &main_only_std,
            &std::collections::HashMap::new(),
            &std::collections::HashMap::new(),
        )
        .unwrap();
        assert!(
            diags.iter().any(|d| {
                d.code == Some(pace_errors::ErrorCode::UnresolvedImport)
                    && d.span.is_some()
                    && d.hint
                        .as_deref()
                        .is_some_and(|h| h.contains("import std.io"))
            }),
            "expected spanned UnresolvedImport diagnostic with std.io hint, got: {:?}",
            diags
        );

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

    #[test]
    fn test_multiple_unresolved_imports_all_reported_with_spans() {
        let base =
            std::env::temp_dir().join(format!("pace_multi_import_err_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        let main_path = base.join("main.pace");
        fs::write(
            &main_path,
            "import missing_one\nimport std.does_not_exist\nimport io\nfn main() {}\n",
        )
        .unwrap();

        let (_ast, _sm, diags) = analyze_workspace(
            &main_path,
            &std::collections::HashMap::new(),
            &std::collections::HashMap::new(),
        )
        .unwrap();

        let _ = fs::remove_dir_all(&base);

        let import_errs: Vec<_> = diags
            .iter()
            .filter(|d| d.code == Some(pace_errors::ErrorCode::UnresolvedImport))
            .collect();
        assert_eq!(
            import_errs.len(),
            3,
            "expected all 3 unresolved imports to be reported, got: {:?}",
            diags
        );
        assert!(import_errs.iter().all(|d| d.span.is_some()));
        assert!(import_errs[0].message.contains("missing_one"));
        assert!(import_errs[1].message.contains("std.does_not_exist"));
        assert!(
            import_errs[2]
                .hint
                .as_deref()
                .is_some_and(|h| h.contains("import std.io"))
        );
    }

    #[test]
    fn test_std_header_filter_ignores_user_prototypes() {
        assert!(is_std_relevant_header_line("#include \"pace_runtime.h\""));
        assert!(is_std_relevant_header_line(
            "struct pace_12 { long long x; };"
        ));
        assert!(is_std_relevant_header_line(
            "long long std_io_print(struct PaceString* _0);"
        ));
        assert!(is_std_relevant_header_line(
            "void pace_12_deinit(void* ptr);"
        ));
        assert!(!is_std_relevant_header_line("long long pace_main(void);"));
        assert!(!is_std_relevant_header_line(
            "long long main_helper(long long _0);"
        ));
        assert!(!is_std_relevant_header_line(
            "extern long long main_counter;"
        ));
    }

    #[test]
    fn test_prune_obj_cache_bounds_count() {
        let base = std::env::temp_dir().join(format!("pace-prune-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        for i in 0..5 {
            fs::write(base.join(format!("u_{}.o", i)), b"1234").unwrap();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        prune_obj_cache(&base, 2, 1024 * 1024);
        let remaining = fs::read_dir(&base).unwrap().count();
        let _ = fs::remove_dir_all(&base);
        assert_eq!(remaining, 2);
    }
}
