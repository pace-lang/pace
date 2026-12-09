use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;

use crate::find_node;
use crate::Backend;

fn markdown_hover(content: String) -> Hover {
    Hover {
        contents: HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value: content,
        }),
        range: None,
    }
}

fn span_contains(span: pace_span::Span, file_id: pace_span::FileId, offset: usize) -> bool {
    span.file_id == file_id && offset >= span.start as usize && offset <= span.end as usize
}

fn ident_word_at(text: &str, offset: usize) -> Option<&str> {
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let mut start = offset.min(bytes.len());
    while start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
        start -= 1;
    }
    let mut end = offset.min(bytes.len());
    while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
        end += 1;
    }
    if start < end {
        text.get(start..end)
    } else {
        None
    }
}

fn find_ast_doc_for_name(
    ast: &pace_ast::Program,
    source_map: &pace_span::SourceMap,
    name: &str,
) -> Option<String> {
    for module in ast.modules.values() {
        let Some(src) = source_map.get_source(module.file_id) else {
            continue;
        };
        for decl in &module.declarations {
            let (decl_name, decl_span) = match decl {
                pace_ast::Decl::Function { name, span, .. }
                | pace_ast::Decl::Class { name, span, .. }
                | pace_ast::Decl::Struct { name, span, .. }
                | pace_ast::Decl::Actor { name, span, .. }
                | pace_ast::Decl::Trait { name, span, .. }
                | pace_ast::Decl::Enum { name, span, .. }
                | pace_ast::Decl::TypeAlias { name, span, .. }
                | pace_ast::Decl::Let { name, span, .. }
                | pace_ast::Decl::Var { name, span, .. }
                | pace_ast::Decl::Const { name, span, .. } => (name.name.as_str(), *span),
                _ => continue,
            };
            if decl_name == name {
                return pace_driver::doc::extract_doc_comment(
                    src,
                    &module.comments,
                    module.file_id,
                    decl_span.start as usize,
                );
            }
        }
    }
    None
}

fn find_decl_hover_at(
    ast: &pace_ast::Program,
    source_map: &pace_span::SourceMap,
    file_id: pace_span::FileId,
    offset: usize,
) -> Option<String> {
    for module in ast.modules.values() {
        if module.file_id != file_id {
            continue;
        }
        let src = source_map.get_source(file_id).unwrap_or_default();
        for decl in &module.declarations {
            match decl {
                pace_ast::Decl::Function {
                    name,
                    params,
                    span,
                    ..
                } => {
                    if span_contains(name.span, file_id, offset) {
                        let doc = pace_driver::doc::extract_doc_comment(
                            src,
                            &module.comments,
                            file_id,
                            span.start as usize,
                        );
                        let mut out = format!("```pace\nfn {}\n```", name.name);
                        if let Some(d) = doc {
                            out.push_str(&format!("\n\n{}", d));
                        }
                        return Some(out);
                    }
                    for (p, _) in params {
                        if span_contains(p.span, file_id, offset) {
                            return Some(format!("```pace\n(parameter) {}\n```", p.name));
                        }
                    }
                }
                pace_ast::Decl::Class {
                    name,
                    fields,
                    methods,
                    span,
                    ..
                }
                | pace_ast::Decl::Struct {
                    name,
                    fields,
                    methods,
                    span,
                    ..
                }
                | pace_ast::Decl::Actor {
                    name,
                    fields,
                    methods,
                    span,
                    ..
                } => {
                    if span_contains(name.span, file_id, offset) {
                        let doc = pace_driver::doc::extract_doc_comment(
                            src,
                            &module.comments,
                            file_id,
                            span.start as usize,
                        );
                        let mut out = format!("```pace\n{}\n```", name.name);
                        if let Some(d) = doc {
                            out.push_str(&format!("\n\n{}", d));
                        }
                        return Some(out);
                    }
                    for f in fields {
                        if span_contains(f.name.span, file_id, offset) {
                            let doc = pace_driver::doc::extract_doc_comment(
                                src,
                                &module.comments,
                                file_id,
                                f.name.span.start as usize,
                            );
                            let mut out = format!("```pace\n(field) {}\n```", f.name.name);
                            if let Some(d) = doc {
                                out.push_str(&format!("\n\n{}", d));
                            }
                            return Some(out);
                        }
                    }
                    for m in methods {
                        if let pace_ast::Decl::Function {
                            name: mname,
                            params,
                            span: mspan,
                            ..
                        } = m
                        {
                            if span_contains(mname.span, file_id, offset) {
                                let doc = pace_driver::doc::extract_doc_comment(
                                    src,
                                    &module.comments,
                                    file_id,
                                    mspan.start as usize,
                                );
                                let mut out = format!("```pace\nfn {}\n```", mname.name);
                                if let Some(d) = doc {
                                    out.push_str(&format!("\n\n{}", d));
                                }
                                return Some(out);
                            }
                            for (p, _) in params {
                                if span_contains(p.span, file_id, offset) {
                                    return Some(format!("```pace\n(parameter) {}\n```", p.name));
                                }
                            }
                        }
                    }
                }
                pace_ast::Decl::Enum {
                    name,
                    variants,
                    span,
                    ..
                } => {
                    if span_contains(name.span, file_id, offset) {
                        let doc = pace_driver::doc::extract_doc_comment(
                            src,
                            &module.comments,
                            file_id,
                            span.start as usize,
                        );
                        let mut out = format!("```pace\nenum {}\n```", name.name);
                        if let Some(d) = doc {
                            out.push_str(&format!("\n\n{}", d));
                        }
                        return Some(out);
                    }
                    for v in variants {
                        if span_contains(v.name.span, file_id, offset) {
                            let doc = pace_driver::doc::extract_doc_comment(
                                src,
                                &module.comments,
                                file_id,
                                v.span.start as usize,
                            );
                            let mut out = format!("```pace\n{}.{}\n```", name.name, v.name.name);
                            if let Some(d) = doc {
                                out.push_str(&format!("\n\n{}", d));
                            }
                            return Some(out);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    None
}

impl Backend {
    pub(crate) async fn hover_impl(&self, params: HoverParams) -> Result<Option<Hover>> {
        let uri = params
            .text_document_position_params
            .text_document
            .uri
            .to_string();
        let position = params.text_document_position_params.position;

        let ast_info = self.analyze_uri(&uri).await;

        if let Some(ide) = self.analyze_for_ide(&uri, true).await {
            let offset = find_node::position_to_offset(&ide.text, position);
            if let Some(ann_hover) = annotation_hover_at(&ide.text, offset) {
                return Ok(Some(markdown_hover(ann_hover.to_string())));
            }

            let mut best_hover: Option<&String> = None;
            let mut best_len = usize::MAX;
            for (span, hover_text) in &ide.tc.hover_info {
                if span.file_id == ide.file_id
                    && offset >= span.start as usize
                    && offset <= span.end as usize
                {
                    let len = span.end.saturating_sub(span.start) as usize;
                    if len < best_len {
                        best_len = len;
                        best_hover = Some(hover_text);
                    }
                }
            }

            let doc_comment = ast_info.as_ref().and_then(|(ast, sm, _, _)| {
                ident_word_at(&ide.text, offset).and_then(|w| find_ast_doc_for_name(ast, sm, w))
            });

            if let Some(hover_text) = best_hover {
                let mut md = format!("```pace\n{}\n```", hover_text);
                if let Some(doc) = doc_comment {
                    md.push_str(&format!("\n\n{}", doc));
                }
                return Ok(Some(markdown_hover(md)));
            }

            if let Some((ast, sm, _, _)) = &ast_info
                && let Some(decl_hover) = find_decl_hover_at(ast, sm, ide.file_id, offset)
            {
                return Ok(Some(markdown_hover(decl_hover)));
            }

            if let Some(id) = find_node::find_ident_at_offset(&ide.hir, ide.file_id, offset)
                && let Some(ty) = ide.tc.local_types.get(&id).or_else(|| ide.tc.env.get(&id))
            {
                let mut md = format!("```pace\n{}\n```", ide.tc.display_ty(ty));
                if let Some(doc) = doc_comment {
                    md.push_str(&format!("\n\n{}", doc));
                }
                return Ok(Some(markdown_hover(md)));
            }
        } else if let Some((ast, sm, _, text)) = ast_info
            && let Some(file_path) = crate::diagnostics::uri_to_path(&uri)
            && let Some(fid) = pace_driver::find_file_id_in_source_map(&sm, &file_path)
        {
            let offset = find_node::position_to_offset(&text, position);
            if let Some(decl_hover) = find_decl_hover_at(&ast, &sm, fid, offset) {
                return Ok(Some(markdown_hover(decl_hover)));
            }
        }

        Ok(None)
    }

    pub(crate) async fn signature_help_impl(
        &self,
        params: SignatureHelpParams,
    ) -> Result<Option<SignatureHelp>> {
        let uri = params
            .text_document_position_params
            .text_document
            .uri
            .to_string();
        let position = params.text_document_position_params.position;

        if let Some(ide) = self.analyze_for_ide(&uri, true).await {
            let offset = find_node::position_to_offset(&ide.text, position);
            let tc = &ide.tc;
            let file_id = ide.file_id;

            let mut best_call = None;
            let mut best_len = usize::MAX;
            for (span, ty) in &tc.function_calls {
                let span_len = span.end.saturating_sub(span.start) as usize;
                if span.file_id == file_id
                    && offset >= span.start as usize
                    && offset <= span.end as usize
                    && span_len < best_len
                {
                    best_len = span_len;
                    best_call = Some((*span, ty.clone()));
                }
            }

            if let Some((span, ty)) = best_call
                && let pace_ty::Ty::Function(args, ret) | pace_ty::Ty::Closure(args, ret) = ty
            {
                let mut param_infos = Vec::new();
                for arg_ty in args {
                    param_infos.push(ParameterInformation {
                        label: ParameterLabel::Simple(tc.display_ty(&arg_ty)),
                        documentation: None,
                    });
                }

                let span_text = ide.source_map.get_source(span.file_id).unwrap_or_default();
                let mut start = (span.start as usize).min(span_text.len());
                while start > 0 && !span_text.is_char_boundary(start) {
                    start -= 1;
                }
                let mut end = offset.clamp(start, span_text.len());
                while end > start && !span_text.is_char_boundary(end) {
                    end -= 1;
                }
                let call_text = &span_text[start..end];
                let active_param = call_text.chars().filter(|&c| c == ',').count() as u32;

                let sig_info = SignatureInformation {
                    label: format!("fn(…) -> {}", tc.display_ty(&ret)),
                    documentation: None,
                    parameters: Some(param_infos),
                    active_parameter: Some(active_param),
                };

                return Ok(Some(SignatureHelp {
                    signatures: vec![sig_info],
                    active_signature: Some(0),
                    active_parameter: Some(active_param),
                }));
            }
        }
        Ok(None)
    }
}

pub(crate) fn annotation_hover_at(text: &str, offset: usize) -> Option<&'static str> {
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let mut start = offset.min(bytes.len());
    while start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
        start -= 1;
    }
    if start == 0 || bytes[start - 1] != b'@' {
        return None;
    }
    let mut end = offset.min(bytes.len());
    while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
        end += 1;
    }
    match &text[start..end] {
        "override" => Some("`@override` — Marks a method as overriding a base class method."),
        "deprecated" => {
            Some("`@deprecated(\"reason\")` — Marks a function, type, or method as deprecated.")
        }
        "inline" => Some("`@inline` — Hints to the compiler to inline this function."),
        "link" => Some("`@link(\"lib\")` — Links a native C library for `extern fn` declarations."),
        _ => None,
    }
}
