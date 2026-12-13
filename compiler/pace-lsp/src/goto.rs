use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;

use crate::diagnostics::offset_to_position;
use crate::find_node;
use crate::Backend;

fn find_ident_or_decl_at_offset(
    hir: &pace_hir::Program,
    tc: &pace_ty::TypeChecker,
    file_id: pace_span::FileId,
    offset: usize,
) -> Option<pace_hir::HirId> {
    if let Some(id) = find_node::find_ident_at_offset(hir, file_id, offset) {
        return Some(id);
    }
    let mut best_id = None;
    let mut best_len = usize::MAX;
    for (decl_id, _, span) in &tc.declared_bindings {
        if span.file_id == file_id
            && offset >= span.start as usize
            && offset <= span.end as usize
        {
            let len = span.end.saturating_sub(span.start) as usize;
            if len < best_len {
                best_len = len;
                best_id = Some(*decl_id);
            }
        }
    }
    best_id
}

impl Backend {
    pub(crate) async fn goto_definition_impl(
        &self,
        params: GotoDefinitionParams,
    ) -> Result<Option<GotoDefinitionResponse>> {
        let uri = params
            .text_document_position_params
            .text_document
            .uri
            .to_string();
        let position = params.text_document_position_params.position;

        if let Some(ide) = self.analyze_for_ide(&uri, true).await {
            let offset = find_node::position_to_offset(&ide.text, position);
            let tc = &ide.tc;
            let hir = &ide.hir;
            let source_map = &ide.source_map;
            let file_id = ide.file_id;

            let mut target_span: Option<pace_span::Span> = None;
                    let mut best_len = usize::MAX;
                    for (usage_span, def_span) in &tc.definition_info {
                        if usage_span.file_id == file_id && offset >= usage_span.start as usize && offset <= usage_span.end as usize {
                            let len = usage_span.end.saturating_sub(usage_span.start) as usize;
                            if len < best_len {
                                best_len = len;
                                target_span = Some(*def_span);
                            }
                        }
                    }

                    if target_span.is_none() {
                        // Fallback to older lookup methods if not found in definition_info
                        if let Some(id) = find_ident_or_decl_at_offset(hir, tc, file_id, offset) {
                            // 1. Check local bindings
                            for (decl_id, _, span) in &tc.declared_bindings {
                                if *decl_id == id {
                                    target_span = Some(*span);
                                    break;
                                }
                            }
    
                            // 2. Check global definitions
                            if target_span.is_none()
                                && let Some(mangled_name) = tc.resolved_global_names.get(&id)
                            {
                                // Find the declaration in HIR
                                for module in hir.modules.values() {
                                    for decl in &module.declarations {
                                        let (decl_name, decl_span) = match decl {
                                            pace_hir::Decl::Function { name, span, .. } => (name, span),
                                            pace_hir::Decl::Class { name, span, .. } => (name, span),
                                            pace_hir::Decl::Actor { name, span, .. } => (name, span),
                                            pace_hir::Decl::Struct { name, span, .. } => (name, span),
                                            pace_hir::Decl::Enum { name, span, .. } => (name, span),
                                            pace_hir::Decl::Trait { name, span, .. } => (name, span),
                                            _ => continue,
                                        };
                                        if decl_name == mangled_name {
                                            target_span = Some(*decl_span);
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if let Some(span) = target_span {
                        let span_text = source_map.get_source(span.file_id).unwrap_or_default();
                        let start = offset_to_position(span_text, span.start as usize);
                        let end = offset_to_position(span_text, span.end as usize);

                        let file_path = source_map.get_path(span.file_id).unwrap_or_default();
                        if let Ok(target_uri) = Url::from_file_path(file_path) {
                            return Ok(Some(GotoDefinitionResponse::Scalar(Location {
                                uri: target_uri,
                                range: Range { start, end },
                            })));
                        }
                    }
        }

        Ok(None)
    }


    pub(crate) async fn document_highlight_impl(
        &self,
        params: DocumentHighlightParams,
    ) -> Result<Option<Vec<DocumentHighlight>>> {
        let uri = params
            .text_document_position_params
            .text_document
            .uri
            .to_string();
        let position = params.text_document_position_params.position;

        if let Some(ide) = self.analyze_for_ide(&uri, true).await {
            let offset = find_node::position_to_offset(&ide.text, position);
            let tc = &ide.tc;
            let hir = &ide.hir;
            let source_map = &ide.source_map;
            let file_id = ide.file_id;
            if let Some(id) = find_ident_or_decl_at_offset(hir, tc, file_id, offset) {
                let mut highlights = Vec::new();

                if let Some((_, _, span)) =
                    tc.declared_bindings.iter().find(|(d_id, _, _)| *d_id == id)
                {
                    let span_text = source_map.get_source(span.file_id).unwrap_or_default();
                    let pos = offset_to_position(span_text, span.start as usize);
                    let end_pos = offset_to_position(span_text, span.end as usize);
                    highlights.push(DocumentHighlight {
                        range: Range {
                            start: pos,
                            end: end_pos,
                        },
                        kind: Some(DocumentHighlightKind::WRITE),
                    });
                }

                if let Some(refs) = tc.symbol_references.get(&id) {
                    for span in refs {
                        let span_text =
                            source_map.get_source(span.file_id).unwrap_or_default();
                        let pos = offset_to_position(span_text, span.start as usize);
                        let end_pos = offset_to_position(span_text, span.end as usize);
                        highlights.push(DocumentHighlight {
                            range: Range {
                                start: pos,
                                end: end_pos,
                            },
                            kind: Some(DocumentHighlightKind::READ),
                        });
                    }
                }

                return Ok(Some(highlights));
            }
        }
        Ok(None)
    }

    pub(crate) async fn references_impl(
        &self,
        params: ReferenceParams,
    ) -> Result<Option<Vec<Location>>> {
        let uri = params.text_document_position.text_document.uri.to_string();
        let position = params.text_document_position.position;
        let include_decl = params.context.include_declaration;

        if let Some(ide) = self.analyze_for_ide(&uri, true).await {
            let offset = find_node::position_to_offset(&ide.text, position);
            let tc = &ide.tc;
            let source_map = &ide.source_map;
            if let Some(id) = find_ident_or_decl_at_offset(&ide.hir, tc, ide.file_id, offset) {
                let mut locations = Vec::new();
                let mut seen = std::collections::HashSet::new();

                let mut push_span = |span: pace_span::Span| {
                    let key = (span.file_id, span.start, span.end);
                    if !seen.insert(key) {
                        return;
                    }
                    let span_text = source_map.get_source(span.file_id).unwrap_or_default();
                    let range = Range {
                        start: offset_to_position(span_text, span.start as usize),
                        end: offset_to_position(span_text, span.end as usize),
                    };
                    let target_uri = source_map
                        .get_path(span.file_id)
                        .and_then(|p| Url::from_file_path(p).ok())
                        .or_else(|| Url::parse(&uri).ok());
                    if let Some(loc_uri) = target_uri {
                        locations.push(Location {
                            uri: loc_uri,
                            range,
                        });
                    }
                };

                if include_decl
                    && let Some((_, _, span)) =
                        tc.declared_bindings.iter().find(|(d_id, _, _)| *d_id == id)
                {
                    push_span(*span);
                }

                if let Some(refs) = tc.symbol_references.get(&id) {
                    for span in refs {
                        push_span(*span);
                    }
                }

                if !locations.is_empty() {
                    return Ok(Some(locations));
                }
            }
        }
        Ok(None)
    }
}
