use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;

use crate::Backend;
use crate::diagnostics::{offset_to_position, uri_to_path};

impl Backend {
    pub(crate) async fn document_symbol_impl(
        &self,
        params: DocumentSymbolParams,
    ) -> Result<Option<DocumentSymbolResponse>> {
        let uri = params.text_document.uri;
        if let Some((ast, source_map, _diags, text)) = self.analyze_uri(uri.as_str()).await {
            let Some(file_path) = uri_to_path(uri.as_str()) else {
                return Ok(None);
            };
            let mut symbols = Vec::new();
            if let Some(fid) = pace_driver::find_file_id_in_source_map(&source_map, &file_path) {
                for module in ast.modules.values() {
                    for decl in &module.declarations {
                        if let Some(sym) = decl_to_document_symbol(decl, &text, fid) {
                            symbols.push(sym);
                        }
                    }
                }
            }
            if symbols.is_empty() {
                Ok(None)
            } else {
                Ok(Some(DocumentSymbolResponse::Nested(symbols)))
            }
        } else {
            Ok(None)
        }
    }

    pub(crate) async fn workspace_symbol_impl(
        &self,
        params: WorkspaceSymbolParams,
    ) -> Result<Option<Vec<SymbolInformation>>> {
        let query = params.query.to_lowercase();
        let uris: Vec<String> = {
            let map = self.document_map.lock().await;
            map.keys().cloned().collect()
        };
        let mut results = Vec::new();
        let mut seen = std::collections::HashSet::new();

        for uri_str in uris {
            let Some((ast, source_map, _diags, _text)) = self.analyze_uri(&uri_str).await else {
                continue;
            };
            for module in ast.modules.values() {
                let Some(mod_path) = source_map.get_path(module.file_id) else {
                    continue;
                };
                if mod_path.starts_with("__pace_std__/") {
                    continue;
                }
                let Some(mod_src) = source_map.get_source(module.file_id) else {
                    continue;
                };
                let Ok(mod_uri) = Url::from_file_path(mod_path) else {
                    continue;
                };
                for decl in &module.declarations {
                    if let Some(sym) = decl_to_document_symbol(decl, mod_src, module.file_id) {
                        if query.is_empty() || sym.name.to_lowercase().contains(&query) {
                            let key = (mod_uri.to_string(), sym.name.clone(), sym.range.start.line);
                            if seen.insert(key) {
                                #[allow(deprecated)]
                                results.push(SymbolInformation {
                                    name: sym.name.clone(),
                                    kind: sym.kind,
                                    tags: None,
                                    deprecated: None,
                                    location: Location {
                                        uri: mod_uri.clone(),
                                        range: sym.selection_range,
                                    },
                                    container_name: None,
                                });
                            }
                        }
                        if let Some(children) = sym.children {
                            for child in children {
                                if query.is_empty() || child.name.to_lowercase().contains(&query) {
                                    let key = (
                                        mod_uri.to_string(),
                                        child.name.clone(),
                                        child.range.start.line,
                                    );
                                    if seen.insert(key) {
                                        #[allow(deprecated)]
                                        results.push(SymbolInformation {
                                            name: child.name,
                                            kind: child.kind,
                                            tags: None,
                                            deprecated: None,
                                            location: Location {
                                                uri: mod_uri.clone(),
                                                range: child.selection_range,
                                            },
                                            container_name: Some(sym.name.clone()),
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        Ok(Some(results))
    }

    pub(crate) async fn semantic_tokens_full_impl(
        &self,
        params: SemanticTokensParams,
    ) -> Result<Option<SemanticTokensResult>> {
        let uri = params.text_document.uri.to_string();
        let text = {
            let map = self.document_map.lock().await;
            map.get(&uri).cloned()
        };
        let Some(source) = text else {
            return Ok(None);
        };

        let mut raw_tokens: Vec<(usize, usize, u32)> = Vec::new();
        collect_semantic_tokens_for_slice(&source, 0, &mut raw_tokens);
        raw_tokens.sort_by_key(|(start, _, _)| *start);

        let mut sem_tokens = Vec::new();
        let mut prev_line: u32 = 0;
        let mut prev_char: u32 = 0;

        for (start, end, tt) in raw_tokens {
            if start >= end || !source.is_char_boundary(start) || !source.is_char_boundary(end) {
                continue;
            }
            // Semantic tokens must be single-line; skip multi-line tokens for delta simplicity.
            if source[start..end].contains('\n') {
                continue;
            }
            let pos = offset_to_position(&source, start);
            let end_pos = offset_to_position(&source, end);
            let length = end_pos.character.saturating_sub(pos.character);
            if length == 0 {
                continue;
            }
            let delta_line = pos.line.saturating_sub(prev_line);
            let delta_start = if delta_line == 0 {
                pos.character.saturating_sub(prev_char)
            } else {
                pos.character
            };
            prev_line = pos.line;
            prev_char = pos.character;

            sem_tokens.push(SemanticToken {
                delta_line,
                delta_start,
                length,
                token_type: tt,
                token_modifiers_bitset: 0,
            });
        }

        Ok(Some(SemanticTokensResult::Tokens(SemanticTokens {
            result_id: None,
            data: sem_tokens,
        })))
    }

    pub(crate) async fn inlay_hint_impl(
        &self,
        params: InlayHintParams,
    ) -> Result<Option<Vec<InlayHint>>> {
        let uri = params.text_document.uri.to_string();

        if let Some(ide) = self.analyze_for_ide(&uri, true).await {
            let mut hints = Vec::new();
            for (span, hint_str) in &ide.tc.inlay_hints {
                // Inlay hints apply to the current file
                if span.file_id == ide.file_id {
                    let span_text = ide.source_map.get_source(span.file_id).unwrap_or_default();
                    let start = (span.start as usize).min(span_text.len());
                    let end = (span.end as usize).min(span_text.len());
                    let offset = if start <= end
                        && span_text.is_char_boundary(start)
                        && span_text.is_char_boundary(end)
                        && let Some(eq_idx) = span_text[start..end].find('=')
                    {
                        start + eq_idx
                    } else {
                        start
                    };

                    let pos = offset_to_position(span_text, offset);
                    hints.push(InlayHint {
                        position: pos,
                        label: InlayHintLabel::String(hint_str.clone()),
                        kind: Some(InlayHintKind::TYPE),
                        text_edits: None,
                        tooltip: None,
                        padding_left: Some(true),
                        padding_right: Some(true),
                        data: None,
                    });
                }
            }
            return Ok(Some(hints));
        }
        Ok(None)
    }
}

pub(crate) fn decl_to_document_symbol(
    decl: &pace_ast::Decl,
    text: &str,
    file_id: pace_span::FileId,
) -> Option<DocumentSymbol> {
    use pace_ast::Decl;

    // Helper closure to check file id and prevent panics
    let is_valid = |span: &pace_span::Span| span.file_id == file_id;

    match decl {
        Decl::Function { name, span, .. } if is_valid(span) =>
        {
            #[allow(deprecated)]
            Some(DocumentSymbol {
                name: name.name.to_string(),
                detail: None,
                kind: SymbolKind::FUNCTION,
                tags: None,
                deprecated: None,
                range: Range::new(
                    offset_to_position(text, span.start as usize),
                    offset_to_position(text, span.end as usize),
                ),
                selection_range: Range::new(
                    offset_to_position(text, name.span.start as usize),
                    offset_to_position(text, name.span.end as usize),
                ),
                children: None,
            })
        }
        Decl::Struct {
            name,
            span,
            fields,
            methods,
            ..
        } if is_valid(span) => {
            let mut children = Vec::new();
            for pace_ast::FieldDef { name: fname, .. } in fields {
                if !is_valid(&fname.span) {
                    continue;
                }
                #[allow(deprecated)]
                children.push(DocumentSymbol {
                    name: fname.name.to_string(),
                    detail: None,
                    kind: SymbolKind::FIELD,
                    tags: None,
                    deprecated: None,
                    range: Range::new(
                        offset_to_position(text, fname.span.start as usize),
                        offset_to_position(text, fname.span.end as usize),
                    ),
                    selection_range: Range::new(
                        offset_to_position(text, fname.span.start as usize),
                        offset_to_position(text, fname.span.end as usize),
                    ),
                    children: None,
                });
            }
            for m in methods {
                if let Some(mut m_sym) = decl_to_document_symbol(m, text, file_id) {
                    m_sym.kind = SymbolKind::METHOD;
                    children.push(m_sym);
                }
            }
            #[allow(deprecated)]
            Some(DocumentSymbol {
                name: name.name.to_string(),
                detail: None,
                kind: SymbolKind::STRUCT,
                tags: None,
                deprecated: None,
                range: Range::new(
                    offset_to_position(text, span.start as usize),
                    offset_to_position(text, span.end as usize),
                ),
                selection_range: Range::new(
                    offset_to_position(text, name.span.start as usize),
                    offset_to_position(text, name.span.end as usize),
                ),
                children: Some(children),
            })
        }
        Decl::Class {
            name,
            span,
            fields,
            methods,
            ..
        }
        | Decl::Actor {
            name,
            span,
            fields,
            methods,
            ..
        } if is_valid(span) => {
            let mut children = Vec::new();
            for pace_ast::FieldDef { name: fname, .. } in fields {
                if !is_valid(&fname.span) {
                    continue;
                }
                #[allow(deprecated)]
                children.push(DocumentSymbol {
                    name: fname.name.to_string(),
                    detail: None,
                    kind: SymbolKind::FIELD,
                    tags: None,
                    deprecated: None,
                    range: Range::new(
                        offset_to_position(text, fname.span.start as usize),
                        offset_to_position(text, fname.span.end as usize),
                    ),
                    selection_range: Range::new(
                        offset_to_position(text, fname.span.start as usize),
                        offset_to_position(text, fname.span.end as usize),
                    ),
                    children: None,
                });
            }
            for m in methods {
                if let Some(mut m_sym) = decl_to_document_symbol(m, text, file_id) {
                    m_sym.kind = SymbolKind::METHOD;
                    children.push(m_sym);
                }
            }
            #[allow(deprecated)]
            Some(DocumentSymbol {
                name: name.name.to_string(),
                detail: None,
                kind: SymbolKind::CLASS,
                tags: None,
                deprecated: None,
                range: Range::new(
                    offset_to_position(text, span.start as usize),
                    offset_to_position(text, span.end as usize),
                ),
                selection_range: Range::new(
                    offset_to_position(text, name.span.start as usize),
                    offset_to_position(text, name.span.end as usize),
                ),
                children: Some(children),
            })
        }
        Decl::TypeAlias { name, span, .. } if is_valid(span) =>
        {
            #[allow(deprecated)]
            Some(DocumentSymbol {
                name: name.name.to_string(),
                detail: None,
                kind: SymbolKind::TYPE_PARAMETER,
                tags: None,
                deprecated: None,
                range: Range::new(
                    offset_to_position(text, span.start as usize),
                    offset_to_position(text, span.end as usize),
                ),
                selection_range: Range::new(
                    offset_to_position(text, name.span.start as usize),
                    offset_to_position(text, name.span.end as usize),
                ),
                children: None,
            })
        }
        Decl::Enum {
            name,
            span,
            variants,
            ..
        } if is_valid(span) => {
            let mut children = Vec::new();
            for v in variants {
                if !is_valid(&v.name.span) {
                    continue;
                }
                #[allow(deprecated)]
                children.push(DocumentSymbol {
                    name: v.name.name.to_string(),
                    detail: None,
                    kind: SymbolKind::ENUM_MEMBER,
                    tags: None,
                    deprecated: None,
                    range: Range::new(
                        offset_to_position(text, v.name.span.start as usize),
                        offset_to_position(text, v.name.span.end as usize),
                    ),
                    selection_range: Range::new(
                        offset_to_position(text, v.name.span.start as usize),
                        offset_to_position(text, v.name.span.end as usize),
                    ),
                    children: None,
                });
            }
            #[allow(deprecated)]
            Some(DocumentSymbol {
                name: name.name.to_string(),
                detail: None,
                kind: SymbolKind::ENUM,
                tags: None,
                deprecated: None,
                range: Range::new(
                    offset_to_position(text, span.start as usize),
                    offset_to_position(text, span.end as usize),
                ),
                selection_range: Range::new(
                    offset_to_position(text, name.span.start as usize),
                    offset_to_position(text, name.span.end as usize),
                ),
                children: Some(children),
            })
        }
        Decl::Trait {
            name,
            span,
            methods,
            ..
        } if is_valid(span) => {
            let mut children = Vec::new();
            for m in methods {
                if let Some(mut m_sym) = decl_to_document_symbol(m, text, file_id) {
                    m_sym.kind = SymbolKind::METHOD;
                    children.push(m_sym);
                }
            }
            #[allow(deprecated)]
            Some(DocumentSymbol {
                name: name.name.to_string(),
                detail: None,
                kind: SymbolKind::INTERFACE,
                tags: None,
                deprecated: None,
                range: Range::new(
                    offset_to_position(text, span.start as usize),
                    offset_to_position(text, span.end as usize),
                ),
                selection_range: Range::new(
                    offset_to_position(text, name.span.start as usize),
                    offset_to_position(text, name.span.end as usize),
                ),
                children: Some(children),
            })
        }
        Decl::Extension {
            name,
            target_type,
            span,
            methods,
            ..
        } if is_valid(span) => {
            let mut children = Vec::new();
            for m in methods {
                if let Some(mut m_sym) = decl_to_document_symbol(m, text, file_id) {
                    m_sym.kind = SymbolKind::METHOD;
                    children.push(m_sym);
                }
            }
            let label = match name {
                Some(n) => format!("{} on {:?}", n.name, target_type),
                None => format!("extension on {:?}", target_type),
            };
            let sel_span = name.as_ref().map(|n| n.span).unwrap_or(*span);
            #[allow(deprecated)]
            Some(DocumentSymbol {
                name: label,
                detail: None,
                kind: SymbolKind::NAMESPACE,
                tags: None,
                deprecated: None,
                range: Range::new(
                    offset_to_position(text, span.start as usize),
                    offset_to_position(text, span.end as usize),
                ),
                selection_range: Range::new(
                    offset_to_position(text, sel_span.start as usize),
                    offset_to_position(text, sel_span.end as usize),
                ),
                children: Some(children),
            })
        }
        Decl::Let { name, span, .. } | Decl::Var { name, span, .. } if is_valid(span) =>
        {
            #[allow(deprecated)]
            Some(DocumentSymbol {
                name: name.name.to_string(),
                detail: None,
                kind: SymbolKind::VARIABLE,
                tags: None,
                deprecated: None,
                range: Range::new(
                    offset_to_position(text, span.start as usize),
                    offset_to_position(text, span.end as usize),
                ),
                selection_range: Range::new(
                    offset_to_position(text, name.span.start as usize),
                    offset_to_position(text, name.span.end as usize),
                ),
                children: None,
            })
        }
        Decl::Const { name, span, .. } if is_valid(span) =>
        {
            #[allow(deprecated)]
            Some(DocumentSymbol {
                name: name.name.to_string(),
                detail: None,
                kind: SymbolKind::CONSTANT,
                tags: None,
                deprecated: None,
                range: Range::new(
                    offset_to_position(text, span.start as usize),
                    offset_to_position(text, span.end as usize),
                ),
                selection_range: Range::new(
                    offset_to_position(text, name.span.start as usize),
                    offset_to_position(text, name.span.end as usize),
                ),
                children: None,
            })
        }
        _ => None,
    }
}

fn collect_semantic_tokens_for_slice(
    slice: &str,
    base_offset: usize,
    out: &mut Vec<(usize, usize, u32)>,
) {
    let tokens: Vec<_> = pace_lexer::Lexer::new(slice, pace_span::FileId(0))
        .filter_map(|r| r.ok())
        .collect();

    for (idx, tok) in tokens.iter().enumerate() {
        let start = base_offset + (tok.span.start as usize).min(slice.len());
        let end = base_offset + (tok.span.end as usize).min(slice.len());
        if start >= end {
            continue;
        }

        match &tok.kind {
            pace_lexer::TokenKind::String(_) | pace_lexer::TokenKind::MultiLineString(_) => {
                let raw = &slice[(tok.span.start as usize).min(slice.len())
                    ..(tok.span.end as usize).min(slice.len())];
                collect_interpolated_string_tokens(raw, start, out);
            }
            pace_lexer::TokenKind::RawString(_) => {
                out.push((start, end, 1)); // STRING
            }
            pace_lexer::TokenKind::Let
            | pace_lexer::TokenKind::Const
            | pace_lexer::TokenKind::Var
            | pace_lexer::TokenKind::Fn
            | pace_lexer::TokenKind::Struct
            | pace_lexer::TokenKind::Class
            | pace_lexer::TokenKind::Actor
            | pace_lexer::TokenKind::Trait
            | pace_lexer::TokenKind::Enum
            | pace_lexer::TokenKind::Type
            | pace_lexer::TokenKind::Static
            | pace_lexer::TokenKind::If
            | pace_lexer::TokenKind::Else
            | pace_lexer::TokenKind::While
            | pace_lexer::TokenKind::For
            | pace_lexer::TokenKind::In
            | pace_lexer::TokenKind::Match
            | pace_lexer::TokenKind::Break
            | pace_lexer::TokenKind::Continue
            | pace_lexer::TokenKind::Return
            | pace_lexer::TokenKind::Is
            | pace_lexer::TokenKind::As
            | pace_lexer::TokenKind::With
            | pace_lexer::TokenKind::Dyn
            | pace_lexer::TokenKind::Import
            | pace_lexer::TokenKind::Catch
            | pace_lexer::TokenKind::Async
            | pace_lexer::TokenKind::Await
            | pace_lexer::TokenKind::Extern
            | pace_lexer::TokenKind::Unsafe
            | pace_lexer::TokenKind::Null
            | pace_lexer::TokenKind::Private => {
                out.push((start, end, 0)); // KEYWORD
            }
            pace_lexer::TokenKind::Int(_) | pace_lexer::TokenKind::Float(_) => {
                out.push((start, end, 2)); // NUMBER
            }
            pace_lexer::TokenKind::Comment(_) | pace_lexer::TokenKind::DocComment(_) => {
                out.push((start, end, 3)); // COMMENT
            }
            pace_lexer::TokenKind::Ident(s) => {
                let is_call = tokens
                    .get(idx + 1)
                    .is_some_and(|next| matches!(next.kind, pace_lexer::TokenKind::LParen));
                let tt = if is_call {
                    6 // FUNCTION
                } else if s.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
                    4 // TYPE
                } else {
                    5 // VARIABLE
                };
                out.push((start, end, tt));
            }
            _ => {}
        }
    }
}

fn collect_interpolated_string_tokens(
    raw: &str,
    base_offset: usize,
    out: &mut Vec<(usize, usize, u32)>,
) {
    let bytes = raw.as_bytes();
    let mut seg_start = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i = (i + 2).min(bytes.len());
            continue;
        }
        if bytes[i] == b'$' && i + 1 < bytes.len() && bytes[i + 1] == b'{' {
            if seg_start < i {
                out.push((base_offset + seg_start, base_offset + i, 1)); // STRING
            }
            let expr_start = i + 2;
            let mut j = expr_start;
            let mut depth = 1usize;
            let mut in_quote = false;
            while j < bytes.len() && depth > 0 {
                if bytes[j] == b'\\' && in_quote {
                    j = (j + 2).min(bytes.len());
                    continue;
                }
                if bytes[j] == b'"' {
                    in_quote = !in_quote;
                } else if !in_quote {
                    if bytes[j] == b'{' {
                        depth += 1;
                    } else if bytes[j] == b'}' {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                }
                j += 1;
            }
            if depth == 0 {
                let expr_slice = &raw[expr_start..j];
                collect_semantic_tokens_for_slice(expr_slice, base_offset + expr_start, out);
                i = j + 1;
                seg_start = i;
                continue;
            }
        }
        i += 1;
    }

    if seg_start < raw.len() {
        out.push((base_offset + seg_start, base_offset + raw.len(), 1)); // STRING
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_semantic_tokens_highlight_function_in_interpolation() {
        let src = "fn main() {\n    println(\"2 + 3 = ${add(2, 3)}\")\n}\n";
        let mut raw_tokens = Vec::new();
        collect_semantic_tokens_for_slice(src, 0, &mut raw_tokens);

        let add_start = src.find("add").unwrap();
        let add_end = add_start + 3;
        let println_start = src.find("println").unwrap();
        let println_end = println_start + 7;

        assert!(
            raw_tokens.contains(&(println_start, println_end, 6)),
            "expected println to be FUNCTION (6): {:?}",
            raw_tokens
        );
        assert!(
            raw_tokens.contains(&(add_start, add_end, 6)),
            "expected add inside interpolation to be FUNCTION (6): {:?}",
            raw_tokens
        );
        // Ensure no single STRING token covers the `add` span
        assert!(
            !raw_tokens
                .iter()
                .any(|&(s, e, tt)| tt == 1 && s <= add_start && e >= add_end),
            "STRING token should not cover interpolated function call: {:?}",
            raw_tokens
        );
    }
}
