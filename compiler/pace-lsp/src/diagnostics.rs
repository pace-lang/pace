use tower_lsp::lsp_types::*;

use crate::Backend;

impl Backend {
    pub(crate) async fn publish_diagnostics(&self, uri: String, text: String) {
        let analysis = self.analyze_uri(&uri).await;
        let lsp_diags = collect_diagnostics(&uri, &text, analysis);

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
}

pub(crate) fn collect_diagnostics(
    uri: &str,
    text: &str,
    analysis: Option<(
        pace_ast::Program,
        pace_span::SourceMap,
        Vec<pace_errors::Diagnostic>,
        String,
    )>,
) -> Vec<Diagnostic> {
    let mut lsp_diags = Vec::new();

    if let Some((ast, source_map, diags, _)) = analysis {
        let mut current_file_id = None;
        let mut is_non_main_file = false;
        if let Ok(url) = Url::parse(uri)
            && let Ok(file_path) = url.to_file_path()
        {
            current_file_id = source_map.get_file_id(&file_path.display().to_string());
            is_non_main_file = file_path.file_name().is_some_and(|n| n != "main.pace");
        }

        for diag in diags {
            if let Some(span) = diag.span {
                if let Some(cf_id) = current_file_id
                    && span.file_id != cf_id
                {
                    continue;
                }

                let start = offset_to_position(text, span.start as usize);
                let end = offset_to_position(text, span.end as usize);
                let range = Range { start, end };
                lsp_diags.push(Diagnostic {
                    range,
                    severity: Some(DiagnosticSeverity::ERROR),
                    message: diag.message,
                    ..Default::default()
                });
            }
        }

        if lsp_diags.is_empty() {
            let mut lowerer = pace_hir::LoweringContext::new();
            if let Ok(mut hir) = lowerer.lower_program(ast) {
                let mut tc = pace_ty::TypeChecker::new();
                tc.is_lib = is_non_main_file;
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
                            message: diag.message.clone(),
                            ..Default::default()
                        });
                    }
                }
                if let Err(msg) = res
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

    lsp_diags
}

pub(crate) fn analyze_uri_with_docs(
    docs: &std::collections::HashMap<String, String>,
    uri: &str,
) -> Option<(
    pace_ast::Program,
    pace_span::SourceMap,
    Vec<pace_errors::Diagnostic>,
    String,
)> {
    let file_path = Url::parse(uri).ok()?.to_file_path().ok()?;

    let text = docs.get(uri).cloned().unwrap_or_default();
    let mut overrides = std::collections::HashMap::new();
    for (doc_uri, doc_text) in docs {
        if let Ok(url) = Url::parse(doc_uri)
            && let Ok(doc_path) = url.to_file_path()
        {
            overrides.insert(doc_path, doc_text.clone());
        }
    }
    overrides
        .entry(file_path.clone())
        .or_insert_with(|| text.clone());

    let mut dependencies = std::collections::HashMap::new();
    let mut workspace_root = None;
    if let Some(manifest_path) = pace_pkg::find_manifest(&file_path) {
        if let Ok(toml) = pace_pkg::parse_manifest(&manifest_path)
            && let Some(root) = manifest_path.parent()
        {
            dependencies.insert(toml.package.name.clone(), root.to_path_buf());
        }
        if let Some(root) = manifest_path.parent() {
            workspace_root = Some(root.to_path_buf());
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
    }

    // Analyze from package entry point (src/main.pace or src/lib.pace) when editing
    // a module under src/ so cross-file callers count as usages and module imports resolve.
    let is_test_file = file_path.to_string_lossy().ends_with(".test.pace");
    if let Some(root) = workspace_root
        && !is_test_file
        && file_path.starts_with(root.join("src"))
    {
        let file_path_str = file_path.display().to_string();
        for rel_entry in ["src/main.pace", "src/lib.pace"] {
            let entry_path = root.join(rel_entry);
            if entry_path != file_path
                && entry_path.exists()
                && let Ok((ast, source_map, diags)) =
                    pace_driver::analyze_workspace(&entry_path, &overrides, &dependencies)
                && source_map.get_file_id(&file_path_str).is_some()
            {
                return Some((ast, source_map, diags, text));
            }
        }
    }

    match pace_driver::analyze_workspace(&file_path, &overrides, &dependencies) {
        Ok((ast, source_map, diags)) => Some((ast, source_map, diags, text)),
        Err(_) => None,
    }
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
        let root = std::env::temp_dir().join(format!("pace_lsp_diag_{}_{}", std::process::id(), unique));
        let src_dir = root.join("src");
        std::fs::create_dir_all(&src_dir).unwrap();

        std::fs::write(
            root.join("pace.toml"),
            "[package]\nname = \"lsp_diag_app\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();

        let main_src = "import actors\nfn main() {\n    let _ = usedAsync()\n}\n";
        let actors_src = "async fn usedAsync() -> Future<Unit> {}\nasync fn unusedHelper() -> Future<Unit> {}\n";
        std::fs::write(src_dir.join("main.pace"), main_src).unwrap();
        let actors_path = src_dir.join("actors.pace");
        std::fs::write(&actors_path, actors_src).unwrap();

        let actors_uri = Url::from_file_path(&actors_path).unwrap().to_string();
        let mut docs = HashMap::new();
        docs.insert(actors_uri.clone(), actors_src.to_string());

        let diags = collect_diagnostics(
            &actors_uri,
            actors_src,
            analyze_uri_with_docs(&docs, &actors_uri),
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
}
