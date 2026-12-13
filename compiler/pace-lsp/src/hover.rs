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

fn keyword_hover_at(text: &str, offset: usize) -> Option<&'static str> {
    let word = ident_word_at(text, offset)?;
    match word {
        "defer" => Some("```pace\ndefer { ... }\n```\n\nRuns cleanup statements in LIFO order when execution leaves the enclosing lexical block (on fall-through, `return`, `break`, or `continue`)."),
        "Weak" => Some("```pace\nWeak<T>\n```\n\nNon-owning weak reference to a reference-counted type `T` for breaking retain cycles. Construct with `Weak(obj)` and call `.upgrade()` to get `T?` (`null` if deallocated)."),
        "actor" => Some("```pace\nactor Name { ... }\n```\n\nIsolated concurrent reference type whose methods execute sequentially via a serialized mailbox. Parameters and return values must be `Sendable`."),
        "class" => Some("```pace\nclass Name { ... }\n```\n\nSingle-thread shared reference type managed by deterministic ARC with optional `fn deinit()`."),
        "struct" => Some("```pace\nstruct Name { ... }\n```\n\nValue type stored inline/on the stack with copy semantics and zero ARC cycle risk."),
        "trait" => Some("```pace\ntrait Name { ... }\n```\n\nBehavioral contract implemented by `struct`, `class`, `actor`, or `enum` via `with Name` (or `dyn Name` for dynamic dispatch)."),
        "dyn" => Some("```pace\ndyn Trait\n```\n\nFat-pointer dynamic dispatch handle for any type implementing `Trait`."),
        "async" => Some("```pace\nasync fn name(...) -> Future<T>\n```\n\nDeclares a suspending function backed by a lazy 64 KB stackful cooperative fiber."),
        "await" => Some("```pace\nawait future\n```\n\nSuspends the current fiber until a `Future<T>` completes and returns `T`."),
        "unsafe" => Some("```pace\nunsafe { ... }\n```\n\nMarks a block or function permitted to perform raw `Ptr` dereferences or unchecked FFI operations."),
        "extern" => Some("```pace\nextern fn name(...) -> Ret\n```\n\nDeclares a foreign C ABI function (often paired with `@link(...)`)."),
        "Result" => Some("```pace\nResult<T, E>\n```\n\nExplicit success (`ok(v)`) or error (`error(e)`) value. Propagate with `?` or handle with `catch` / `match`."),
        "Future" => Some("```pace\nFuture<T>\n```\n\nARC-managed handle to an asynchronous fiber or actor call. Unwrap with `await`."),
        _ => None,
    }
}

fn extract_doc_above_offset(src: &str, byte_offset: usize) -> Option<String> {
    let prefix = src.get(..byte_offset.min(src.len()))?;
    let line_start = prefix.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let before = &src[..line_start];
    let mut doc_lines = Vec::new();
    for line in before.lines().rev() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("///") {
            doc_lines.push(rest.strip_prefix(' ').unwrap_or(rest).to_string());
        } else if trimmed.starts_with('@') || trimmed.is_empty() {
            if !doc_lines.is_empty() && trimmed.is_empty() {
                break;
            }
        } else {
            break;
        }
    }
    if doc_lines.is_empty() {
        None
    } else {
        doc_lines.reverse();
        Some(doc_lines.join("\n"))
    }
}

fn find_def_doc_at(
    tc: &pace_ty::TypeChecker,
    source_map: &pace_span::SourceMap,
    file_id: pace_span::FileId,
    offset: usize,
) -> Option<String> {
    let mut best_def: Option<pace_span::Span> = None;
    let mut best_len = usize::MAX;
    for (usage_span, def_span) in &tc.definition_info {
        if span_contains(*usage_span, file_id, offset) {
            let len = usage_span.end.saturating_sub(usage_span.start) as usize;
            if len < best_len {
                best_len = len;
                best_def = Some(*def_span);
            }
        }
    }
    let def_span = best_def?;
    let target_src = source_map.get_source(def_span.file_id)?;
    extract_doc_above_offset(target_src, def_span.start as usize)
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
            let live_text = self.document_map.lock().await.get(&uri).cloned();
            let cursor_text = live_text.as_deref().unwrap_or(&ide.text);
            let live_offset = find_node::position_to_offset(cursor_text, position);
            if let Some(ann_hover) = annotation_hover_at(cursor_text, live_offset) {
                return Ok(Some(markdown_hover(ann_hover.to_string())));
            }
            if let Some(kw_hover) = keyword_hover_at(cursor_text, live_offset) {
                return Ok(Some(markdown_hover(kw_hover.to_string())));
            }

            let offset = find_node::position_to_offset(&ide.text, position);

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

            let doc_comment = find_def_doc_at(&ide.tc, &ide.source_map, ide.file_id, offset)
                .or_else(|| {
                    ast_info.as_ref().and_then(|(ast, sm, _, _)| {
                        ident_word_at(&ide.text, offset)
                            .and_then(|w| find_ast_doc_for_name(ast, sm, w))
                    })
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
        } else if let Some(text) = self.document_map.lock().await.get(&uri).cloned() {
            let offset = find_node::position_to_offset(&text, position);
            if let Some(ann_hover) = annotation_hover_at(&text, offset) {
                return Ok(Some(markdown_hover(ann_hover.to_string())));
            }
            if let Some(kw_hover) = keyword_hover_at(&text, offset) {
                return Ok(Some(markdown_hover(kw_hover.to_string())));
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
        "deprecated" => {
            Some("`@deprecated(\"reason\")` — Marks a function, type, or method as deprecated.")
        }
        "inline" => Some("`@inline` — Hints to the compiler to inline this function."),
        "link" => Some("`@link(\"lib\")` — Links a native C library for `extern fn` declarations."),
        _ => None,
    }
}
