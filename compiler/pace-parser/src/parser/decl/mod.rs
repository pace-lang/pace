mod annotations;
mod types;

use pace_ast::{Annotation, Decl, Ident, ImportFilter, ImportItem};
use pace_errors::Diagnostic;
use pace_lexer::{Token, TokenKind};

use super::Parser;

type ParsedParams = (
    Vec<(Ident, pace_ast::Type)>,
    Vec<Option<pace_ast::Expr>>,
    pace_span::Span,
);

impl<'a> Parser<'a> {
    pub(super) fn attach_annotations(decl: &mut Decl, annots: Vec<Annotation>) {
        match decl {
            Decl::Import { annotations, .. }
            | Decl::Function { annotations, .. }
            | Decl::Struct { annotations, .. }
            | Decl::Class { annotations, .. }
            | Decl::Actor { annotations, .. }
            | Decl::Trait { annotations, .. }
            | Decl::Extension { annotations, .. }
            | Decl::Enum { annotations, .. }
            | Decl::TypeAlias { annotations, .. } => {
                *annotations = annots;
            }
            _ => {}
        }
    }

    pub(crate) fn parse_decl(&mut self) -> Result<Decl, Diagnostic> {
        let annotations = self.parse_annotations()?;
        let mut start_span = self.current_span();
        if self.check(&TokenKind::Private) {
            let tok = self.expect(TokenKind::Private)?;
            return Err(Diagnostic::error(
                "'private' is not used on top-level declarations (items are private by default); use 'export' to expose them",
            )
            .with_span(tok.span));
        }

        let mut is_export = false;
        if let Some(Token {
            kind: TokenKind::Ident("export"),
            span,
        }) = &self.current
        {
            start_span = *span;
            is_export = true;
            self.advance();
        }
        let is_private = !is_export;

        if self.check(&TokenKind::Import) {
            let start_tok = self.expect(TokenKind::Import)?;
            if !is_export {
                start_span = start_tok.span;
            }
            let mut path = Vec::new();

            loop {
                match &self.current {
                    Some(Token {
                        kind: TokenKind::Ident(name),
                        span,
                    }) => {
                        path.push(Ident {
                            name: pace_span::intern(name),
                            span: *span,
                        });
                        self.advance();
                    }
                    _ => {
                        return Err(Diagnostic::error("Expected identifier in import path")
                            .with_span(self.current_span()));
                    }
                }

                if self.check(&TokenKind::Dot) {
                    self.advance();
                } else {
                    break;
                }
            }

            let alias = if self.check(&TokenKind::As) {
                self.advance();
                match &self.current {
                    Some(Token {
                        kind: TokenKind::Ident(name),
                        span,
                    }) => {
                        let ident = Ident {
                            name: pace_span::intern(name),
                            span: *span,
                        };
                        self.advance();
                        Some(ident)
                    }
                    _ => {
                        return Err(Diagnostic::error("Expected identifier after 'as'")
                            .with_span(self.current_span()));
                    }
                }
            } else {
                None
            };

            let filter = if self.check(&TokenKind::LBrace) {
                let lbrace = self.expect(TokenKind::LBrace)?;
                if self.check(&TokenKind::Star) {
                    self.advance();
                    let rbrace = self.expect(TokenKind::RBrace)?;
                    Some(ImportFilter::Wildcard(lbrace.span.merge(rbrace.span)))
                } else {
                    let mut items = Vec::new();
                    while !self.check(&TokenKind::RBrace) && self.current.is_some() {
                        let item_name = match &self.current {
                            Some(Token {
                                kind: TokenKind::Ident(name),
                                span,
                            }) => {
                                let ident = Ident {
                                    name: pace_span::intern(name),
                                    span: *span,
                                };
                                self.advance();
                                ident
                            }
                            _ => {
                                return Err(Diagnostic::error(
                                    "Expected symbol name or '*' inside import '{ ... }'",
                                )
                                .with_span(self.current_span()));
                            }
                        };
                        let item_alias = if self.check(&TokenKind::As) {
                            self.advance();
                            match &self.current {
                                Some(Token {
                                    kind: TokenKind::Ident(alias_name),
                                    span,
                                }) => {
                                    let ident = Ident {
                                        name: pace_span::intern(alias_name),
                                        span: *span,
                                    };
                                    self.advance();
                                    Some(ident)
                                }
                                _ => {
                                    return Err(Diagnostic::error(
                                        "Expected alias identifier after 'as'",
                                    )
                                    .with_span(self.current_span()));
                                }
                            }
                        } else {
                            None
                        };
                        let item_span = item_alias
                            .as_ref()
                            .map_or(item_name.span, |a| item_name.span.merge(a.span));
                        items.push(ImportItem {
                            name: item_name,
                            alias: item_alias,
                            span: item_span,
                        });
                        if self.check(&TokenKind::Comma) {
                            self.advance();
                        } else {
                            break;
                        }
                    }
                    let rbrace = self.expect(TokenKind::RBrace)?;
                    if items.is_empty() {
                        return Err(Diagnostic::error(
                            "Expected at least one symbol or '*' inside import '{ ... }'",
                        )
                        .with_span(lbrace.span.merge(rbrace.span)));
                    }
                    Some(ImportFilter::Named(items))
                }
            } else if let Some(Token {
                kind: TokenKind::Ident(kw),
                span,
            }) = &self.current
                && (*kw == "show" || *kw == "hide")
            {
                return Err(Diagnostic::error(format!(
                    "'{}' imports have been replaced by '{{ ... }}'; use 'import mod {{ A, B }}' or 'import mod {{ * }}'",
                    kw
                ))
                .with_span(*span));
            } else {
                None
            };

            let end_span = filter
                .as_ref()
                .and_then(|f| match f {
                    ImportFilter::Named(v) => v.last().map(|i| i.span),
                    ImportFilter::Wildcard(sp) => Some(*sp),
                })
                .or_else(|| alias.as_ref().map(|a| a.span))
                .unwrap_or_else(|| path.last().map_or(start_span, |p| p.span));

            Ok(Decl::Import {
                path,
                alias,
                filter,
                is_export,
                annotations,
                span: start_span.merge(end_span),
            })
        } else if self.check(&TokenKind::Let) {
            let start_tok = self.expect(TokenKind::Let)?;

            let name_tok = match &self.current {
                Some(Token {
                    kind: TokenKind::Ident(name),
                    span,
                }) => {
                    let ident = Ident {
                        name: pace_span::intern(name),
                        span: *span,
                    };
                    self.advance();
                    ident
                }
                _ => {
                    return Err(Diagnostic::error("Expected identifier after 'let'")
                        .with_span(self.current_span()));
                }
            };

            let ty = if self.check(&TokenKind::Colon) {
                self.advance();
                Some(self.parse_type()?)
            } else {
                None
            };

            let mut value = None;
            let span_end = if self.check(&TokenKind::Eq) {
                self.advance();
                let expr = self.parse_expr()?;
                let end = expr.span();
                value = Some(expr);
                end
            } else {
                if ty.is_none() {
                    return Err(Diagnostic::error(
                        "Type annotation is required when an initializer is omitted",
                    )
                    .with_span(self.current_span()));
                }
                ty.as_ref().map(|t| t.span()).unwrap_or(name_tok.span)
            };

            Ok(Decl::Let {
                name: name_tok,
                ty,
                value,
                is_private,
                span: if is_export {
                    start_span.merge(span_end)
                } else {
                    start_tok.span.merge(span_end)
                },
            })
        } else if self.check(&TokenKind::Var) {
            let start_tok = self.expect(TokenKind::Var)?;

            let name_tok = match &self.current {
                Some(Token {
                    kind: TokenKind::Ident(name),
                    span,
                }) => {
                    let ident = Ident {
                        name: pace_span::intern(name),
                        span: *span,
                    };
                    self.advance();
                    ident
                }
                _ => {
                    return Err(Diagnostic::error("Expected identifier after 'var'")
                        .with_span(self.current_span()));
                }
            };

            let ty = if self.check(&TokenKind::Colon) {
                self.advance();
                Some(self.parse_type()?)
            } else {
                None
            };

            let mut value = None;
            let span_end = if self.check(&TokenKind::Eq) {
                self.advance();
                let expr = self.parse_expr()?;
                let end = expr.span();
                value = Some(expr);
                end
            } else {
                if ty.is_none() {
                    return Err(Diagnostic::error(
                        "Type annotation is required when an initializer is omitted",
                    )
                    .with_span(self.current_span()));
                }
                ty.as_ref().map(|t| t.span()).unwrap_or(name_tok.span)
            };

            Ok(Decl::Var {
                name: name_tok,
                ty,
                value,
                is_private,
                span: if is_export {
                    start_span.merge(span_end)
                } else {
                    start_tok.span.merge(span_end)
                },
            })
        } else if self.check(&TokenKind::Const) {
            let start_tok = self.expect(TokenKind::Const)?;

            let name_tok = match &self.current {
                Some(Token {
                    kind: TokenKind::Ident(name),
                    span,
                }) => {
                    let ident = Ident {
                        name: pace_span::intern(name),
                        span: *span,
                    };
                    self.advance();
                    ident
                }
                _ => {
                    return Err(Diagnostic::error("Expected identifier after 'const'")
                        .with_span(self.current_span()));
                }
            };

            let ty = if self.check(&TokenKind::Colon) {
                self.advance();
                Some(self.parse_type()?)
            } else {
                None
            };

            self.expect(TokenKind::Eq)?;
            let value = self.parse_expr()?;
            let end_span = value.span();

            Ok(Decl::Const {
                name: name_tok,
                ty,
                value,
                is_private,
                span: if is_export {
                    start_span.merge(end_span)
                } else {
                    start_tok.span.merge(end_span)
                },
            })
        } else if self.check(&TokenKind::Unsafe) {
            let unsafe_tok = self.expect(TokenKind::Unsafe)?;
            let eff_start = if is_export {
                start_span
            } else {
                unsafe_tok.span
            };
            if self.check(&TokenKind::LBrace) {
                let block = self.parse_block()?;
                let span = eff_start.merge(block.span);
                Ok(Decl::Expr(pace_ast::Expr::Unsafe { block, span }, span))
            } else {
                let is_async = if self.check(&TokenKind::Async) {
                    self.advance();
                    true
                } else {
                    false
                };
                let mut decl =
                    self.parse_fn_decl_inner(is_private, is_async, false, true, false, eff_start)?;
                Self::attach_annotations(&mut decl, annotations);
                Ok(decl)
            }
        } else if self.check(&TokenKind::Async) {
            self.advance();
            let mut decl = self.parse_fn_decl(is_private, true, start_span)?;
            Self::attach_annotations(&mut decl, annotations);
            Ok(decl)
        } else if self.check(&TokenKind::Extern) {
            let extern_tok = self.expect(TokenKind::Extern)?;
            let eff_start = if is_export {
                start_span
            } else {
                extern_tok.span
            };
            let abi = if let Some(Token {
                kind: TokenKind::String(s),
                span: abi_span,
            }) = &self.current
            {
                let abi_val = s.trim_matches('"').to_string();
                if abi_val != "C" {
                    return Err(Diagnostic::error(format!(
                        "Unsupported extern ABI \"{}\"; only \"C\" is supported",
                        abi_val
                    ))
                    .with_span(*abi_span));
                }
                self.advance();
                Some(abi_val)
            } else {
                None
            };
            if self.check(&TokenKind::LBrace) {
                self.advance();
                let mut items = Vec::new();
                while !self.check(&TokenKind::RBrace) && self.current.is_some() {
                    let item_annots = self.parse_annotations()?;
                    let item_private = if let Some(Token {
                        kind: TokenKind::Ident("export"),
                        ..
                    }) = &self.current
                    {
                        self.advance();
                        false
                    } else {
                        true
                    };
                    let item_start = self.current_span();
                    if self.check(&TokenKind::Const) {
                        self.advance();
                        let name_tok = match &self.current {
                            Some(Token {
                                kind: TokenKind::Ident(name),
                                span,
                            }) => {
                                let ident = Ident {
                                    name: pace_span::intern(name),
                                    span: *span,
                                };
                                self.advance();
                                ident
                            }
                            _ => {
                                return Err(Diagnostic::error(
                                    "Expected constant name after 'const' in extern block",
                                )
                                .with_span(self.current_span()));
                            }
                        };
                        self.expect(TokenKind::Colon)?;
                        let ty = self.parse_type()?;
                        let end_span = ty.span();
                        items.push(Decl::ExternConst {
                            name: name_tok,
                            ty,
                            is_private: item_private,
                            annotations: item_annots,
                            span: item_start.merge(end_span),
                        });
                    } else if self.check(&TokenKind::Fn) {
                        let mut decl = self.parse_fn_decl_inner(
                            item_private,
                            false,
                            true,
                            false,
                            false,
                            item_start,
                        )?;
                        Self::attach_annotations(&mut decl, item_annots);
                        items.push(decl);
                    } else {
                        return Err(Diagnostic::error(
                            "Expected 'fn' or 'const' inside 'extern' block",
                        )
                        .with_span(self.current_span()));
                    }
                }
                let rbrace = self.expect(TokenKind::RBrace)?;
                return Ok(Decl::ExternBlock {
                    abi,
                    items,
                    is_private,
                    annotations,
                    span: eff_start.merge(rbrace.span),
                });
            }
            if abi.is_some() {
                return Err(Diagnostic::error("Expected '{' after extern ABI string")
                    .with_span(self.current_span()));
            }
            if self.check(&TokenKind::Const) {
                self.advance();
                let name_tok = match &self.current {
                    Some(Token {
                        kind: TokenKind::Ident(name),
                        span,
                    }) => {
                        let ident = Ident {
                            name: pace_span::intern(name),
                            span: *span,
                        };
                        self.advance();
                        ident
                    }
                    _ => {
                        return Err(Diagnostic::error(
                            "Expected constant name after 'extern const'",
                        )
                        .with_span(self.current_span()));
                    }
                };
                self.expect(TokenKind::Colon)?;
                let ty = self.parse_type()?;
                let end_span = ty.span();
                return Ok(Decl::ExternConst {
                    name: name_tok,
                    ty,
                    is_private,
                    annotations,
                    span: eff_start.merge(end_span),
                });
            }
            let mut decl =
                self.parse_fn_decl_inner(is_private, false, true, false, false, eff_start)?;
            Self::attach_annotations(&mut decl, annotations);
            Ok(decl)
        } else if self.check(&TokenKind::Fn) {
            let mut decl = self.parse_fn_decl(is_private, false, start_span)?;
            Self::attach_annotations(&mut decl, annotations);
            Ok(decl)
        } else if self.check(&TokenKind::Struct) {
            let mut decl = self.parse_struct_decl(is_private, start_span)?;
            Self::attach_annotations(&mut decl, annotations);
            Ok(decl)
        } else if self.check(&TokenKind::Class) {
            let mut decl = self.parse_class_decl(is_private, start_span)?;
            Self::attach_annotations(&mut decl, annotations);
            Ok(decl)
        } else if self.check(&TokenKind::Actor) {
            let mut decl = self.parse_actor_decl(is_private, start_span)?;
            Self::attach_annotations(&mut decl, annotations);
            Ok(decl)
        } else if self.check(&TokenKind::Trait) {
            let mut decl = self.parse_trait_decl(is_private, start_span)?;
            Self::attach_annotations(&mut decl, annotations);
            Ok(decl)
        } else if self.is_extension_decl_start() {
            let mut decl = self.parse_extension_decl(is_private, start_span)?;
            Self::attach_annotations(&mut decl, annotations);
            Ok(decl)
        } else if self.check(&TokenKind::Enum) {
            let mut decl = self.parse_enum_decl(is_private, start_span)?;
            Self::attach_annotations(&mut decl, annotations);
            Ok(decl)
        } else if self.check(&TokenKind::Type) {
            let mut decl = self.parse_type_alias_decl(is_private, start_span)?;
            Self::attach_annotations(&mut decl, annotations);
            Ok(decl)
        } else if self.check(&TokenKind::Catch) {
            let span = self.current_span();
            self.advance();
            Err(Diagnostic::error(
                "'catch' must follow an expression (e.g. 'expr catch err { ... }' or 'expr catch => fallback').",
            ).with_span(span))
        } else {
            let expr = self.parse_expr()?;
            let span = expr.span();
            Ok(Decl::Expr(expr, span))
        }
    }
    pub(crate) fn parse_fn_decl(
        &mut self,
        is_private: bool,
        is_async: bool,
        start_span: pace_span::Span,
    ) -> Result<Decl, Diagnostic> {
        self.parse_fn_decl_inner(is_private, is_async, false, false, false, start_span)
    }

    pub(crate) fn parse_trait_fn_decl(
        &mut self,
        is_private: bool,
        is_async: bool,
        start_span: pace_span::Span,
    ) -> Result<Decl, Diagnostic> {
        self.parse_fn_decl_inner(is_private, is_async, false, false, true, start_span)
    }

    pub(crate) fn parse_fn_decl_inner(
        &mut self,
        is_private: bool,
        is_async: bool,
        is_extern: bool,
        is_unsafe: bool,
        allow_bodiless: bool,
        start_span: pace_span::Span,
    ) -> Result<Decl, Diagnostic> {
        let start_tok = self.expect(TokenKind::Fn)?;

        let name_tok = match &self.current {
            Some(Token {
                kind: TokenKind::Ident(name),
                span,
            }) => {
                let ident = Ident {
                    name: pace_span::intern(name),
                    span: *span,
                };
                self.advance();
                ident
            }
            _ => {
                return Err(Diagnostic::error("Expected identifier after 'fn'")
                    .with_span(self.current_span()));
            }
        };

        let generic_params = self.parse_generic_params()?;

        let (params, param_defaults, rparen_span) = self.parse_param_list(!is_extern)?;

        let mut return_type = None;
        if self.check(&TokenKind::Arrow) {
            self.advance();
            return_type = Some(self.parse_type()?);
        }

        let body = if is_extern {
            if self.check(&TokenKind::LBrace) {
                return Err(
                    Diagnostic::error("extern fn declarations cannot have a body")
                        .with_span(self.current_span()),
                );
            }
            let sig_end = return_type
                .as_ref()
                .map(|t| t.span())
                .unwrap_or(rparen_span);
            pace_ast::Block {
                statements: vec![],
                span: pace_span::Span::new(sig_end.file_id, sig_end.end, sig_end.end),
            }
        } else if self.check(&TokenKind::LBrace) {
            self.parse_block()?
        } else if self.check(&TokenKind::FatArrow) {
            let arrow_tok = self.expect(TokenKind::FatArrow)?;
            let expr = self.parse_expr()?;
            let body_span = arrow_tok.span.merge(expr.span());
            let stmt = if return_type.is_some() {
                pace_ast::Stmt::Return(Some(expr), body_span)
            } else {
                pace_ast::Stmt::ExprStmt(expr, body_span)
            };
            pace_ast::Block {
                statements: vec![stmt],
                span: body_span,
            }
        } else if allow_bodiless {
            let sig_end = return_type
                .as_ref()
                .map(|t| t.span())
                .unwrap_or(rparen_span);
            pace_ast::Block {
                statements: vec![],
                span: pace_span::Span::new(sig_end.file_id, sig_end.end, sig_end.end),
            }
        } else {
            return Err(
                Diagnostic::error("Expected '{' for function body").with_span(self.current_span())
            );
        };
        let end_span = body.span;

        Ok(Decl::Function {
            name: name_tok,
            generic_params,
            params,
            param_defaults,
            return_type,
            body,
            is_static: false,
            is_private,
            is_async,
            is_extern,
            is_unsafe,
            annotations: Vec::new(),
            span: if is_private || is_async || is_extern || is_unsafe {
                start_span.merge(end_span)
            } else {
                start_tok.span.merge(end_span)
            },
        })
    }

    pub(super) fn parse_param_list(
        &mut self,
        allow_defaults: bool,
    ) -> Result<ParsedParams, Diagnostic> {
        self.expect(TokenKind::LParen)?;
        let mut params = Vec::new();
        let mut param_defaults = Vec::new();
        while !self.check(&TokenKind::RParen) && self.current.is_some() {
            let param_name = match &self.current {
                Some(Token {
                    kind: TokenKind::Ident(name),
                    span,
                }) => {
                    let ident = Ident {
                        name: pace_span::intern(name),
                        span: *span,
                    };
                    self.advance();
                    ident
                }
                _ => {
                    return Err(
                        Diagnostic::error("Expected parameter name").with_span(self.current_span())
                    );
                }
            };

            self.expect(TokenKind::Colon)?;
            let param_type = self.parse_type()?;
            let default_expr = if self.check(&TokenKind::Eq) {
                if !allow_defaults {
                    return Err(Diagnostic::error(
                        "extern fn parameters cannot have default values",
                    )
                    .with_span(self.current_span()));
                }
                self.advance();
                Some(self.parse_expr()?)
            } else {
                None
            };

            params.push((param_name, param_type));
            param_defaults.push(default_expr);

            if self.check(&TokenKind::Comma) {
                self.advance();
            } else {
                break;
            }
        }
        let rparen_tok = self.expect(TokenKind::RParen)?;
        Ok((params, param_defaults, rparen_tok.span))
    }
}
