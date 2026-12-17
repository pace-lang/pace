use tower_lsp::lsp_types::*;

use crate::Backend;

pub(crate) struct LspAnalysis {
    pub program: pace_ast::Program,
    pub source_map: pace_span::SourceMap,
    pub diagnostics: Vec<pace_errors::Diagnostic>,
    pub text: String,
    pub is_lib: bool,
    pub allow_missing_main: bool,
}

pub(crate) struct IdeAnalysis {
    pub hir: pace_hir::Program,
    pub tc: pace_ty::TypeChecker,
    pub source_map: pace_span::SourceMap,
    pub text: String,
    pub file_id: pace_span::FileId,
}

impl std::fmt::Debug for IdeAnalysis {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IdeAnalysis")
            .field("file_id", &self.file_id)
            .finish_non_exhaustive()
    }
}

pub(crate) fn uri_to_path(uri: &str) -> Option<std::path::PathBuf> {
    Url::parse(uri)
        .ok()
        .and_then(|url| url.to_file_path().ok())
        .or_else(|| uri.strip_prefix("file://").map(std::path::PathBuf::from))
}

impl Backend {
    pub(crate) async fn publish_diagnostics(&self, uri: String, text: String) {
        let analysis = {
            let docs = self.document_map.lock().await.clone();
            analyze_uri_context_with_error(&docs, &uri)
        };
        let lsp_diags = match analysis {
            Ok(a) => collect_diagnostics(&uri, &text, Some(a)),
            Err(err_msg) => vec![Diagnostic {
                range: find_import_error_range(&text, &err_msg),
                severity: Some(DiagnosticSeverity::ERROR),
                message: err_msg,
                ..Default::default()
            }],
        };

        if let Ok(url) = Url::parse(&uri) {
            self.client.publish_diagnostics(url, lsp_diags, None).await;
        }
    }

    pub(crate) async fn analyze_uri(
        &self,
        uri: &str,
    ) -> Option<(
        pace_ast::Program,
        pace_span::SourceMap,
        Vec<pace_errors::Diagnostic>,
        String,
    )> {
        let docs = self.document_map.lock().await.clone();
        analyze_uri_with_docs(&docs, uri)
    }

    pub(crate) async fn analyze_for_ide(
        &self,
        uri: &str,
        require_no_diags: bool,
    ) -> Option<std::sync::Arc<IdeAnalysis>> {
        let mut docs = self.document_map.lock().await.clone();
        if let Some(current_text) = docs.get(uri)
            && let Some((cached_text, cached_ide)) = self.ide_cache.lock().await.get(uri).cloned()
            && &cached_text == current_text
        {
            return Some(cached_ide);
        }
        let mut analysis = analyze_uri_context(&docs, uri);
        let has_errors = analysis.as_ref().is_none_or(|a| {
            a.diagnostics
                .iter()
                .any(|d| d.severity == pace_errors::Severity::Error)
        });
        if !has_errors {
            if let Some(ref a) = analysis {
                self.last_good_text
                    .lock()
                    .await
                    .insert(uri.to_string(), a.text.clone());
            }
        } else if require_no_diags {
            let good_text = self.last_good_text.lock().await.get(uri).cloned()?;
            docs.insert(uri.to_string(), good_text);
            analysis = analyze_uri_context(&docs, uri);
        }
        let analysis = analysis?;
        if require_no_diags
            && analysis
                .diagnostics
                .iter()
                .any(|d| d.severity == pace_errors::Severity::Error)
        {
            return None;
        }
        let file_path = uri_to_path(uri)?;
        let file_id = pace_driver::find_file_id_in_source_map(&analysis.source_map, &file_path)?;

        let mut lowerer = pace_hir::LoweringContext::new();
        let mut hir = lowerer.lower_program(analysis.program).ok()?;
        let mut tc = pace_ty::TypeChecker::new();
        tc.is_lib = analysis.is_lib;
        tc.allow_missing_main = analysis.allow_missing_main;
        hir.resolve_traits(&mut tc.reporter);
        let _ = tc.check_program(&hir);

        let ide = std::sync::Arc::new(IdeAnalysis {
            hir,
            tc,
            source_map: analysis.source_map,
            text: analysis.text.clone(),
            file_id,
        });
        if !has_errors {
            self.ide_cache.lock().await.insert(
                uri.to_string(),
                (analysis.text, std::sync::Arc::clone(&ide)),
            );
        }
        Some(ide)
    }
}

#[allow(dead_code)]
pub(crate) fn analyze_uri_with_docs(
    docs: &std::collections::HashMap<String, String>,
    uri: &str,
) -> Option<(
    pace_ast::Program,
    pace_span::SourceMap,
    Vec<pace_errors::Diagnostic>,
    String,
)> {
    let a = analyze_uri_context(docs, uri)?;
    Some((a.program, a.source_map, a.diagnostics, a.text))
}

fn format_diag_message(message: &str, hint: Option<&str>) -> String {
    match hint {
        Some(h) if !h.is_empty() => format!("{}\nhint: {}", message, h),
        _ => message.to_string(),
    }
}

fn to_lsp_code(code: Option<pace_errors::ErrorCode>) -> Option<NumberOrString> {
    code.map(|c| NumberOrString::String(c.as_str().to_string()))
}

fn to_lsp_related_info(
    source_map: &pace_span::SourceMap,
    labels: &[pace_errors::SecondaryLabel],
) -> Option<Vec<DiagnosticRelatedInformation>> {
    let mut infos = Vec::new();
    for lbl in labels {
        if let Some((path, src)) = source_map.get_file(lbl.span.file_id)
            && let Ok(uri) = Url::from_file_path(path)
        {
            infos.push(DiagnosticRelatedInformation {
                location: Location {
                    uri,
                    range: Range {
                        start: offset_to_position(src, lbl.span.start as usize),
                        end: offset_to_position(src, lbl.span.end as usize),
                    },
                },
                message: lbl.message.clone(),
            });
        }
    }
    if infos.is_empty() {
        None
    } else {
        Some(infos)
    }
}

pub(crate) fn collect_diagnostics(
    uri: &str,
    text: &str,
    analysis: Option<LspAnalysis>,
) -> Vec<Diagnostic> {
    let mut lsp_diags = Vec::new();
    let mut has_parse_error = false;

    if let Some(analysis) = analysis {
        let current_file_id = uri_to_path(uri).and_then(|file_path| {
            pace_driver::find_file_id_in_source_map(&analysis.source_map, &file_path)
        });

        for diag in analysis.diagnostics {
            let is_import_diag = matches!(
                diag.code,
                Some(
                    pace_errors::ErrorCode::UnresolvedImport
                        | pace_errors::ErrorCode::CircularImport
                )
            );
            if !is_import_diag && diag.severity == pace_errors::Severity::Error {
                has_parse_error = true;
            }

            let severity = match diag.severity {
                pace_errors::Severity::Warning => DiagnosticSeverity::WARNING,
                pace_errors::Severity::Note => DiagnosticSeverity::HINT,
                pace_errors::Severity::Error => DiagnosticSeverity::ERROR,
            };
            let message = format_diag_message(&diag.message, diag.hint.as_deref());
            let code = to_lsp_code(diag.code);
            let related_information =
                to_lsp_related_info(&analysis.source_map, &diag.secondary_labels);

            if let Some(span) = diag.span {
                if let Some(cf_id) = current_file_id
                    && span.file_id != cf_id
                {
                    continue;
                }

                let start = offset_to_position(text, span.start as usize);
                let end = offset_to_position(text, span.end as usize);
                lsp_diags.push(Diagnostic {
                    range: Range { start, end },
                    severity: Some(severity),
                    code,
                    message,
                    related_information,
                    ..Default::default()
                });
            } else {
                lsp_diags.push(Diagnostic {
                    range: Range {
                        start: Position {
                            line: 0,
                            character: 0,
                        },
                        end: Position {
                            line: 0,
                            character: 1,
                        },
                    },
                    severity: Some(severity),
                    code,
                    message,
                    ..Default::default()
                });
            }
        }

        if !has_parse_error {
            let mut lowerer = pace_hir::LoweringContext::new();
            if let Ok(mut hir) = lowerer.lower_program(analysis.program) {
                let mut tc = pace_ty::TypeChecker::new();
                tc.is_lib = analysis.is_lib;
                tc.allow_missing_main = analysis.allow_missing_main;
                hir.resolve_traits(&mut tc.reporter);
                let res = tc.check_program(&hir);
                for diag in &tc.reporter.diagnostics {
                    if let Some(span) = diag.span {
                        if let Some(cf_id) = current_file_id
                            && span.file_id != cf_id
                        {
                            continue;
                        }
                        let start = offset_to_position(text, span.start as usize);
                        let end = offset_to_position(text, span.end as usize);
                        let severity = match diag.severity {
                            pace_errors::Severity::Warning => DiagnosticSeverity::WARNING,
                            _ => DiagnosticSeverity::ERROR,
                        };
                        lsp_diags.push(Diagnostic {
                            range: Range { start, end },
                            severity: Some(severity),
                            code: to_lsp_code(diag.code),
                            message: format_diag_message(&diag.message, diag.hint.as_deref()),
                            related_information: to_lsp_related_info(
                                &analysis.source_map,
                                &diag.secondary_labels,
                            ),
                            ..Default::default()
                        });
                    }
                }
                if let Err(msg) = res
                    && !tc.reporter.has_errors()
                    && !lsp_diags
                        .iter()
                        .any(|d| d.severity == Some(DiagnosticSeverity::ERROR))
                {
                    lsp_diags.push(Diagnostic {
                        range: Range {
                            start: Position {
                                line: 0,
                                character: 0,
                            },
                            end: Position {
                                line: 0,
                                character: 1,
                            },
                        },
                        severity: Some(DiagnosticSeverity::ERROR),
                        message: msg,
                        ..Default::default()
                    });
                }
            }
        }
    }

    let expected_errors: Vec<&str> = text
        .lines()
        .filter_map(|l| l.trim().strip_prefix("// expect-error:").map(str::trim))
        .filter(|s| !s.is_empty())
        .collect();
    let expected_warnings: Vec<&str> = text
        .lines()
        .filter_map(|l| l.trim().strip_prefix("// expect-warning:").map(str::trim))
        .filter(|s| !s.is_empty())
        .collect();
    if !expected_errors.is_empty() || !expected_warnings.is_empty() {
        lsp_diags.retain(|d| {
            if d.severity == Some(DiagnosticSeverity::ERROR)
                && expected_errors.iter().any(|pat| d.message.contains(pat))
            {
                return false;
            }
            if d.severity == Some(DiagnosticSeverity::WARNING)
                && expected_warnings.iter().any(|pat| d.message.contains(pat))
            {
                return false;
            }
            true
        });
    }

    lsp_diags
}

fn find_import_error_range(text: &str, err_msg: &str) -> Range {
    // Try to locate the offending `import ...` line when an import fails to resolve
    if err_msg.contains("import") {
        let target_ident = err_msg
            .split('\'')
            .nth(1)
            .or_else(|| err_msg.split('"').nth(1));

        for (line_idx, line) in text.lines().enumerate() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("import ") {
                let matches = match target_ident {
                    Some(ident) => trimmed.contains(ident),
                    None => true,
                };
                if matches {
                    let end_col = line.encode_utf16().count() as u32;
                    return Range {
                        start: Position {
                            line: line_idx as u32,
                            character: 0,
                        },
                        end: Position {
                            line: line_idx as u32,
                            character: end_col,
                        },
                    };
                }
            }
        }
    }

    Range {
        start: Position {
            line: 0,
            character: 0,
        },
        end: Position {
            line: 0,
            character: 1,
        },
    }
}

pub(crate) fn resolve_dependencies_for_file(
    file_path: &std::path::Path,
) -> (
    std::collections::HashMap<String, std::path::PathBuf>,
    Option<std::path::PathBuf>,
    Option<String>,
) {
    let mut dependencies = std::collections::HashMap::new();
    let mut workspace_root = None;
    let mut current_pkg_name = None;

    if let Some(manifest_path) = pace_pkg::find_manifest(file_path)
        && let Some(root) = manifest_path.parent()
    {
        workspace_root = Some(root.to_path_buf());
        if let Ok(toml) = pace_pkg::parse_manifest(&manifest_path) {
            current_pkg_name = Some(toml.package.name.clone());
            dependencies.insert(toml.package.name.clone(), root.to_path_buf());

            // Collect local path dependencies directly from pace.toml so IDE features
            // work even before `pace.lock` is generated.
            let mut local_queue: Vec<(std::path::PathBuf, pace_pkg::PaceToml)> = Vec::new();
            let mut visited_roots = std::collections::HashSet::new();
            visited_roots.insert(root.canonicalize().unwrap_or_else(|_| root.to_path_buf()));
            local_queue.push((root.to_path_buf(), toml));
            let mut idx = 0;
            while idx < local_queue.len() {
                let (curr_root, curr_toml) = local_queue[idx].clone();
                idx += 1;
                for (dep_name, dep) in curr_toml
                    .dependencies
                    .iter()
                    .chain(curr_toml.dev_dependencies.iter())
                {
                    if let Some(rel_path) = dep.path() {
                        let dep_root = curr_root.join(rel_path);
                        let canon = dep_root.canonicalize().unwrap_or_else(|_| dep_root.clone());
                        dependencies
                            .entry(dep_name.clone())
                            .or_insert_with(|| dep_root.clone());
                        if visited_roots.insert(canon)
                            && let Ok(dep_toml) =
                                pace_pkg::parse_manifest(&dep_root.join("pace.toml"))
                        {
                            local_queue.push((dep_root, dep_toml));
                        }
                    }
                }
            }
        }
        let lockfile_path = root.join("pace.lock");
        if let Ok(lock) = pace_pkg::resolve::DependencyResolver::read_lockfile(&lockfile_path) {
            let cache = pace_pkg::cache::CacheManager::new();
            for (pkg_name, pkg_info) in &lock.packages {
                let mut pkg_path = cache.get_package_path(pkg_name, &pkg_info.version);
                if let Some(source) = &pkg_info.source
                    && let Some(local_path) = source.strip_prefix("local+")
                {
                    pkg_path = root.join(local_path);
                }
                dependencies.insert(pkg_name.clone(), pkg_path);
            }
        }
    }

    (dependencies, workspace_root, current_pkg_name)
}

pub(crate) fn analyze_uri_context(
    docs: &std::collections::HashMap<String, String>,
    uri: &str,
) -> Option<LspAnalysis> {
    analyze_uri_context_with_error(docs, uri).ok()
}

pub(crate) fn analyze_uri_context_with_error(
    docs: &std::collections::HashMap<String, String>,
    uri: &str,
) -> Result<LspAnalysis, String> {
    let file_path = uri_to_path(uri).ok_or_else(|| "Invalid document URI".to_string())?;

    let text = docs.get(uri).cloned().unwrap_or_default();
    let mut overrides = std::collections::HashMap::new();
    for (doc_uri, doc_text) in docs {
        if let Ok(url) = Url::parse(doc_uri)
            && let Ok(doc_path) = url.to_file_path()
        {
            overrides.insert(doc_path, doc_text.clone());
        }
    }

    let (dependencies, workspace_root, _) = resolve_dependencies_for_file(&file_path);

    let ctx = pace_driver::analyze_file_in_context(
        &file_path,
        &overrides,
        &dependencies,
        workspace_root.as_deref(),
    )?;
    let allow_missing_main = file_path.file_name().is_some_and(|n| n != "main.pace");
    let is_std_source = file_path
        .components()
        .any(|c| matches!(c, std::path::Component::Normal(n) if n == "std"))
        && file_path.components().any(
            |c| matches!(c, std::path::Component::Normal(n) if n == "src" || n == "pace-driver"),
        );

    Ok(LspAnalysis {
        program: ctx.program,
        source_map: ctx.source_map,
        diagnostics: ctx.diagnostics,
        text,
        is_lib: ctx.is_lib || is_std_source,
        allow_missing_main,
    })
}

pub(crate) fn offset_to_position(text: &str, offset: usize) -> Position {
    let mut line = 0;
    let mut col = 0;
    for (i, c) in text.char_indices() {
        if i >= offset {
            break;
        }
        if c == '\n' {
            line += 1;
            col = 0;
        } else {
            col += c.len_utf16() as u32;
        }
    }
    Position {
        line,
        character: col,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn test_offset_to_position_utf16() {
        let src = "let a = \"🚀\"\nasync fn foo() {}";
        // "🚀" is 4 UTF-8 bytes and 2 UTF-16 code units.
        let close_quote_offset = src.find("\"\n").unwrap();
        assert_eq!(
            offset_to_position(src, close_quote_offset),
            Position {
                line: 0,
                character: 11
            }
        );
        let async_offset = src.find("async").unwrap();
        assert_eq!(
            offset_to_position(src, async_offset),
            Position {
                line: 1,
                character: 0
            }
        );
    }

    #[test]
    fn test_submodule_diagnostics_resolve_entry_callers_and_exact_span() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("pace_lsp_diag_{}_{}", std::process::id(), unique));
        let src_dir = root.join("src");
        std::fs::create_dir_all(&src_dir).unwrap();

        std::fs::write(
            root.join("pace.toml"),
            "[package]\nname = \"lsp_diag_app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n",
        )
        .unwrap();

        let main_src = "import actors\nfn main() {\n    let _ = usedAsync()\n}\n";
        let actors_src = "export async fn usedAsync() -> Future<Unit> {}\nasync fn unusedHelper() -> Future<Unit> {}\n";
        std::fs::write(src_dir.join("main.pace"), main_src).unwrap();
        let actors_path = src_dir.join("actors.pace");
        std::fs::write(&actors_path, actors_src).unwrap();

        let actors_uri = Url::from_file_path(&actors_path).unwrap().to_string();
        let mut docs = HashMap::new();
        docs.insert(actors_uri.clone(), actors_src.to_string());

        let diags = collect_diagnostics(
            &actors_uri,
            actors_src,
            analyze_uri_context(&docs, &actors_uri),
        );
        let _ = std::fs::remove_dir_all(&root);

        assert!(
            !diags.iter().any(|d| d.message.contains("No 'main'")),
            "unexpected missing main error: {:?}",
            diags
        );
        assert!(
            !diags.iter().any(|d| d.message.contains("usedAsync")),
            "usedAsync is called from main.pace and must not warn: {:?}",
            diags
        );
        let unused = diags
            .iter()
            .find(|d| d.message.contains("`unusedHelper`"))
            .expect("expected unused warning for unusedHelper");
        assert_eq!(
            unused.range,
            Range {
                start: Position {
                    line: 1,
                    character: 9
                },
                end: Position {
                    line: 1,
                    character: 21
                }
            }
        );
    }

    #[test]
    fn test_sibling_and_library_unused_diagnostics() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("pace_lsp_ctx_{}_{}", std::process::id(), unique));
        let src_dir = root.join("src");
        let test_dir = root.join("test");
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::create_dir_all(&test_dir).unwrap();

        std::fs::write(
            root.join("pace.toml"),
            "[package]\nname = \"lsp_lib_pkg\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n",
        )
        .unwrap();

        let lib_src = "export fn publicApi() -> int { return 1 }\nfn deadPriv() {}\n";
        let lib_path = src_dir.join("lib.pace");
        std::fs::write(&lib_path, lib_src).unwrap();

        let helper_src = "export fn usedInTest() -> int { return 2 }\n";
        let helper_path = src_dir.join("helper.pace");
        std::fs::write(&helper_path, helper_src).unwrap();

        let test_helper_src = "export fn sharedFixture() -> int { return 42 }\n";
        let test_helper_path = test_dir.join("fixture.pace");
        std::fs::write(&test_helper_path, test_helper_src).unwrap();

        let test_src = "import lsp_lib_pkg.helper\nimport fixture\nfn main() {\n    let _ = usedInTest() + sharedFixture()\n}\n";
        std::fs::write(test_dir.join("helper_runner.pace"), test_src).unwrap();

        let orphan_src = "fn orphanFn() {}\n";
        let orphan_path = src_dir.join("orphan.pace");
        std::fs::write(&orphan_path, orphan_src).unwrap();

        let lib_uri = Url::from_file_path(&lib_path).unwrap().to_string();
        let helper_uri = Url::from_file_path(&helper_path).unwrap().to_string();
        let test_helper_uri = Url::from_file_path(&test_helper_path).unwrap().to_string();
        let orphan_uri = Url::from_file_path(&orphan_path).unwrap().to_string();
        let mut docs = HashMap::new();
        docs.insert(lib_uri.clone(), lib_src.to_string());
        docs.insert(helper_uri.clone(), helper_src.to_string());
        docs.insert(test_helper_uri.clone(), test_helper_src.to_string());
        docs.insert(orphan_uri.clone(), orphan_src.to_string());

        let lib_diags =
            collect_diagnostics(&lib_uri, lib_src, analyze_uri_context(&docs, &lib_uri));
        let helper_diags = collect_diagnostics(
            &helper_uri,
            helper_src,
            analyze_uri_context(&docs, &helper_uri),
        );
        let test_helper_diags = collect_diagnostics(
            &test_helper_uri,
            test_helper_src,
            analyze_uri_context(&docs, &test_helper_uri),
        );
        let orphan_diags = collect_diagnostics(
            &orphan_uri,
            orphan_src,
            analyze_uri_context(&docs, &orphan_uri),
        );
        let _ = std::fs::remove_dir_all(&root);

        assert!(
            !lib_diags.iter().any(|d| d.message.contains("publicApi")),
            "library public API should not warn unused: {:?}",
            lib_diags
        );
        assert!(
            lib_diags.iter().any(|d| d.message.contains("`deadPriv`")),
            "private dead function in lib.pace should warn: {:?}",
            lib_diags
        );
        assert!(
            !helper_diags
                .iter()
                .any(|d| d.message.contains("usedInTest")),
            "module imported by tests should not warn unused: {:?}",
            helper_diags
        );
        assert!(
            !test_helper_diags
                .iter()
                .any(|d| d.message.contains("sharedFixture") || d.message.contains("No 'main'")),
            "helper module in test/ should resolve test callers cleanly: {:?}",
            test_helper_diags
        );
        assert!(
            !orphan_diags.iter().any(|d| d.message.contains("No 'main'")),
            "standalone module should not emit missing main: {:?}",
            orphan_diags
        );
        assert!(
            orphan_diags
                .iter()
                .any(|d| d.message.contains("`orphanFn`")),
            "unimported module function should still warn unused: {:?}",
            orphan_diags
        );
    }

    #[test]
    fn test_unresolved_import_surfaces_error_on_import_line() {
        let root = std::env::temp_dir().join("pace_lsp_unresolved_import_test");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("pace.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n",
        )
        .unwrap();

        let main_path = root.join("src/main.pace");
        let main_src = "import sayHello\n\nfn main() {\n    println(\"hi\")\n}\n";
        std::fs::write(&main_path, main_src).unwrap();

        let uri = Url::from_file_path(&main_path).unwrap().to_string();
        let mut docs = HashMap::new();
        docs.insert(uri.clone(), main_src.to_string());

        let diags = collect_diagnostics(&uri, main_src, analyze_uri_context(&docs, &uri));
        let _ = std::fs::remove_dir_all(&root);

        assert!(
            diags.iter().any(|d| {
                d.range.start.line == 0
                    && d.message.contains("Could not resolve import")
                    && d.code == Some(NumberOrString::String("E010".to_string()))
            }),
            "expected E010 unresolved import diagnostic on line 0: {:?}",
            diags
        );
    }

    #[test]
    fn test_multiple_errors_in_same_block_all_reported() {
        let root = std::env::temp_dir().join("pace_lsp_multi_err_block_test");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("pace.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n",
        )
        .unwrap();

        let main_path = root.join("src/main.pace");
        let main_src =
            "fn main() {\n    sayHello(\"World\")\n    println(\"2 + 3 = ${add(2, 3)}\")\n}\n";
        std::fs::write(&main_path, main_src).unwrap();

        let uri = Url::from_file_path(&main_path).unwrap().to_string();
        let mut docs = HashMap::new();
        docs.insert(uri.clone(), main_src.to_string());

        let diags = collect_diagnostics(&uri, main_src, analyze_uri_context(&docs, &uri));
        let _ = std::fs::remove_dir_all(&root);

        assert!(
            diags.iter().any(|d| d.message.contains("sayHello")),
            "expected error for sayHello: {:?}",
            diags
        );
        assert!(
            diags.iter().any(|d| d.message.contains("add")),
            "expected error for add in the same block: {:?}",
            diags
        );
    }

    #[test]
    fn test_unresolved_import_still_reports_body_errors_without_unused_import_warning() {
        let root = std::env::temp_dir().join("pace_lsp_import_and_body_errs_test");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("pace.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n",
        )
        .unwrap();

        let main_path = root.join("src/main.pace");
        let main_src = "import missing_mod\n\nfn main() {\n    sayHello(\"World\")\n}\n";
        std::fs::write(&main_path, main_src).unwrap();

        let uri = Url::from_file_path(&main_path).unwrap().to_string();
        let mut docs = HashMap::new();
        docs.insert(uri.clone(), main_src.to_string());

        let diags = collect_diagnostics(&uri, main_src, analyze_uri_context(&docs, &uri));
        let _ = std::fs::remove_dir_all(&root);

        assert!(
            diags
                .iter()
                .any(|d| d.range.start.line == 0 && d.message.contains("missing_mod")),
            "expected import error on line 0: {:?}",
            diags
        );
        assert!(
            diags
                .iter()
                .any(|d| d.range.start.line == 3 && d.message.contains("sayHello")),
            "expected body error on line 3: {:?}",
            diags
        );
        assert!(
            !diags.iter().any(|d| d.message.contains("unused import")),
            "should not emit unused import warning for unresolved import: {:?}",
            diags
        );
    }
}
