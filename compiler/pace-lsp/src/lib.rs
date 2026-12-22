use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Mutex;
use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;
use tower_lsp::{Client, LanguageServer, LspService, Server};

use pace_lexer::Lexer;
use pace_parser::parser::Parser;
use pace_span::SourceMap;

mod completion;
mod diagnostics;
mod find_node;
mod goto;
mod hover;
mod rename;
mod symbols;

type IdeAnalysisCache = Arc<Mutex<HashMap<String, (String, Arc<diagnostics::IdeAnalysis>)>>>;

#[derive(Debug, Clone)]
struct Backend {
    client: Client,
    document_map: Arc<Mutex<HashMap<String, String>>>,
    diag_versions: Arc<Mutex<HashMap<String, u64>>>,
    last_good_text: Arc<Mutex<HashMap<String, String>>>,
    ide_cache: IdeAnalysisCache,
}

#[tower_lsp::async_trait]
impl LanguageServer for Backend {
    async fn initialize(&self, _: InitializeParams) -> Result<InitializeResult> {
        Ok(InitializeResult {
            server_info: None,
            capabilities: ServerCapabilities {
                text_document_sync: Some(TextDocumentSyncCapability::Kind(
                    TextDocumentSyncKind::FULL,
                )),
                document_formatting_provider: Some(OneOf::Left(true)),
                hover_provider: Some(HoverProviderCapability::Simple(true)),
                definition_provider: Some(OneOf::Left(true)),
                type_definition_provider: Some(TypeDefinitionProviderCapability::Simple(true)),
                implementation_provider: Some(ImplementationProviderCapability::Simple(true)),
                references_provider: Some(OneOf::Left(true)),
                rename_provider: Some(OneOf::Right(RenameOptions {
                    prepare_provider: Some(true),
                    work_done_progress_options: WorkDoneProgressOptions::default(),
                })),
                document_highlight_provider: Some(OneOf::Left(true)),
                inlay_hint_provider: Some(OneOf::Left(true)),
                code_action_provider: Some(CodeActionProviderCapability::Options(
                    CodeActionOptions {
                        code_action_kinds: Some(vec![
                            CodeActionKind::QUICKFIX,
                            CodeActionKind::SOURCE_ORGANIZE_IMPORTS,
                        ]),
                        ..Default::default()
                    },
                )),
                signature_help_provider: Some(SignatureHelpOptions {
                    trigger_characters: Some(vec!["(".to_string(), ",".to_string()]),
                    ..Default::default()
                }),
                completion_provider: Some(CompletionOptions {
                    resolve_provider: Some(false),
                    trigger_characters: Some(vec![
                        ".".to_string(),
                        ":".to_string(),
                        "@".to_string(),
                    ]),
                    ..Default::default()
                }),
                document_symbol_provider: Some(OneOf::Left(true)),
                workspace_symbol_provider: Some(OneOf::Left(true)),
                semantic_tokens_provider: Some(
                    SemanticTokensServerCapabilities::SemanticTokensOptions(
                        SemanticTokensOptions {
                            legend: SemanticTokensLegend {
                                token_types: vec![
                                    SemanticTokenType::KEYWORD,
                                    SemanticTokenType::STRING,
                                    SemanticTokenType::NUMBER,
                                    SemanticTokenType::COMMENT,
                                    SemanticTokenType::TYPE,
                                    SemanticTokenType::VARIABLE,
                                    SemanticTokenType::FUNCTION,
                                ],
                                token_modifiers: vec![],
                            },
                            full: Some(SemanticTokensFullOptions::Bool(true)),
                            ..Default::default()
                        },
                    ),
                ),
                ..ServerCapabilities::default()
            },
        })
    }

    async fn initialized(&self, _: InitializedParams) {
        self.client
            .log_message(MessageType::INFO, "Pace language server initialized!")
            .await;
    }

    async fn shutdown(&self) -> Result<()> {
        Ok(())
    }

    async fn document_symbol(
        &self,
        params: DocumentSymbolParams,
    ) -> Result<Option<DocumentSymbolResponse>> {
        self.document_symbol_impl(params).await
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        let uri = params.text_document.uri.to_string();
        let text = params.text_document.text.clone();

        self.document_map
            .lock()
            .await
            .insert(uri.clone(), text.clone());
        self.publish_diagnostics(uri, text).await;
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        let uri = params.text_document.uri.to_string();
        if let Some(change) = params.content_changes.into_iter().next() {
            let text = change.text;
            self.document_map
                .lock()
                .await
                .insert(uri.clone(), text.clone());
            self.ide_cache.lock().await.remove(&uri);

            let version = {
                let mut versions = self.diag_versions.lock().await;
                let v = versions.entry(uri.clone()).or_insert(0);
                *v += 1;
                *v
            };

            let backend = self.clone();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(180)).await;
                let is_latest = {
                    let versions = backend.diag_versions.lock().await;
                    versions.get(&uri).copied() == Some(version)
                };
                if is_latest {
                    backend.publish_diagnostics(uri, text).await;
                }
            });
        }
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        let uri = params.text_document.uri.to_string();
        self.document_map.lock().await.remove(&uri);
        self.ide_cache.lock().await.remove(&uri);
    }

    async fn formatting(&self, params: DocumentFormattingParams) -> Result<Option<Vec<TextEdit>>> {
        let uri = params.text_document.uri.to_string();
        let text = {
            let map = self.document_map.lock().await;
            map.get(&uri).cloned()
        };

        if let Some(source) = text {
            let mut source_map = SourceMap::new();
            let file_id = source_map.add_file(uri.clone(), source.clone());
            let lexer = Lexer::new(&source, file_id);
            let mut parser = Parser::new(lexer);

            let (ast, diags, comments) = parser.parse_program();

            if diags.is_empty() {
                let module = pace_ast::Module {
                    name: pace_span::intern("module"),
                    file_id,
                    declarations: ast,
                    comments,
                };
                let formatted = pace_fmt::format_module_with_source(&module, &source);

                // For simplicity, we replace the entire document
                let line_count = source.lines().count() as u32;
                let range = Range {
                    start: Position {
                        line: 0,
                        character: 0,
                    },
                    end: Position {
                        line: line_count,
                        character: 0,
                    },
                };

                return Ok(Some(vec![TextEdit {
                    range,
                    new_text: formatted,
                }]));
            }
        }

        Ok(None)
    }
    async fn goto_definition(
        &self,
        params: GotoDefinitionParams,
    ) -> Result<Option<GotoDefinitionResponse>> {
        self.goto_definition_impl(params).await
    }

    async fn goto_type_definition(
        &self,
        params: tower_lsp::lsp_types::request::GotoTypeDefinitionParams,
    ) -> Result<Option<tower_lsp::lsp_types::request::GotoTypeDefinitionResponse>> {
        self.goto_type_definition_impl(params).await
    }

    async fn goto_implementation(
        &self,
        params: tower_lsp::lsp_types::request::GotoImplementationParams,
    ) -> Result<Option<tower_lsp::lsp_types::request::GotoImplementationResponse>> {
        self.goto_implementation_impl(params).await
    }

    async fn references(&self, params: ReferenceParams) -> Result<Option<Vec<Location>>> {
        self.references_impl(params).await
    }

    async fn symbol(
        &self,
        params: WorkspaceSymbolParams,
    ) -> Result<Option<Vec<SymbolInformation>>> {
        self.workspace_symbol_impl(params).await
    }

    async fn semantic_tokens_full(
        &self,
        params: SemanticTokensParams,
    ) -> Result<Option<SemanticTokensResult>> {
        self.semantic_tokens_full_impl(params).await
    }

    async fn prepare_rename(
        &self,
        params: TextDocumentPositionParams,
    ) -> Result<Option<PrepareRenameResponse>> {
        self.prepare_rename_impl(params).await
    }

    async fn hover(&self, params: HoverParams) -> Result<Option<Hover>> {
        self.hover_impl(params).await
    }

    async fn completion(&self, params: CompletionParams) -> Result<Option<CompletionResponse>> {
        self.completion_impl(params).await
    }

    async fn rename(&self, params: RenameParams) -> Result<Option<WorkspaceEdit>> {
        self.rename_impl(params).await
    }

    async fn document_highlight(
        &self,
        params: DocumentHighlightParams,
    ) -> Result<Option<Vec<DocumentHighlight>>> {
        self.document_highlight_impl(params).await
    }

    async fn inlay_hint(&self, params: InlayHintParams) -> Result<Option<Vec<InlayHint>>> {
        self.inlay_hint_impl(params).await
    }

    async fn signature_help(&self, params: SignatureHelpParams) -> Result<Option<SignatureHelp>> {
        self.signature_help_impl(params).await
    }

    async fn code_action(&self, params: CodeActionParams) -> Result<Option<CodeActionResponse>> {
        self.code_action_impl(params).await
    }
}

pub async fn start_server() {
    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();

    let (service, socket) = LspService::new(|client| Backend {
        client,
        document_map: Arc::new(Mutex::new(HashMap::new())),
        diag_versions: Arc::new(Mutex::new(HashMap::new())),
        last_good_text: Arc::new(Mutex::new(HashMap::new())),
        ide_cache: Arc::new(Mutex::new(HashMap::new())),
    });

    Server::new(stdin, stdout, socket).serve(service).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_offset_to_position() {
        let text = "hello\nworld\nfoo";
        let pos0 = diagnostics::offset_to_position(text, 0);
        assert_eq!(pos0.line, 0);
        assert_eq!(pos0.character, 0);

        let pos6 = diagnostics::offset_to_position(text, 6);
        assert_eq!(pos6.line, 1);
        assert_eq!(pos6.character, 0);

        let pos8 = diagnostics::offset_to_position(text, 8);
        assert_eq!(pos8.line, 1);
        assert_eq!(pos8.character, 2);
    }

    #[test]
    fn test_non_file_uri_handling() {
        let untitled_uri = Url::parse("untitled:Untitled-1").unwrap();
        assert!(untitled_uri.to_file_path().is_err());

        let http_uri = Url::parse("https://example.com/test.pace").unwrap();
        assert!(http_uri.to_file_path().is_err());
    }

    #[test]
    fn test_annotation_hover_and_completions() {
        let src = "@inline\nfn speak() {}";
        assert!(hover::annotation_hover_at(src, 3).is_some());
        assert!(hover::annotation_hover_at(src, 10).is_none());
        let comps = completion::annotation_completions();
        assert!(comps.iter().any(|c| c.label == "inline"));
        assert!(comps.iter().any(|c| c.label == "deprecated"));
    }

    #[test]
    fn test_utf16_position_to_offset_and_uri_decoding() {
        let src = "let a = \"🚀\"; let x = 1";
        let x_offset = src.find("let x").unwrap() + 4;
        let pos = diagnostics::offset_to_position(src, x_offset);
        assert_eq!(find_node::position_to_offset(src, pos), x_offset);

        let path = diagnostics::uri_to_path("file:///tmp/my%20proj/main.pace").unwrap();
        assert_eq!(path, std::path::PathBuf::from("/tmp/my proj/main.pace"));
    }

    #[test]
    fn test_actor_closure_index_traversal_and_symbols() {
        let src = "actor Counter {\n    var val: int = 0\n    fn get(xs: List<int>, idx: int) -> int {\n        let f = (y: int) -> int => y + xs[idx]\n        return f(val)\n    }\n}\n";
        let mut sm = pace_span::SourceMap::new();
        let fid = sm.add_file("counter.pace".to_string(), src.to_string());
        let lexer = pace_lexer::Lexer::new(src, fid);
        let mut parser = pace_parser::Parser::new(lexer);
        let (decls, diags, _) = parser.parse_program();
        assert!(diags.is_empty());

        let actor_sym = symbols::decl_to_document_symbol(&decls[0], src, fid).unwrap();
        assert_eq!(actor_sym.name, "Counter");
        assert!(
            actor_sym
                .children
                .as_ref()
                .unwrap()
                .iter()
                .any(|c| c.name == "get")
        );

        let mut mod_map = std::collections::BTreeMap::new();
        mod_map.insert(
            pace_span::intern("counter"),
            pace_ast::Module {
                name: pace_span::intern("counter"),
                file_id: fid,
                declarations: decls,
                comments: Vec::new(),
            },
        );
        let ast_prog = pace_ast::Program {
            modules: mod_map,
            module_order: vec![pace_span::intern("counter")],
            span: pace_span::Span::new(fid, 0, src.len() as u32),
        };
        let mut lowerer = pace_hir::LoweringContext::new();
        let hir = lowerer.lower_program(ast_prog).unwrap();

        let idx_offset = src.find("xs[idx]").unwrap() + 3;
        assert!(find_node::find_ident_at_offset(&hir, fid, idx_offset).is_some());
    }

    #[tokio::test]
    async fn test_hover_and_goto_for_builtins_and_type_annotations() {
        let dir = std::env::temp_dir().join("pace_lsp_hover_goto_test");
        let _ = std::fs::create_dir_all(&dir);
        let file_path = dir.join("main.pace");
        let src = r#"class HttpRequest {
    var path: string
    fn init(path: string) {
        self.path = path
    }
}

class _WsRoute {
    var pattern: string
    var handler: (HttpRequest) -> Unit

    fn init(pattern: string, handler: (HttpRequest) -> Unit) {
        self.pattern = pattern
        self.handler = handler
    }
}

fn matchPath(pattern: string, path: string) -> List<string> {
    let segs = pattern.split("/")
    return segs
}

fn main() {
    let r = matchPath("/a/b", "/a/b")
    let _ = r.len
}
"#;
        std::fs::write(&file_path, src).unwrap();
        let uri = Url::from_file_path(&file_path).unwrap();

        let (service, _socket) = LspService::new(|client| Backend {
            client,
            document_map: Arc::new(Mutex::new(HashMap::new())),
            diag_versions: Arc::new(Mutex::new(HashMap::new())),
            last_good_text: Arc::new(Mutex::new(HashMap::new())),
            ide_cache: Arc::new(Mutex::new(HashMap::new())),
        });
        let backend = service.inner();
        backend
            .document_map
            .lock()
            .await
            .insert(uri.to_string(), src.to_string());

        // 1. Hover on `split` in `pattern.split("/")`: single fence, named param, doc comment
        let split_pos = diagnostics::offset_to_position(src, src.find("split(\"/\")").unwrap() + 2);
        let split_hover = backend
            .hover(HoverParams {
                text_document_position_params: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier { uri: uri.clone() },
                    position: split_pos,
                },
                work_done_progress_params: Default::default(),
            })
            .await
            .unwrap()
            .expect("expected hover for split");
        if let HoverContents::Markup(m) = split_hover.contents {
            assert_eq!(
                m.value.matches("```pace").count(),
                1,
                "must not double-wrap fence: {}",
                m.value
            );
            assert!(
                m.value
                    .contains("fn string.split(separator: string) -> List<string>"),
                "got: {}",
                m.value
            );
            assert!(m.value.contains("Splits the string"), "got: {}", m.value);
        } else {
            panic!("expected markdown hover");
        }

        // 2. Hover & Go to Definition on `HttpRequest` inside `var handler: (HttpRequest) -> Unit`
        let handler_line_offset = src.find("var handler: (HttpRequest)").unwrap();
        let http_req_pos =
            diagnostics::offset_to_position(src, handler_line_offset + "var handler: (".len() + 2);
        let type_hover = backend
            .hover(HoverParams {
                text_document_position_params: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier { uri: uri.clone() },
                    position: http_req_pos,
                },
                work_done_progress_params: Default::default(),
            })
            .await
            .unwrap()
            .expect("expected hover for HttpRequest type annotation");
        if let HoverContents::Markup(m) = type_hover.contents {
            assert!(m.value.contains("class HttpRequest"), "got: {}", m.value);
        } else {
            panic!("expected markdown hover");
        }

        let goto_res = backend
            .goto_definition(GotoDefinitionParams {
                text_document_position_params: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier { uri: uri.clone() },
                    position: http_req_pos,
                },
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            })
            .await
            .unwrap()
            .expect("expected goto definition for HttpRequest");
        if let GotoDefinitionResponse::Scalar(loc) = goto_res {
            assert_eq!(
                loc.range.start.line, 0,
                "expected jump to class HttpRequest on line 0"
            );
        } else {
            panic!("expected scalar location");
        }

        // 3. Hover on `pattern` field declaration and `var` keyword
        let field_pos =
            diagnostics::offset_to_position(src, src.find("var pattern: string").unwrap() + 5);
        let field_hover = backend
            .hover(HoverParams {
                text_document_position_params: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier { uri: uri.clone() },
                    position: field_pos,
                },
                work_done_progress_params: Default::default(),
            })
            .await
            .unwrap()
            .expect("expected hover for field declaration");
        if let HoverContents::Markup(m) = field_hover.contents {
            assert!(
                m.value.contains("(field) _WsRoute.pattern: string"),
                "got: {}",
                m.value
            );
        }

        let var_pos =
            diagnostics::offset_to_position(src, src.find("var pattern: string").unwrap() + 1);
        let var_hover = backend
            .hover(HoverParams {
                text_document_position_params: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier { uri: uri.clone() },
                    position: var_pos,
                },
                work_done_progress_params: Default::default(),
            })
            .await
            .unwrap()
            .expect("expected hover for var keyword");
        if let HoverContents::Markup(m) = var_hover.contents {
            assert!(m.value.contains("var name: T = value"), "got: {}", m.value);
        }

        // 4. Signature help on `matchPath("/a/b", "/a/b")`
        let sig_pos = diagnostics::offset_to_position(
            src,
            src.find("matchPath(\"/a/b\", \"/a/b\")").unwrap() + "matchPath(\"/a/b\", ".len(),
        );
        let sig_help = backend
            .signature_help(SignatureHelpParams {
                text_document_position_params: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier { uri: uri.clone() },
                    position: sig_pos,
                },
                work_done_progress_params: Default::default(),
                context: None,
            })
            .await
            .unwrap()
            .expect("expected signature help");
        assert_eq!(sig_help.active_parameter, Some(1));
        assert!(sig_help.signatures[0].label.contains("pattern: string"));
        assert!(sig_help.signatures[0].label.contains("path: string"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    async fn setup_test_backend(
        dir_name: &str,
        src: &str,
    ) -> (std::path::PathBuf, Url, LspService<Backend>) {
        let dir = std::env::temp_dir().join(format!("{}_{}", dir_name, std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file_path = dir.join("main.pace");
        std::fs::write(&file_path, src).unwrap();
        let uri = Url::from_file_path(&file_path).unwrap();
        let (service, _socket) = LspService::new(|client| Backend {
            client,
            document_map: Arc::new(Mutex::new(HashMap::new())),
            diag_versions: Arc::new(Mutex::new(HashMap::new())),
            last_good_text: Arc::new(Mutex::new(HashMap::new())),
            ide_cache: Arc::new(Mutex::new(HashMap::new())),
        });
        service
            .inner()
            .document_map
            .lock()
            .await
            .insert(uri.to_string(), src.to_string());
        (dir, uri, service)
    }

    #[tokio::test]
    async fn test_lsp_completions_for_struct_string_list_and_numeric() {
        let src = r#"struct User {
    let name: string
    fn greet() -> string => "hi"
}

fn main() {
    let u = User(name: "aniket")
    let s = "hello"
    let xs = [1, 2, 3]
    let n: i32 = 42
    let _ = u.
    let _ = s.
    let _ = xs.
    let _ = n.
}
"#;
        let (dir, uri, service) = setup_test_backend("pace_lsp_comp_test", src).await;
        let backend = service.inner();

        let complete_at = |needle: &str| {
            let off = src.find(needle).unwrap() + needle.len();
            diagnostics::offset_to_position(src, off)
        };

        let labels = |resp: Option<CompletionResponse>| -> Vec<String> {
            match resp {
                Some(CompletionResponse::Array(items)) => {
                    items.into_iter().map(|i| i.label).collect()
                }
                Some(CompletionResponse::List(list)) => {
                    list.items.into_iter().map(|i| i.label).collect()
                }
                None => vec![],
            }
        };

        let u_items = labels(
            backend
                .completion(CompletionParams {
                    text_document_position: TextDocumentPositionParams {
                        text_document: TextDocumentIdentifier { uri: uri.clone() },
                        position: complete_at("let _ = u."),
                    },
                    work_done_progress_params: Default::default(),
                    partial_result_params: Default::default(),
                    context: None,
                })
                .await
                .unwrap(),
        );
        assert!(
            u_items.iter().any(|l| l == "name"),
            "struct field missing: {:?}",
            u_items
        );
        assert!(
            u_items.iter().any(|l| l == "greet"),
            "struct method missing: {:?}",
            u_items
        );

        let s_items = labels(
            backend
                .completion(CompletionParams {
                    text_document_position: TextDocumentPositionParams {
                        text_document: TextDocumentIdentifier { uri: uri.clone() },
                        position: complete_at("let _ = s."),
                    },
                    work_done_progress_params: Default::default(),
                    partial_result_params: Default::default(),
                    context: None,
                })
                .await
                .unwrap(),
        );
        assert!(
            s_items.iter().any(|l| l == "trim"),
            "string method missing: {:?}",
            s_items
        );

        let xs_items = labels(
            backend
                .completion(CompletionParams {
                    text_document_position: TextDocumentPositionParams {
                        text_document: TextDocumentIdentifier { uri: uri.clone() },
                        position: complete_at("let _ = xs."),
                    },
                    work_done_progress_params: Default::default(),
                    partial_result_params: Default::default(),
                    context: None,
                })
                .await
                .unwrap(),
        );
        assert!(
            xs_items.iter().any(|l| l == "push"),
            "List method missing: {:?}",
            xs_items
        );

        let n_items = labels(
            backend
                .completion(CompletionParams {
                    text_document_position: TextDocumentPositionParams {
                        text_document: TextDocumentIdentifier { uri: uri.clone() },
                        position: complete_at("let _ = n."),
                    },
                    work_done_progress_params: Default::default(),
                    partial_result_params: Default::default(),
                    context: None,
                })
                .await
                .unwrap(),
        );
        assert!(
            n_items.iter().any(|l| l == "toInt"),
            "i32 toInt missing: {:?}",
            n_items
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_lsp_goto_definition_references_and_symbols() {
        let src = r#"/// Adds two integers.
fn add(a: int, b: int) -> int {
    return a + b
}

enum Status {
    Ok
    Err(code: int)
}

fn main() {
    let x = add(1, 2)
    let y = add(x, 3)
    println("${y}")
}
"#;
        let (dir, uri, service) = setup_test_backend("pace_lsp_goto_refs_test", src).await;
        let backend = service.inner();

        // 1. Go-to-definition from `add(1, 2)`
        let call_pos = diagnostics::offset_to_position(src, src.find("add(1, 2)").unwrap() + 1);
        let goto = backend
            .goto_definition(GotoDefinitionParams {
                text_document_position_params: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier { uri: uri.clone() },
                    position: call_pos,
                },
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            })
            .await
            .unwrap()
            .expect("expected goto_definition result");
        match goto {
            GotoDefinitionResponse::Scalar(loc) => {
                assert_eq!(loc.range.start.line, 1);
            }
            other => panic!("unexpected goto response: {:?}", other),
        }

        // 2. Find references for local variable `x`
        let x_pos = diagnostics::offset_to_position(src, src.find("x = add").unwrap());
        let refs = backend
            .references(ReferenceParams {
                text_document_position: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier { uri: uri.clone() },
                    position: x_pos,
                },
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
                context: ReferenceContext {
                    include_declaration: true,
                },
            })
            .await
            .unwrap()
            .unwrap_or_default();
        assert!(
            refs.len() >= 2,
            "expected multiple references for x, got: {:?}",
            refs
        );

        // 3. Hover includes doc comment for `add`
        let hover = backend
            .hover(HoverParams {
                text_document_position_params: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier { uri: uri.clone() },
                    position: call_pos,
                },
                work_done_progress_params: Default::default(),
            })
            .await
            .unwrap()
            .expect("expected hover for add");
        if let HoverContents::Markup(m) = hover.contents {
            assert!(m.value.contains("fn add"), "got: {}", m.value);
        }

        // 4. Document symbols include `add`, `Status`, and `main`
        let doc_syms = backend
            .document_symbol(DocumentSymbolParams {
                text_document: TextDocumentIdentifier { uri: uri.clone() },
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            })
            .await
            .unwrap()
            .expect("expected document symbols");
        if let DocumentSymbolResponse::Nested(syms) = doc_syms {
            let names: Vec<_> = syms.iter().map(|s| s.name.as_str()).collect();
            assert!(names.contains(&"add"));
            assert!(names.contains(&"Status"));
            assert!(names.contains(&"main"));
        } else {
            panic!("expected nested document symbols");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_lsp_type_def_implementation_import_goto_and_docs() {
        let helper_src = "/// Helper greet.\nexport fn greet(name: string) -> string => name\n";
        let main_src = r#"import helper

trait Greeter {
    fn hello() -> string
}

class Bot with Greeter {
    fn hello() -> string => "hi"
}

/// Computes sum.
fn sum(a: int, b: int) -> int => a + b

fn main() {
    let bot = Bot()
    let s = sum(1, 2)
    println(helper.greet("ok"))
}
"#;
        let dir = std::env::temp_dir().join(format!("pace_lsp_adv_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let helper_path = dir.join("helper.pace");
        let main_path = dir.join("main.pace");
        std::fs::write(&helper_path, helper_src).unwrap();
        std::fs::write(&main_path, main_src).unwrap();
        let main_uri = Url::from_file_path(&main_path).unwrap();
        let helper_uri = Url::from_file_path(&helper_path).unwrap();

        let (service, _) = LspService::new(|client| Backend {
            client,
            document_map: Arc::new(Mutex::new(HashMap::new())),
            diag_versions: Arc::new(Mutex::new(HashMap::new())),
            last_good_text: Arc::new(Mutex::new(HashMap::new())),
            ide_cache: Arc::new(Mutex::new(HashMap::new())),
        });
        let backend = service.inner();
        backend
            .did_open(DidOpenTextDocumentParams {
                text_document: TextDocumentItem {
                    uri: main_uri.clone(),
                    language_id: "pace".to_string(),
                    version: 1,
                    text: main_src.to_string(),
                },
            })
            .await;

        // 1. Import-path goto on `import helper`
        let import_goto = backend
            .goto_definition(GotoDefinitionParams {
                text_document_position_params: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier {
                        uri: main_uri.clone(),
                    },
                    position: Position::new(0, 9),
                },
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            })
            .await
            .unwrap()
            .expect("expected import-path goto");
        match import_goto {
            GotoDefinitionResponse::Scalar(loc) => assert_eq!(loc.uri, helper_uri),
            other => panic!("expected Scalar location, got {:?}", other),
        }

        // 2. typeDefinition on `bot` in `let bot = Bot()` (line 14, col 9)
        let type_def = backend
            .goto_type_definition(tower_lsp::lsp_types::request::GotoTypeDefinitionParams {
                text_document_position_params: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier {
                        uri: main_uri.clone(),
                    },
                    position: Position::new(14, 9),
                },
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            })
            .await
            .unwrap()
            .expect("expected typeDefinition for bot");
        match type_def {
            GotoDefinitionResponse::Scalar(loc) => assert_eq!(loc.range.start.line, 6),
            other => panic!("expected Scalar location, got {:?}", other),
        }

        // 3. implementation on `trait Greeter` (line 2, col 7)
        let impls = backend
            .goto_implementation(tower_lsp::lsp_types::request::GotoImplementationParams {
                text_document_position_params: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier {
                        uri: main_uri.clone(),
                    },
                    position: Position::new(2, 7),
                },
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            })
            .await
            .unwrap()
            .expect("expected implementation for Greeter");
        match impls {
            GotoDefinitionResponse::Array(locs) => {
                assert_eq!(locs.len(), 1);
                assert_eq!(locs[0].range.start.line, 6);
            }
            other => panic!("expected Array locations, got {:?}", other),
        }

        // 4. signatureHelp on `sum(1, 2)` includes `/// Computes sum.` (line 15, col 17)
        let sig_help = backend
            .signature_help(SignatureHelpParams {
                text_document_position_params: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier {
                        uri: main_uri.clone(),
                    },
                    position: Position::new(15, 17),
                },
                work_done_progress_params: Default::default(),
                context: None,
            })
            .await
            .unwrap()
            .expect("expected signatureHelp for sum");
        let sig_doc = sig_help.signatures[0]
            .documentation
            .as_ref()
            .expect("expected doc comment on signatureHelp");
        let doc_str = match sig_doc {
            Documentation::MarkupContent(m) => m.value.as_str(),
            Documentation::String(s) => s.as_str(),
        };
        assert!(doc_str.contains("Computes sum."), "got: {}", doc_str);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_lsp_extension_completion_hover_and_goto() {
        let comp_src = r#"extension StringExt on string {
    fn shout() -> string {
        return "${self}!"
    }
}

fn main() {
    let s = "hello"
    let _b = s.
    let _c = 0
}
"#;
        let (dir1, uri1, service1) = setup_test_backend("pace_lsp_ext_comp_test", comp_src).await;
        let backend1 = service1.inner();
        let comp_off = comp_src.find("let _b = s.").unwrap() + "let _b = s.".len();
        let comp_pos = diagnostics::offset_to_position(comp_src, comp_off);
        let comp = backend1
            .completion(CompletionParams {
                text_document_position: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier { uri: uri1 },
                    position: comp_pos,
                },
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
                context: None,
            })
            .await
            .unwrap();
        let labels: Vec<String> = match comp {
            Some(CompletionResponse::Array(items)) => items.into_iter().map(|i| i.label).collect(),
            Some(CompletionResponse::List(list)) => {
                list.items.into_iter().map(|i| i.label).collect()
            }
            None => vec![],
        };
        assert!(
            labels.contains(&"shout".to_string()),
            "expected extension method 'shout' in completions, got {:?}",
            labels
        );
        let _ = std::fs::remove_dir_all(&dir1);

        let src = r#"extension StringExt on string {
    fn shout() -> string {
        return "${self}!"
    }
}

fn main() {
    let s = "hello"
    let _a = s.shout()
}
"#;
        let (dir, uri, service) = setup_test_backend("pace_lsp_ext_test", src).await;
        let backend = service.inner();

        let call_off = src.find("s.shout").unwrap() + 3;
        let call_pos = diagnostics::offset_to_position(src, call_off);
        let hover = backend
            .hover(HoverParams {
                text_document_position_params: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier { uri: uri.clone() },
                    position: call_pos,
                },
                work_done_progress_params: Default::default(),
            })
            .await
            .unwrap()
            .expect("expected hover on extension method call");
        let hover_text = match hover.contents {
            HoverContents::Markup(m) => m.value,
            HoverContents::Scalar(MarkedString::String(s)) => s,
            _ => String::new(),
        };
        assert!(
            hover_text.contains("shout"),
            "expected 'shout' in hover, got: {}",
            hover_text
        );

        let goto = backend
            .goto_definition(GotoDefinitionParams {
                text_document_position_params: TextDocumentPositionParams {
                    text_document: TextDocumentIdentifier { uri: uri.clone() },
                    position: call_pos,
                },
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            })
            .await
            .unwrap()
            .expect("expected goto_definition on extension method");
        match goto {
            GotoDefinitionResponse::Scalar(loc) => {
                assert_eq!(loc.range.start.line, 1);
            }
            other => panic!("expected Scalar location, got {:?}", other),
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_lsp_inlay_hints_types_params_and_range() {
        let source = "\
fn add(alpha: int, beta: int) -> int {
    return alpha + beta
}

fn main() {
    let alpha = 10
    let sum = add(alpha, 20)
    let labeled = add(alpha: 1, beta: 2)
    println(\"${sum + labeled}\")
}
";
        let (dir, uri, service) = setup_test_backend("inlay_hints", source).await;
        let backend = service.inner();

        let all_hints = backend
            .inlay_hint(InlayHintParams {
                work_done_progress_params: Default::default(),
                text_document: TextDocumentIdentifier { uri: uri.clone() },
                range: Range::new(Position::new(0, 0), Position::new(10, 0)),
            })
            .await
            .unwrap()
            .expect("expected inlay hints");

        let param_labels: Vec<String> = all_hints
            .iter()
            .filter(|h| h.kind == Some(InlayHintKind::PARAMETER))
            .map(|h| match &h.label {
                InlayHintLabel::String(s) => s.clone(),
                _ => String::new(),
            })
            .collect();
        // `alpha` matches param name `alpha` so skipped; labeled args skipped; only `beta:` emitted.
        assert_eq!(param_labels, vec!["beta:".to_string()]);

        let type_hints_count = all_hints
            .iter()
            .filter(|h| h.kind == Some(InlayHintKind::TYPE))
            .count();
        assert!(
            type_hints_count >= 1,
            "expected at least one TYPE inlay hint"
        );

        // Requesting only line 0..2 should filter out hints on lines 5..8.
        let top_hints = backend
            .inlay_hint(InlayHintParams {
                work_done_progress_params: Default::default(),
                text_document: TextDocumentIdentifier { uri },
                range: Range::new(Position::new(0, 0), Position::new(2, 0)),
            })
            .await
            .unwrap()
            .expect("expected empty or filtered inlay hints");
        assert!(
            top_hints.is_empty(),
            "expected no hints in lines 0..2, got {:?}",
            top_hints
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
