use std::fs;
use std::path::{Component, Path, PathBuf};

use pace_lexer::Lexer;
use pace_parser::Parser;

#[derive(Debug, Default)]
pub(crate) struct DependencyGraph {
    edges: std::collections::HashMap<String, Vec<String>>,
}

impl DependencyGraph {
    pub(crate) fn add_edge(&mut self, from: String, to: String) {
        self.edges.entry(from).or_default().push(to);
    }

    pub(crate) fn topological_sort(&self, modules: &[String]) -> Result<Vec<String>, String> {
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

fn read_package_field(manifest_path: &Path, field: &str) -> Option<String> {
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
            && let Some(rest) = trimmed.strip_prefix(field)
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

fn read_package_name(manifest_path: &Path) -> Option<String> {
    read_package_field(manifest_path, "name")
}

pub(crate) fn read_package_version(manifest_path: &Path) -> Option<String> {
    read_package_field(manifest_path, "version")
}

pub(crate) fn find_enclosing_package(file_path: &Path) -> Option<(String, PathBuf)> {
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

pub(crate) fn walk_up_for_std(start: &Path) -> Option<PathBuf> {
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

pub(crate) fn resolve_module_in_src(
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
    modules: &'a mut std::collections::BTreeMap<pace_span::Symbol, pace_ast::Module>,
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
    let mut modules = std::collections::BTreeMap::<pace_span::Symbol, pace_ast::Module>::new();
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

pub(crate) fn collect_pace_files_recursive(dir: &Path, out: &mut Vec<PathBuf>) {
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

