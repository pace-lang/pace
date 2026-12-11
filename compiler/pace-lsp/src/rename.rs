use std::collections::HashMap;
use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;

use crate::diagnostics::offset_to_position;
use crate::find_node;
use crate::Backend;

impl Backend {
    pub(crate) async fn prepare_rename_impl(
        &self,
        params: TextDocumentPositionParams,
    ) -> Result<Option<PrepareRenameResponse>> {
        let uri = params.text_document.uri.to_string();
        let position = params.position;

        if let Some(ide) = self.analyze_for_ide(&uri, true).await {
            let offset = find_node::position_to_offset(&ide.text, position);
            if let Some(id) = find_node::find_ident_at_offset(&ide.hir, ide.file_id, offset) {
                if let Some((_, _, span)) = ide
                    .tc
                    .declared_bindings
                    .iter()
                    .find(|(d_id, _, _)| *d_id == id)
                    && span.file_id == ide.file_id
                    && offset >= span.start as usize
                    && offset <= span.end as usize
                {
                    let range = Range {
                        start: offset_to_position(&ide.text, span.start as usize),
                        end: offset_to_position(&ide.text, span.end as usize),
                    };
                    return Ok(Some(PrepareRenameResponse::Range(range)));
                }
                if let Some(refs) = ide.tc.symbol_references.get(&id)
                    && let Some(span) = refs.iter().find(|s| {
                        s.file_id == ide.file_id
                            && offset >= s.start as usize
                            && offset <= s.end as usize
                    })
                {
                    let range = Range {
                        start: offset_to_position(&ide.text, span.start as usize),
                        end: offset_to_position(&ide.text, span.end as usize),
                    };
                    return Ok(Some(PrepareRenameResponse::Range(range)));
                }
            }
        }
        Ok(None)
    }

    pub(crate) async fn rename_impl(&self, params: RenameParams) -> Result<Option<WorkspaceEdit>> {
        let uri = params.text_document_position.text_document.uri.to_string();
        let position = params.text_document_position.position;
        let new_name = params.new_name;

        if let Some(ide) = self.analyze_for_ide(&uri, true).await {
            let offset = find_node::position_to_offset(&ide.text, position);
            let tc = &ide.tc;
            let source_map = &ide.source_map;
            if let Some(id) = find_node::find_ident_at_offset(&ide.hir, ide.file_id, offset) {
                let mut changes = HashMap::new();
                let mut edits = Vec::new();

                // Add the declaration itself
                if let Some((_, _, span)) =
                    tc.declared_bindings.iter().find(|(d_id, _, _)| *d_id == id)
                {
                    let span_text = source_map.get_source(span.file_id).unwrap_or_default();
                    let pos = offset_to_position(span_text, span.start as usize);
                    let end_pos = offset_to_position(span_text, span.end as usize);

                    edits.push(TextEdit {
                        range: Range {
                            start: pos,
                            end: end_pos,
                        },
                        new_text: new_name.clone(),
                    });
                }

                // Add references
                if let Some(refs) = tc.symbol_references.get(&id) {
                    for span in refs {
                        let span_text =
                            source_map.get_source(span.file_id).unwrap_or_default();
                        let pos = offset_to_position(span_text, span.start as usize);
                        let end_pos = offset_to_position(span_text, span.end as usize);

                        let file_path =
                            source_map.get_path(span.file_id).unwrap_or_default();
                        if let Ok(file_uri) = Url::from_file_path(file_path) {
                            let edit = TextEdit {
                                range: Range {
                                    start: pos,
                                    end: end_pos,
                                },
                                new_text: new_name.clone(),
                            };
                            changes.entry(file_uri).or_insert_with(Vec::new).push(edit);
                        }
                    }
                }

                // Also push the edits for current file if any
                if let Ok(url) = Url::parse(&uri) {
                    changes.entry(url).or_insert_with(Vec::new).extend(edits);
                }

                return Ok(Some(WorkspaceEdit {
                    changes: Some(changes),
                    document_changes: None,
                    change_annotations: None,
                }));
            }
        }
        Ok(None)
    }

    pub(crate) async fn code_action_impl(&self, params: CodeActionParams) -> Result<Option<CodeActionResponse>> {
        let mut actions = Vec::new();
        let doc_uri_str = params.text_document.uri.to_string();
        let doc_text = {
            let docs = self.document_map.lock().await;
            docs.get(&doc_uri_str).cloned().unwrap_or_default()
        };
        let file_path = crate::diagnostics::uri_to_path(&doc_uri_str);

        for diag in params.context.diagnostics {
            if diag
                .message
                .contains("must be assigned before it can be used")
            {
                // Not much we can do automatically here
            }
            if diag.message.contains("Type mismatch") {
                // Type mismatch
            }

            // Suggest importing a dependency or local module that actually exports the missing symbol
            if let Some(sym_name) = extract_missing_symbol(&diag.message)
                && let Some(ref fp) = file_path
            {
                let insert_pos = import_insert_position(&doc_text);
                for mod_name in find_import_candidates(fp, sym_name, &doc_text) {
                    let mut changes = HashMap::new();
                    let uri = params.text_document.uri.clone();
                    let edit = TextEdit {
                        range: Range {
                            start: insert_pos,
                            end: insert_pos,
                        },
                        new_text: format!("import {}\n", mod_name),
                    };
                    changes.insert(uri, vec![edit]);

                    actions.push(CodeActionOrCommand::CodeAction(CodeAction {
                        title: format!("Import '{}'", mod_name),
                        kind: Some(CodeActionKind::QUICKFIX),
                        diagnostics: Some(vec![diag.clone()]),
                        edit: Some(WorkspaceEdit {
                            changes: Some(changes),
                            document_changes: None,
                            change_annotations: None,
                        }),
                        ..Default::default()
                    }));
                }
            }

            if diag.message.starts_with("unused variable or function: `")
                && let Some(start) = diag.message.find('`')
                && let Some(end) = diag.message[start + 1..].find('`')
            {
                let var_name = &diag.message[start + 1..start + 1 + end];

                let mut changes = HashMap::new();
                let uri = params.text_document.uri.clone();
                let edit = TextEdit {
                    range: diag.range,
                    new_text: format!("_{}", var_name),
                };
                changes.insert(uri, vec![edit]);

                actions.push(CodeActionOrCommand::CodeAction(CodeAction {
                    title: format!("Rename to '_{}'", var_name),
                    kind: Some(CodeActionKind::QUICKFIX),
                    diagnostics: Some(vec![diag.clone()]),
                    edit: Some(WorkspaceEdit {
                        changes: Some(changes),
                        document_changes: None,
                        change_annotations: None,
                    }),
                    ..Default::default()
                }));
            }
        }

        if actions.is_empty() {
            Ok(None)
        } else {
            Ok(Some(actions))
        }
    }
}

fn extract_missing_symbol(message: &str) -> Option<&str> {
    const PREFIXES: &[&str] = &[
        "Cannot find value '",
        "Cannot find function '",
        "Unknown type '",
        "Undefined type '",
    ];
    for prefix in PREFIXES {
        if let Some(rest) = message.strip_prefix(prefix)
            && let Some(end) = rest.find('\'')
        {
            return Some(&rest[..end]);
        }
    }
    None
}

fn import_insert_position(doc_text: &str) -> Position {
    let mut last_import_line: Option<u32> = None;
    for (idx, line) in doc_text.lines().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("import ") || trimmed.starts_with("export import ") {
            last_import_line = Some(idx as u32);
        }
    }
    match last_import_line {
        Some(line) => Position {
            line: line + 1,
            character: 0,
        },
        None => Position {
            line: 0,
            character: 0,
        },
    }
}

fn file_exports_symbol(path: &std::path::Path, symbol: &str) -> bool {
    let Ok(src) = std::fs::read_to_string(path) else {
        return false;
    };
    let lexer = pace_lexer::Lexer::new(&src, pace_span::FileId::DUMMY);
    let mut parser = pace_parser::Parser::new(lexer);
    let (ast, _, _) = parser.parse_program();
    ast.iter().any(|decl| match decl {
        pace_ast::Decl::Function { name, is_private, .. }
        | pace_ast::Decl::Struct { name, is_private, .. }
        | pace_ast::Decl::Class { name, is_private, .. }
        | pace_ast::Decl::Actor { name, is_private, .. }
        | pace_ast::Decl::Trait { name, is_private, .. }
        | pace_ast::Decl::Enum { name, is_private, .. }
        | pace_ast::Decl::TypeAlias { name, is_private, .. }
        | pace_ast::Decl::Const { name, is_private, .. }
        | pace_ast::Decl::Let { name, is_private, .. }
        | pace_ast::Decl::Var { name, is_private, .. } => !is_private && name.name == symbol,
        _ => false,
    })
}

fn find_import_candidates(
    file_path: &std::path::Path,
    symbol: &str,
    doc_text: &str,
) -> Vec<String> {
    let (dependencies, _workspace_root, current_pkg_name) =
        crate::diagnostics::resolve_dependencies_for_file(file_path);

    let mut candidates = std::collections::BTreeSet::new();

    for (pkg_name, pkg_root) in &dependencies {
        if current_pkg_name.as_deref() == Some(pkg_name.as_str()) {
            let src_dir = pkg_root.join("src");
            if let Ok(entries) = std::fs::read_dir(&src_dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().and_then(|e| e.to_str()) == Some("pace")
                        && path != file_path
                        && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                        && stem != "main"
                        && stem != "lib"
                        && file_exports_symbol(&path, symbol)
                    {
                        candidates.insert(stem.to_string());
                    }
                }
            }
        } else {
            let lib_path = pkg_root.join("src/lib.pace");
            if file_exports_symbol(&lib_path, symbol) {
                candidates.insert(pkg_name.clone());
            }
        }
    }

    if dependencies.is_empty()
        && let Some(parent) = file_path.parent()
        && let Ok(entries) = std::fs::read_dir(parent)
    {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("pace")
                && path != file_path
                && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                && file_exports_symbol(&path, symbol)
            {
                candidates.insert(stem.to_string());
            }
        }
    }

    let existing_imports: std::collections::HashSet<&str> = doc_text
        .lines()
        .filter_map(|l| l.trim().strip_prefix("import "))
        .filter_map(|rest| rest.split_whitespace().next())
        .collect();

    candidates
        .into_iter()
        .filter(|mod_name| !existing_imports.contains(mod_name.as_str()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_quick_import_finds_dependency_package_not_symbol_name() {
        let root = std::env::temp_dir().join("pace_lsp_quick_import_test");
        let _ = std::fs::remove_dir_all(&root);
        let pkg_dir = root.join("hello_pace");
        let app_dir = root.join("app");
        std::fs::create_dir_all(pkg_dir.join("src")).unwrap();
        std::fs::create_dir_all(app_dir.join("src")).unwrap();

        std::fs::write(
            pkg_dir.join("pace.toml"),
            "[package]\nname = \"hello_pace\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n",
        )
        .unwrap();
        std::fs::write(
            pkg_dir.join("src/lib.pace"),
            "fn sayHello(name: string) {\n    println(\"Hello, ${name}!\")\n}\nprivate fn secretHelper() {}\n",
        )
        .unwrap();

        std::fs::write(
            app_dir.join("pace.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\nhello_pace = { path = \"../hello_pace\" }\n",
        )
        .unwrap();
        let main_path = app_dir.join("src/main.pace");
        let main_src = "fn main() {\n    sayHello(\"World\")\n}\n";
        std::fs::write(&main_path, main_src).unwrap();

        let found = find_import_candidates(&main_path, "sayHello", main_src);
        let hidden = find_import_candidates(&main_path, "secretHelper", main_src);
        let unknown = find_import_candidates(&main_path, "doesNotExist", main_src);
        let already = find_import_candidates(&main_path, "sayHello", "import hello_pace\nfn main() {}");

        let _ = std::fs::remove_dir_all(&root);

        assert_eq!(found, vec!["hello_pace".to_string()]);
        assert!(hidden.is_empty(), "private symbol should not be suggested");
        assert!(unknown.is_empty(), "unknown symbol should not suggest anything");
        assert!(already.is_empty(), "already-imported package should not be suggested again");
    }

    #[test]
    fn test_extract_missing_symbol_and_insert_position() {
        assert_eq!(
            extract_missing_symbol("Cannot find value 'sayHello'"),
            Some("sayHello")
        );
        assert_eq!(
            extract_missing_symbol("Cannot find function 'add'"),
            Some("add")
        );
        assert_eq!(
            extract_missing_symbol("Unknown type 'Config'"),
            Some("Config")
        );
        assert_eq!(
            extract_missing_symbol("Undefined type 'Parser'"),
            Some("Parser")
        );
        assert_eq!(extract_missing_symbol("Type mismatch"), None);

        let src = "import std.io\nimport helper\n\nfn main() {}\n";
        let pos = import_insert_position(src);
        assert_eq!(pos.line, 2);
        assert_eq!(pos.character, 0);

        let no_imports = "fn main() {}\n";
        assert_eq!(import_insert_position(no_imports), Position { line: 0, character: 0 });
    }
}
