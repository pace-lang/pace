use pace_ast::{Decl, Ident, Type};
use pace_errors::Diagnostic;
use pace_lexer::{Lexer, Token, TokenKind};
use pace_span::Span;

mod decl;
mod expr;
mod stmt;

pub struct Parser<'a> {
    pub(crate) lexer: Lexer<'a>,
    pub(crate) current: Option<Token<'a>>,
    pub diagnostics: Vec<Diagnostic>,
    pub comments: Vec<(Span, String)>,
}

impl<'a> Parser<'a> {
    pub fn new(lexer: Lexer<'a>) -> Self {
        let mut parser = Self {
            lexer,
            current: None,
            diagnostics: Vec::new(),
            comments: Vec::new(),
        };
        parser.advance();
        parser
    }

    pub(crate) fn current_span(&self) -> Span {
        self.current.as_ref().map(|t| t.span).unwrap_or(Span::DUMMY)
    }

    pub(crate) fn advance(&mut self) {
        loop {
            match self.lexer.next() {
                Some(Ok(tok)) => {
                    if let TokenKind::Comment(text) | TokenKind::DocComment(text) = tok.kind {
                        self.comments.push((tok.span, text.to_string()));
                        continue;
                    }
                    self.current = Some(tok);
                    break;
                }
                Some(Err(err)) => {
                    self.diagnostics
                        .push(Diagnostic::error("Unrecognized token").with_span(err.span));
                    continue;
                }
                None => {
                    self.current = None;
                    break;
                }
            }
        }
    }

    pub(crate) fn check(&self, kind: &TokenKind) -> bool {
        self.current.as_ref().is_some_and(|t| &t.kind == kind)
    }

    pub(crate) fn expect(&mut self, kind: TokenKind<'a>) -> Result<Token<'a>, Diagnostic> {
        if let Some(tok) = self.current.clone().filter(|t| t.kind == kind) {
            self.advance();
            Ok(tok)
        } else {
            Err(
                Diagnostic::error(format!("Expected {}", kind.display_name()))
                    .with_span(self.current_span()),
            )
        }
    }

    pub fn parse_program(&mut self) -> (Vec<Decl>, Vec<Diagnostic>, Vec<(Span, String)>) {
        let mut declarations = Vec::new();
        while self.current.is_some() {
            match self.parse_decl() {
                Ok(decl) => declarations.push(decl),
                Err(diag) => {
                    self.diagnostics.push(diag);
                    self.synchronize();
                }
            }
        }
        (
            declarations,
            self.diagnostics.clone(),
            self.comments.clone(),
        )
    }

    fn synchronize(&mut self) {
        self.advance();
        while self.current.is_some() {
            if let Some(tok) = &self.current {
                match tok.kind {
                    TokenKind::Import
                    | TokenKind::Class
                    | TokenKind::Struct
                    | TokenKind::Enum
                    | TokenKind::Trait
                    | TokenKind::Fn
                    | TokenKind::Let
                    | TokenKind::Const
                    | TokenKind::Var
                    | TokenKind::Actor
                    | TokenKind::Async
                    | TokenKind::Private => return,
                    _ => {}
                }
            }
            self.advance();
        }
    }

    pub(crate) fn synchronize_in_block(&mut self) {
        self.advance();
        while let Some(tok) = &self.current {
            match tok.kind {
                TokenKind::RBrace
                | TokenKind::Let
                | TokenKind::Var
                | TokenKind::Return
                | TokenKind::If
                | TokenKind::While
                | TokenKind::For
                | TokenKind::Break
                | TokenKind::Continue
                | TokenKind::Match
                | TokenKind::Fn
                | TokenKind::Struct
                | TokenKind::Class
                | TokenKind::Enum
                | TokenKind::Trait
                | TokenKind::Actor => return,
                _ => self.advance(),
            }
        }
    }

    pub(crate) fn synchronize_in_type_body(&mut self) {
        self.advance();
        while let Some(tok) = &self.current {
            match tok.kind {
                TokenKind::RBrace
                | TokenKind::Fn
                | TokenKind::Async
                | TokenKind::Static
                | TokenKind::Let
                | TokenKind::Var
                | TokenKind::Const
                | TokenKind::Private
                | TokenKind::At => return,
                TokenKind::Ident("init") => return,
                _ => self.advance(),
            }
        }
    }

    pub(crate) fn parse_type(&mut self) -> Result<Type, Diagnostic> {
        if self.check(&TokenKind::LBracket) {
            let lbracket = self.expect(TokenKind::LBracket)?;
            let elem_ty = self.parse_type()?;
            self.expect(TokenKind::Semi)?;
            let len = match &self.current {
                Some(Token {
                    kind: TokenKind::Int(s),
                    span,
                }) => {
                    let parsed = s.replace('_', "").parse::<usize>().map_err(|_| {
                        Diagnostic::error("Array length must be a valid non-negative integer")
                            .with_span(*span)
                    })?;
                    if parsed == 0 {
                        return Err(Diagnostic::error("Array length must be greater than 0")
                            .with_span(*span));
                    }
                    self.advance();
                    parsed
                }
                Some(tok) => {
                    return Err(Diagnostic::error(
                        "Expected constant integer literal for array length",
                    )
                    .with_span(tok.span));
                }
                None => {
                    return Err(Diagnostic::error(
                        "Expected constant integer literal for array length",
                    )
                    .with_span(lbracket.span));
                }
            };
            let rbracket = self.expect(TokenKind::RBracket)?;
            let mut ty = Type::Array(Box::new(elem_ty), len, lbracket.span.merge(rbracket.span));
            if let Some(q_tok) = self
                .current
                .as_ref()
                .filter(|t| t.kind == TokenKind::Question)
            {
                let q_span = ty.span().merge(q_tok.span);
                self.advance();
                ty = Type::Optional(Box::new(ty), q_span);
            }
            return Ok(ty);
        }

        if self.check(&TokenKind::LParen) {
            let lparen = self.expect(TokenKind::LParen)?;
            let mut params = Vec::new();
            while !self.check(&TokenKind::RParen) && self.current.is_some() {
                params.push(self.parse_type()?);
                if self.check(&TokenKind::Comma) {
                    self.advance();
                } else {
                    break;
                }
            }
            let rparen = self.expect(TokenKind::RParen)?;
            let mut ty = if self.check(&TokenKind::Arrow) {
                self.advance();
                let ret = self.parse_type()?;
                let span = lparen.span.merge(ret.span());
                Type::Closure(params, Box::new(ret), span)
            } else if params.len() == 1 {
                let Some(single) = params.pop() else {
                    return Err(
                        Diagnostic::error("ICE: expected single parenthesized type")
                            .with_span(rparen.span),
                    );
                };
                single
            } else if params.len() >= 2 {
                let span = lparen.span.merge(rparen.span);
                Type::Tuple(params, span)
            } else {
                return Err(
                    Diagnostic::error("Expected '->' after closure parameter types")
                        .with_span(rparen.span),
                );
            };
            if let Some(q_tok) = self
                .current
                .as_ref()
                .filter(|t| t.kind == TokenKind::Question)
            {
                let q_span = ty.span().merge(q_tok.span);
                self.advance();
                ty = Type::Optional(Box::new(ty), q_span);
            }
            return Ok(ty);
        }

        let dyn_span = if self.check(&TokenKind::Dyn) {
            let tok = self.expect(TokenKind::Dyn)?;
            Some(tok.span)
        } else {
            None
        };

        let (ident_name, ident_span) = match &self.current {
            Some(Token {
                kind: TokenKind::Ident(name),
                span,
            }) => (pace_span::intern(name), *span),
            _ => return Err(Diagnostic::error("Expected type name").with_span(self.current_span())),
        };

        self.advance();
        let (ident_name, ident_span) = if self.check(&TokenKind::Dot) {
            self.advance();
            let (member_name, member_span) = match &self.current {
                Some(Token {
                    kind: TokenKind::Ident(name),
                    span,
                }) => (name.to_string(), *span),
                _ => {
                    return Err(Diagnostic::error("Expected type name after '.'")
                        .with_span(self.current_span()));
                }
            };
            self.advance();
            (
                pace_span::intern(&format!("{}.{}", ident_name, member_name)),
                ident_span.merge(member_span),
            )
        } else {
            (ident_name, ident_span)
        };
        let ident = Ident {
            name: ident_name,
            span: ident_span,
        };

        let base_type = if self.check(&TokenKind::Lt) {
            let mut args = Vec::new();
            self.advance();
            let mut end_span = ident_span;
            while !self.check(&TokenKind::Gt)
                && !self.check(&TokenKind::Shr)
                && self.current.is_some()
            {
                args.push(self.parse_type()?);
                if self.check(&TokenKind::Comma) {
                    self.advance();
                }
            }
            if let Some(Token {
                kind: TokenKind::Shr,
                span,
            }) = self.current.clone()
            {
                end_span = pace_span::Span::new(span.file_id, span.start, span.start + 1);
                self.current = Some(Token {
                    kind: TokenKind::Gt,
                    span: pace_span::Span::new(span.file_id, span.start + 1, span.end),
                });
            } else {
                if let Some(tok) = &self.current {
                    end_span = tok.span;
                }
                self.expect(TokenKind::Gt)?;
            }
            Type::Generic(
                Box::new(Type::Named(ident)),
                args,
                ident_span.merge(end_span),
            )
        } else {
            Type::Named(ident)
        };

        let mut base_type = if let Some(ds) = dyn_span {
            let span = ds.merge(base_type.span());
            Type::DynTrait(Box::new(base_type), span)
        } else {
            base_type
        };

        if let Some(q_tok) = self
            .current
            .as_ref()
            .filter(|t| t.kind == TokenKind::Question)
        {
            let span = base_type.span().merge(q_tok.span);
            self.advance();
            base_type = Type::Optional(Box::new(base_type), span);
        }

        Ok(base_type)
    }
}
