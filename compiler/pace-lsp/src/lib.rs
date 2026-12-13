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

#[derive(Debug, Clone)]
struct Backend {
    client: Client,
    document_map: Arc<Mutex<HashMap<String, String>>>,
    diag_versions: Arc<Mutex<HashMap<String, u64>>>,
    last_good_text: Arc<Mutex<HashMap<String, String>>>,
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
                    trigger_characters: Some(vec![".".to_string(), ":".to_string(), "@".to_string()]),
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
                let formatted = pace_fmt::format_module(&module);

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
        assert!(actor_sym.children.as_ref().unwrap().iter().any(|c| c.name == "get"));

        let mut mod_map = std::collections::HashMap::new();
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
}
