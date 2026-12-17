use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;

use crate::Backend;
use crate::diagnostics::offset_to_position;
use crate::find_node;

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
        if span.file_id == file_id && offset >= span.start as usize && offset <= span.end as usize {
            let len = span.end.saturating_sub(span.start) as usize;
            if len < best_len {
                best_len = len;
                best_id = Some(*decl_id);
            }
        }
    }
    best_id
}

fn span_to_location(source_map: &pace_span::SourceMap, span: pace_span::Span) -> Option<Location> {
    let (target_file, target_text) = source_map.get_file(span.file_id)?;
    let target_uri = Url::from_file_path(target_file).ok()?;
    let start = offset_to_position(target_text, span.start as usize);
    let end = offset_to_position(target_text, span.end as usize);
    Some(Location {
        uri: target_uri,
        range: Range { start, end },
    })
}

fn import_module_path_at_offset(text: &str, offset: usize) -> Option<String> {
    let off = offset.min(text.len());
    let line_start = text[..off].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let line_end = text[off..].find('\n').map(|i| off + i).unwrap_or(text.len());
    let line = text[line_start..line_end].trim();
    let rest = line.strip_prefix("import ")?.trim();
    let raw_path = if let Some(after_from) = rest.split(" from ").nth(1) {
        after_from.trim()
    } else {
        rest.split(" as ").next().unwrap_or(rest).trim()
    };
    let clean = raw_path
        .trim_end_matches(';')
        .trim()
        .trim_matches('"')
        .trim_matches('\'');
    if clean.is_empty() {
        None
    } else {
        Some(clean.to_string())
    }
}

fn resolve_import_location(
    source_map: &pace_span::SourceMap,
    module_path: &str,
) -> Option<Location> {
    let rel_slash = module_path.replace('.', "/");
    let std_suffix = module_path.strip_prefix("std.").map(|s| s.replace('.', "/"));
    for (_, path) in source_map.iter_files() {
        let norm = path.replace('\\', "/");
        let matches_direct = norm.ends_with(&format!("/{}.pace", rel_slash))
            || norm.ends_with(&format!("/{}/mod.pace", rel_slash))
            || norm.ends_with(&format!("/{}/lib.pace", rel_slash));
        let matches_std = std_suffix.as_ref().is_some_and(|s| {
            norm.ends_with(&format!("/std/src/{}.pace", s))
                || norm.ends_with(&format!("/std/src/{}/mod.pace", s))
        });
        if (matches_direct || matches_std)
            && let Ok(target_uri) = Url::from_file_path(path)
        {
            return Some(Location {
                uri: target_uri,
                range: Range::new(Position::new(0, 0), Position::new(0, 0)),
            });
        }
    }
    None
}

fn unwrap_named_type_id(ty: &pace_ty::Ty) -> Option<pace_hir::HirId> {
    match ty {
        pace_ty::Ty::Class(id)
        | pace_ty::Ty::Struct(id)
        | pace_ty::Ty::Enum(id)
        | pace_ty::Ty::DynTrait(id)
        | pace_ty::Ty::Actor(id) => Some(*id),
        pace_ty::Ty::Optional(inner)
        | pace_ty::Ty::List(inner)
        | pace_ty::Ty::Set(inner)
        | pace_ty::Ty::Future(inner)
        | pace_ty::Ty::Ptr(inner) => unwrap_named_type_id(inner),
        _ => None,
    }
}

fn find_type_decl_span_by_id(hir: &pace_hir::Program, target_id: pace_hir::HirId) -> Option<pace_span::Span> {
    for module in hir.modules.values() {
        for decl in &module.declarations {
            let (id, span) = match decl {
                pace_hir::Decl::Class { id, span, .. }
                | pace_hir::Decl::Struct { id, span, .. }
                | pace_hir::Decl::Enum { id, span, .. }
                | pace_hir::Decl::Trait { id, span, .. }
                | pace_hir::Decl::Actor { id, span, .. }
                | pace_hir::Decl::TypeAlias { id, span, .. } => (*id, *span),
                _ => continue,
            };
            if id == target_id {
                return Some(span);
            }
        }
    }
    None
}

fn find_type_name_by_id(hir: &pace_hir::Program, target_id: pace_hir::HirId) -> Option<String> {
    for module in hir.modules.values() {
        for decl in &module.declarations {
            if let pace_hir::Decl::Trait { id, name, .. } = decl
                && *id == target_id
            {
                return Some(name.to_string());
            }
        }
    }
    None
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

            if let Some(mod_path) = import_module_path_at_offset(&ide.text, offset)
                && let Some(loc) = resolve_import_location(source_map, &mod_path)
            {
                return Ok(Some(GotoDefinitionResponse::Scalar(loc)));
            }

            let mut target_span: Option<pace_span::Span> = None;
            let mut best_len = usize::MAX;
            for (usage_span, def_span) in &tc.definition_info {
                if usage_span.file_id == file_id
                    && offset >= usage_span.start as usize
                    && offset <= usage_span.end as usize
                {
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

    pub(crate) async fn goto_type_definition_impl(
        &self,
        params: tower_lsp::lsp_types::request::GotoTypeDefinitionParams,
    ) -> Result<Option<tower_lsp::lsp_types::request::GotoTypeDefinitionResponse>> {
        let uri = params
            .text_document_position_params
            .text_document
            .uri
            .to_string();
        let position = params.text_document_position_params.position;

        if let Some(ide) = self.analyze_for_ide(&uri, true).await {
            let offset = find_node::position_to_offset(&ide.text, position);
            if let Some(id) = find_ident_or_decl_at_offset(&ide.hir, &ide.tc, ide.file_id, offset)
                && let Some(ty) = ide
                    .tc
                    .local_types
                    .get(&id)
                    .or_else(|| ide.tc.env.get(&id))
                && let Some(type_id) = unwrap_named_type_id(ty)
                && let Some(decl_span) = find_type_decl_span_by_id(&ide.hir, type_id)
                && let Some(loc) = span_to_location(&ide.source_map, decl_span)
            {
                return Ok(Some(GotoDefinitionResponse::Scalar(loc)));
            }
        }
        Ok(None)
    }

    pub(crate) async fn goto_implementation_impl(
        &self,
        params: tower_lsp::lsp_types::request::GotoImplementationParams,
    ) -> Result<Option<tower_lsp::lsp_types::request::GotoImplementationResponse>> {
        let uri = params
            .text_document_position_params
            .text_document
            .uri
            .to_string();
        let position = params.text_document_position_params.position;

        if let Some(ide) = self.analyze_for_ide(&uri, true).await {
            let offset = find_node::position_to_offset(&ide.text, position);
            let mut trait_name: Option<String> = None;

            if let Some(id) = find_ident_or_decl_at_offset(&ide.hir, &ide.tc, ide.file_id, offset) {
                if let Some(name) = ide.tc.resolved_global_names.get(&id) {
                    trait_name = Some(name.clone());
                } else if let Some(ty) = ide
                    .tc
                    .local_types
                    .get(&id)
                    .or_else(|| ide.tc.env.get(&id))
                    && let Some(tid) = unwrap_named_type_id(ty)
                {
                    trait_name = find_type_name_by_id(&ide.hir, tid);
                }
            }
            if trait_name.is_none() {
                for module in ide.hir.modules.values() {
                    for decl in &module.declarations {
                        if let pace_hir::Decl::Trait { name, span, .. } = decl
                            && span.file_id == ide.file_id
                            && offset >= span.start as usize
                            && offset <= span.end as usize
                        {
                            trait_name = Some(name.to_string());
                            break;
                        }
                    }
                }
            }

            if let Some(tname) = trait_name {
                let mut locs = Vec::new();
                for module in ide.hir.modules.values() {
                    for decl in &module.declarations {
                        let (with, span) = match decl {
                            pace_hir::Decl::Class { with, span, .. }
                            | pace_hir::Decl::Struct { with, span, .. }
                            | pace_hir::Decl::Actor { with, span, .. } => (with, *span),
                            _ => continue,
                        };
                        if with.iter().any(|t| t.as_str() == tname)
                            && let Some(loc) = span_to_location(&ide.source_map, span)
                        {
                            locs.push(loc);
                        }
                    }
                }
                if !locs.is_empty() {
                    return Ok(Some(GotoDefinitionResponse::Array(locs)));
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
                        let span_text = source_map.get_source(span.file_id).unwrap_or_default();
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
