use pace_ast::{Decl, EnumVariant, Ident};
use pace_errors::Diagnostic;
use pace_lexer::{Token, TokenKind};

use super::super::Parser;

impl<'a> Parser<'a> {
    pub(crate) fn parse_struct_decl(
        &mut self,
        is_private: bool,
        start_span: pace_span::Span,
    ) -> Result<Decl, Diagnostic> {
        let start_tok = self.expect(TokenKind::Struct)?;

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
                return Err(Diagnostic::error("Expected identifier after 'struct'")
                    .with_span(self.current_span()));
            }
        };

        let generic_params = self.parse_generic_params()?;

        let with = self.parse_with_clause()?;

        self.expect(TokenKind::LBrace)?;
        let mut fields = Vec::new();
        let mut static_fields = Vec::new();
        let mut const_fields = Vec::new();
        let mut methods = Vec::new();

        while !self.check(&TokenKind::RBrace) && self.current.is_some() {
            let member_res: Result<(), Diagnostic> = (|| {
                let member_annotations = self.parse_annotations()?;
                let mut is_field_private = false;
                if self.check(&TokenKind::Private) {
                    self.advance();
                    is_field_private = true;
                }

                if self.check(&TokenKind::Const) {
                    self.advance();
                    if let Some(Token {
                        kind: TokenKind::Ident(name),
                        span,
                    }) = &self.current
                    {
                        let field_name = Ident {
                            name: pace_span::intern(name),
                            span: *span,
                        };
                        self.advance();

                        self.expect(TokenKind::Colon)?;
                        let field_type = self.parse_type()?;

                        self.expect(TokenKind::Eq)?;
                        let field_value = self.parse_expr()?;

                        const_fields.push(pace_ast::ConstFieldDef {
                            name: field_name,
                            ty: field_type,
                            value: field_value,
                            is_private: is_field_private,
                        });

                        if self.check(&TokenKind::Comma) {
                            self.advance();
                        }
                    } else {
                        return Err(Diagnostic::error("Expected identifier after 'const'")
                            .with_span(self.current_span()));
                    }
                } else if self.check(&TokenKind::Static) {
                    self.advance();

                    let mut is_async = false;
                    if self.check(&TokenKind::Async) {
                        self.advance();
                        is_async = true;
                    }

                    if self.check(&TokenKind::Fn) {
                        let mut func =
                            self.parse_fn_decl(is_field_private, is_async, self.current_span())?;
                        if let Decl::Function {
                            ref mut is_static,
                            ref mut annotations,
                            ..
                        } = func
                        {
                            *is_static = true;
                            annotations.extend(member_annotations);
                        }
                        methods.push(func);
                    } else if let Some(Token {
                        kind: TokenKind::Ident(name),
                        span,
                    }) = &self.current
                    {
                        let field_name = Ident {
                            name: pace_span::intern(name),
                            span: *span,
                        };
                        self.advance();

                        self.expect(TokenKind::Colon)?;
                        let field_type = self.parse_type()?;

                        self.expect(TokenKind::Eq)?;
                        let field_value = self.parse_expr()?;

                        static_fields.push(pace_ast::StaticFieldDef {
                            name: field_name,
                            ty: field_type,
                            value: field_value,
                            is_private: is_field_private,
                        });

                        if self.check(&TokenKind::Comma) {
                            self.advance();
                        }
                    } else {
                        return Err(Diagnostic::error(
                            "Expected function or identifier after 'static'",
                        )
                        .with_span(self.current_span()));
                    }
                } else if self.check(&TokenKind::Async) {
                    self.advance();
                    let mut func =
                        self.parse_fn_decl(is_field_private, true, self.current_span())?;
                    Self::attach_annotations(&mut func, member_annotations);
                    methods.push(func);
                } else if self.check(&TokenKind::Fn) {
                    let mut func =
                        self.parse_fn_decl(is_field_private, false, self.current_span())?;
                    Self::attach_annotations(&mut func, member_annotations);
                    methods.push(func);
                } else if self.check(&TokenKind::Let)
                    || self.check(&TokenKind::Var)
                    || matches!(
                        &self.current,
                        Some(Token {
                            kind: TokenKind::Ident(_),
                            ..
                        })
                    )
                {
                    let mut is_mut = false;
                    if self.check(&TokenKind::Let) {
                        self.advance();
                    } else if self.check(&TokenKind::Var) {
                        is_mut = true;
                        self.advance();
                    }

                    if let Some(Token {
                        kind: TokenKind::Ident(name),
                        span,
                    }) = self.current.clone()
                    {
                        if name == "init" {
                            return Err(Diagnostic::error(
                            "Constructors must be declared with 'fn init(...)' instead of bare 'init(...)'",
                        )
                        .with_span(span));
                        }

                        let field_name = Ident {
                            name: pace_span::intern(name),
                            span,
                        };
                        self.advance();

                        self.expect(TokenKind::Colon)?;
                        let field_type = self.parse_type()?;

                        let mut field_value = None;
                        if self.check(&TokenKind::Eq) {
                            self.advance();
                            field_value = Some(self.parse_expr()?);
                        }

                        fields.push(pace_ast::FieldDef {
                            name: field_name,
                            ty: field_type,
                            default_value: field_value,
                            is_mut,
                            is_private: is_field_private,
                            annotations: member_annotations,
                        });
                    } else {
                        return Err(Diagnostic::error("Expected field name after let/var")
                            .with_span(self.current_span()));
                    }

                    if self.check(&TokenKind::Comma) || self.check(&TokenKind::Semi) {
                        self.advance();
                    }
                } else {
                    return Err(Diagnostic::error("Expected field or method in struct")
                        .with_span(self.current_span()));
                }
                Ok(())
            })();
            if let Err(diag) = member_res {
                self.diagnostics.push(diag);
                self.synchronize_in_type_body();
            }
        }

        let end_tok = self.expect(TokenKind::RBrace)?;

        Ok(Decl::Struct {
            name: name_tok,
            generic_params,
            with,
            fields,
            static_fields,
            const_fields,
            methods,
            is_private,
            annotations: Vec::new(),
            span: if is_private {
                start_span.merge(end_tok.span)
            } else {
                start_tok.span.merge(end_tok.span)
            },
        })
    }

    pub(crate) fn parse_trait_decl(
        &mut self,
        is_private: bool,
        start_span: pace_span::Span,
    ) -> Result<Decl, Diagnostic> {
        let start_tok = self.expect(TokenKind::Trait)?;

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
                return Err(Diagnostic::error("Expected identifier after 'trait'")
                    .with_span(self.current_span()));
            }
        };

        let generic_params = self.parse_generic_params()?;

        self.expect(TokenKind::LBrace)?;
        let mut methods = Vec::new();

        while !self.check(&TokenKind::RBrace) && self.current.is_some() {
            let member_res: Result<(), Diagnostic> = (|| {
                let member_annotations = self.parse_annotations()?;
                let mut is_field_private = false;
                if self.check(&TokenKind::Private) {
                    self.advance();
                    is_field_private = true;
                }

                if self.check(&TokenKind::Async) {
                    self.advance();
                    let mut func =
                        self.parse_trait_fn_decl(is_field_private, true, self.current_span())?;
                    Self::attach_annotations(&mut func, member_annotations);
                    methods.push(func);
                } else if self.check(&TokenKind::Fn) {
                    let mut func =
                        self.parse_trait_fn_decl(is_field_private, false, self.current_span())?;
                    Self::attach_annotations(&mut func, member_annotations);
                    methods.push(func);
                } else {
                    return Err(Diagnostic::error("Expected method in trait")
                        .with_span(self.current_span()));
                }
                Ok(())
            })();
            if let Err(diag) = member_res {
                self.diagnostics.push(diag);
                self.synchronize_in_type_body();
            }
        }
        let end_tok = self.expect(TokenKind::RBrace)?;

        Ok(Decl::Trait {
            name: name_tok,
            generic_params,
            methods,
            is_private,
            annotations: Vec::new(),
            span: if is_private {
                start_span.merge(end_tok.span)
            } else {
                start_tok.span.merge(end_tok.span)
            },
        })
    }

    pub(crate) fn is_extension_decl_start(&self) -> bool {
        let Some(Token {
            kind: TokenKind::Ident("extension"),
            ..
        }) = &self.current
        else {
            return false;
        };
        let mut la = self.lexer.clone();
        let mut next_tok = || loop {
            match la.next() {
                Some(Ok(tok))
                    if matches!(
                        tok.kind,
                        TokenKind::Comment(_) | TokenKind::DocComment(_)
                    ) => {}
                Some(Ok(tok)) => return Some(tok),
                Some(Err(_)) => continue,
                None => return None,
            }
        };
        match next_tok().map(|t| t.kind) {
            Some(TokenKind::Ident("on")) | Some(TokenKind::Lt) => true,
            Some(TokenKind::Ident(_)) => matches!(
                next_tok().map(|t| t.kind),
                Some(TokenKind::Ident("on")) | Some(TokenKind::Lt)
            ),
            _ => false,
        }
    }

    pub(crate) fn parse_extension_decl(
        &mut self,
        is_private: bool,
        start_span: pace_span::Span,
    ) -> Result<Decl, Diagnostic> {
        let ext_span = match &self.current {
            Some(Token {
                kind: TokenKind::Ident("extension"),
                span,
            }) => {
                let s = *span;
                self.advance();
                s
            }
            _ => {
                return Err(Diagnostic::error("Expected 'extension'")
                    .with_span(self.current_span()));
            }
        };

        let name = match &self.current {
            Some(Token {
                kind: TokenKind::Ident(n),
                span,
            }) if *n != "on" => {
                let ident = Ident {
                    name: pace_span::intern(n),
                    span: *span,
                };
                self.advance();
                Some(ident)
            }
            _ => None,
        };

        let generic_params = self.parse_generic_params()?;

        match &self.current {
            Some(Token {
                kind: TokenKind::Ident("on"),
                ..
            }) => {
                self.advance();
            }
            _ => {
                return Err(
                    Diagnostic::error("Expected 'on' before target type in extension")
                        .with_span(self.current_span()),
                );
            }
        }

        let target_type = self.parse_type()?;
        let with = self.parse_with_clause()?;

        self.expect(TokenKind::LBrace)?;
        let mut methods = Vec::new();

        while !self.check(&TokenKind::RBrace) && self.current.is_some() {
            let member_res: Result<(), Diagnostic> = (|| {
                let member_annotations = self.parse_annotations()?;
                let mut is_field_private = false;
                if self.check(&TokenKind::Private) {
                    self.advance();
                    is_field_private = true;
                }

                if self.check(&TokenKind::Static) {
                    self.advance();
                    let mut is_async = false;
                    if self.check(&TokenKind::Async) {
                        self.advance();
                        is_async = true;
                    }
                    if self.check(&TokenKind::Fn) {
                        let mut func = self.parse_fn_decl(
                            is_field_private,
                            is_async,
                            self.current_span(),
                        )?;
                        if let Decl::Function {
                            ref mut is_static,
                            ref mut annotations,
                            ..
                        } = func
                        {
                            *is_static = true;
                            annotations.extend(member_annotations);
                        }
                        methods.push(func);
                    } else {
                        return Err(Diagnostic::error(
                            "Only methods ('fn', 'async fn', 'static fn') are allowed in extension blocks",
                        )
                        .with_span(self.current_span()));
                    }
                } else if self.check(&TokenKind::Async) {
                    self.advance();
                    let mut func =
                        self.parse_fn_decl(is_field_private, true, self.current_span())?;
                    Self::attach_annotations(&mut func, member_annotations);
                    methods.push(func);
                } else if self.check(&TokenKind::Fn) {
                    let mut func =
                        self.parse_fn_decl(is_field_private, false, self.current_span())?;
                    Self::attach_annotations(&mut func, member_annotations);
                    methods.push(func);
                } else {
                    return Err(Diagnostic::error(
                        "Expected method in extension block (fields are not allowed)",
                    )
                    .with_span(self.current_span()));
                }
                Ok(())
            })();
            if let Err(diag) = member_res {
                self.diagnostics.push(diag);
                self.synchronize_in_type_body();
            }
        }
        let end_tok = self.expect(TokenKind::RBrace)?;

        Ok(Decl::Extension {
            name,
            generic_params,
            target_type,
            with,
            methods,
            is_private,
            annotations: Vec::new(),
            span: if is_private {
                ext_span.merge(end_tok.span)
            } else {
                start_span.merge(end_tok.span)
            },
        })
    }

    pub(crate) fn parse_class_decl(
        &mut self,
        is_private: bool,
        start_span: pace_span::Span,
    ) -> Result<Decl, Diagnostic> {
        let start_tok = self.expect(TokenKind::Class)?;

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
                return Err(Diagnostic::error("Expected identifier after 'class'")
                    .with_span(self.current_span()));
            }
        };

        let generic_params = self.parse_generic_params()?;

        let with = self.parse_with_clause()?;

        self.expect(TokenKind::LBrace)?;
        let mut fields = Vec::new();
        let mut static_fields = Vec::new();
        let mut const_fields = Vec::new();
        let mut methods = Vec::new();

        while !self.check(&TokenKind::RBrace) && self.current.is_some() {
            let member_res: Result<(), Diagnostic> = (|| {
                let member_annotations = self.parse_annotations()?;
                let mut is_field_private = false;
                if self.check(&TokenKind::Private) {
                    self.advance();
                    is_field_private = true;
                }

                if self.check(&TokenKind::Const) {
                    self.advance();
                    if let Some(Token {
                        kind: TokenKind::Ident(name),
                        span,
                    }) = &self.current
                    {
                        let field_name = Ident {
                            name: pace_span::intern(name),
                            span: *span,
                        };
                        self.advance();

                        self.expect(TokenKind::Colon)?;
                        let field_type = self.parse_type()?;

                        self.expect(TokenKind::Eq)?;
                        let field_value = self.parse_expr()?;

                        const_fields.push(pace_ast::ConstFieldDef {
                            name: field_name,
                            ty: field_type,
                            value: field_value,
                            is_private: is_field_private,
                        });

                        if self.check(&TokenKind::Comma) {
                            self.advance();
                        }
                    } else {
                        return Err(Diagnostic::error("Expected identifier after 'const'")
                            .with_span(self.current_span()));
                    }
                } else if self.check(&TokenKind::Static) {
                    self.advance();

                    let mut is_async = false;
                    if self.check(&TokenKind::Async) {
                        self.advance();
                        is_async = true;
                    }

                    if self.check(&TokenKind::Fn) {
                        let mut func =
                            self.parse_fn_decl(is_field_private, is_async, self.current_span())?;
                        if let Decl::Function {
                            ref mut is_static,
                            ref mut annotations,
                            ..
                        } = func
                        {
                            *is_static = true;
                            annotations.extend(member_annotations);
                        }
                        methods.push(func);
                    } else if let Some(Token {
                        kind: TokenKind::Ident(name),
                        span,
                    }) = &self.current
                    {
                        let field_name = Ident {
                            name: pace_span::intern(name),
                            span: *span,
                        };
                        self.advance();

                        self.expect(TokenKind::Colon)?;
                        let field_type = self.parse_type()?;

                        self.expect(TokenKind::Eq)?;
                        let field_value = self.parse_expr()?;

                        static_fields.push(pace_ast::StaticFieldDef {
                            name: field_name,
                            ty: field_type,
                            value: field_value,
                            is_private: is_field_private,
                        });

                        if self.check(&TokenKind::Comma) {
                            self.advance();
                        }
                    } else {
                        return Err(Diagnostic::error(
                            "Expected function or identifier after 'static'",
                        )
                        .with_span(self.current_span()));
                    }
                } else if matches!(
                    &self.current,
                    Some(Token {
                        kind: TokenKind::Ident("override"),
                        ..
                    })
                ) {
                    let span = self.current_span();
                    return Err(Diagnostic::error(
                    "The 'override' keyword is not supported; class inheritance was removed in favor of 'trait' and 'with'",
                )
                .with_span(span));
                } else if self.check(&TokenKind::Async) || self.check(&TokenKind::Fn) {
                    let mut is_async = false;
                    if self.check(&TokenKind::Async) {
                        self.advance();
                        is_async = true;
                    }

                    if self.check(&TokenKind::Fn) {
                        let mut func =
                            self.parse_fn_decl(is_field_private, is_async, self.current_span())?;
                        Self::attach_annotations(&mut func, member_annotations);
                        methods.push(func);
                    } else {
                        return Err(Diagnostic::error("Expected 'fn' after 'async'")
                            .with_span(self.current_span()));
                    }
                } else if self.check(&TokenKind::Let)
                    || self.check(&TokenKind::Var)
                    || matches!(
                        &self.current,
                        Some(Token {
                            kind: TokenKind::Ident(_),
                            ..
                        })
                    )
                {
                    let mut is_mut = false;
                    if self.check(&TokenKind::Let) {
                        self.advance();
                    } else if self.check(&TokenKind::Var) {
                        is_mut = true;
                        self.advance();
                    }

                    if let Some(Token {
                        kind: TokenKind::Ident(name),
                        span,
                    }) = self.current.clone()
                    {
                        if name == "init" {
                            return Err(Diagnostic::error(
                            "Constructors must be declared with 'fn init(...)' instead of bare 'init(...)'",
                        )
                        .with_span(span));
                        }

                        let field_name = Ident {
                            name: pace_span::intern(name),
                            span,
                        };
                        self.advance();

                        self.expect(TokenKind::Colon)?;
                        let field_type = self.parse_type()?;

                        let mut field_value = None;
                        if self.check(&TokenKind::Eq) {
                            self.advance();
                            field_value = Some(self.parse_expr()?);
                        }

                        fields.push(pace_ast::FieldDef {
                            name: field_name,
                            ty: field_type,
                            default_value: field_value,
                            is_mut,
                            is_private: is_field_private,
                            annotations: member_annotations,
                        });
                    } else {
                        return Err(Diagnostic::error("Expected field name after let/var")
                            .with_span(self.current_span()));
                    }

                    if self.check(&TokenKind::Comma) || self.check(&TokenKind::Semi) {
                        self.advance();
                    }
                } else {
                    return Err(Diagnostic::error("Expected field or method in class")
                        .with_span(self.current_span()));
                }
                Ok(())
            })();
            if let Err(diag) = member_res {
                self.diagnostics.push(diag);
                self.synchronize_in_type_body();
            }
        }

        let end_tok = self.expect(TokenKind::RBrace)?;

        Ok(Decl::Class {
            name: name_tok,
            generic_params,
            with,
            fields,
            static_fields,
            const_fields,
            methods,
            is_private,
            annotations: Vec::new(),
            span: if is_private {
                start_span.merge(end_tok.span)
            } else {
                start_tok.span.merge(end_tok.span)
            },
        })
    }

    pub(crate) fn parse_actor_decl(
        &mut self,
        is_private: bool,
        start_span: pace_span::Span,
    ) -> Result<Decl, Diagnostic> {
        let start_tok = self.expect(TokenKind::Actor)?;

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
                return Err(Diagnostic::error("Expected identifier after 'actor'")
                    .with_span(self.current_span()));
            }
        };

        let generic_params = self.parse_generic_params()?;
        let with = self.parse_with_clause()?;

        self.expect(TokenKind::LBrace)?;
        let mut fields = Vec::new();
        let mut methods = Vec::new();

        while !self.check(&TokenKind::RBrace) && self.current.is_some() {
            let member_res: Result<(), Diagnostic> = (|| {
                let member_annotations = self.parse_annotations()?;
                let mut is_field_private = false;
                if self.check(&TokenKind::Private) {
                    self.advance();
                    is_field_private = true;
                }

                if self.check(&TokenKind::Async) || self.check(&TokenKind::Fn) {
                    let mut is_async = false;
                    if self.check(&TokenKind::Async) {
                        self.advance();
                        is_async = true;
                    }

                    if self.check(&TokenKind::Fn) {
                        let mut func =
                            self.parse_fn_decl(is_field_private, is_async, self.current_span())?;
                        Self::attach_annotations(&mut func, member_annotations);
                        methods.push(func);
                    } else {
                        return Err(Diagnostic::error("Expected 'fn' after 'async'")
                            .with_span(self.current_span()));
                    }
                } else if self.check(&TokenKind::Let)
                    || self.check(&TokenKind::Var)
                    || matches!(
                        &self.current,
                        Some(Token {
                            kind: TokenKind::Ident(_),
                            ..
                        })
                    )
                {
                    let mut is_mut = false;
                    if self.check(&TokenKind::Let) {
                        self.advance();
                    } else if self.check(&TokenKind::Var) {
                        is_mut = true;
                        self.advance();
                    }

                    if let Some(Token {
                        kind: TokenKind::Ident(name),
                        span,
                    }) = self.current.clone()
                    {
                        if name == "init" {
                            return Err(Diagnostic::error(
                            "Constructors must be declared with 'fn init(...)' instead of bare 'init(...)'",
                        )
                        .with_span(span));
                        }

                        let field_name = Ident {
                            name: pace_span::intern(name),
                            span,
                        };
                        self.advance();

                        self.expect(TokenKind::Colon)?;
                        let field_type = self.parse_type()?;

                        let mut field_value = None;
                        if self.check(&TokenKind::Eq) {
                            self.advance();
                            field_value = Some(self.parse_expr()?);
                        }

                        fields.push(pace_ast::FieldDef {
                            name: field_name,
                            ty: field_type,
                            default_value: field_value,
                            is_mut,
                            is_private: is_field_private,
                            annotations: member_annotations,
                        });
                    } else {
                        return Err(Diagnostic::error("Expected field name after let/var")
                            .with_span(self.current_span()));
                    }

                    if self.check(&TokenKind::Comma) || self.check(&TokenKind::Semi) {
                        self.advance();
                    }
                } else {
                    return Err(Diagnostic::error("Expected field or method in actor")
                        .with_span(self.current_span()));
                }
                Ok(())
            })();
            if let Err(diag) = member_res {
                self.diagnostics.push(diag);
                self.synchronize_in_type_body();
            }
        }

        let end_tok = self.expect(TokenKind::RBrace)?;

        Ok(Decl::Actor {
            name: name_tok,
            generic_params,
            with,
            fields,
            methods,
            is_private,
            annotations: Vec::new(),
            span: if is_private {
                start_span.merge(end_tok.span)
            } else {
                start_tok.span.merge(end_tok.span)
            },
        })
    }

    pub(crate) fn parse_enum_decl(
        &mut self,
        is_private: bool,
        start_span: pace_span::Span,
    ) -> Result<Decl, Diagnostic> {
        let start_tok = self.expect(TokenKind::Enum)?;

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
                return Err(Diagnostic::error("Expected identifier after 'enum'")
                    .with_span(self.current_span()));
            }
        };

        let generic_params = self.parse_generic_params()?;

        self.expect(TokenKind::LBrace)?;
        let mut variants = Vec::new();

        while !self.check(&TokenKind::RBrace) && self.current.is_some() {
            let variant_res: Result<(), Diagnostic> = (|| {
                let variant_annotations = self.parse_annotations()?;
                let variant_name = match &self.current {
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
                        return Err(Diagnostic::error("Expected variant name")
                            .with_span(self.current_span()));
                    }
                };

                let mut fields = None;
                let mut v_end_span = variant_name.span;

                if self.check(&TokenKind::LParen) {
                    self.advance();
                    let mut vfields = Vec::new();
                    while !self.check(&TokenKind::RParen) && self.current.is_some() {
                        let field_name = match &self.current {
                            Some(Token {
                                kind: TokenKind::Ident(n),
                                span,
                            }) => Ident {
                                name: pace_span::intern(n),
                                span: *span,
                            },
                            _ => {
                                return Err(Diagnostic::error("Expected field name")
                                    .with_span(self.current_span()));
                            }
                        };
                        self.advance();
                        self.expect(TokenKind::Colon)?;
                        let field_ty = self.parse_type()?;
                        vfields.push((field_name, field_ty));
                        if self.check(&TokenKind::Comma) {
                            self.advance();
                        }
                    }
                    let rparen = self.expect(TokenKind::RParen)?;
                    v_end_span = rparen.span;
                    fields = Some(vfields);
                }

                if self.check(&TokenKind::Comma) {
                    self.advance();
                }

                variants.push(EnumVariant {
                    name: variant_name,
                    fields,
                    annotations: variant_annotations,
                    span: variant_name.span.merge(v_end_span),
                });
                Ok(())
            })();
            if let Err(diag) = variant_res {
                self.diagnostics.push(diag);
                self.synchronize_in_type_body();
            }
        }

        let end_tok = self.expect(TokenKind::RBrace)?;

        Ok(Decl::Enum {
            name: name_tok,
            generic_params,
            variants,
            is_private,
            annotations: Vec::new(),
            span: if is_private {
                start_span.merge(end_tok.span)
            } else {
                start_tok.span.merge(end_tok.span)
            },
        })
    }

    pub(crate) fn parse_type_alias_decl(
        &mut self,
        is_private: bool,
        start_span: pace_span::Span,
    ) -> Result<Decl, Diagnostic> {
        let start_tok = self.expect(TokenKind::Type)?;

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
                return Err(Diagnostic::error("Expected identifier after 'type'")
                    .with_span(self.current_span()));
            }
        };

        let generic_params = self.parse_generic_params()?;
        self.expect(TokenKind::Eq)?;
        let ty = self.parse_type()?;
        let end_span = ty.span();

        Ok(Decl::TypeAlias {
            name: name_tok,
            generic_params,
            ty,
            is_private,
            annotations: Vec::new(),
            span: if is_private {
                start_span.merge(end_span)
            } else {
                start_tok.span.merge(end_span)
            },
        })
    }
}
