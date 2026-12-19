use pace_ast::{Block, Ident, Stmt};
use pace_errors::Diagnostic;
use pace_lexer::TokenKind;

use super::Parser;

impl<'a> Parser<'a> {
    pub(crate) fn parse_block(&mut self) -> Result<Block, Diagnostic> {
        let start_tok = self.expect(TokenKind::LBrace).map_err(|_| {
            let found = self
                .current
                .as_ref()
                .map(|t| t.kind.display_name())
                .unwrap_or("end of file");
            Diagnostic::error(format!("Expected '{{' (found {})", found))
                .with_span(self.current_span())
        })?;
        let mut statements = Vec::new();

        while !self.check(&TokenKind::RBrace) && self.current.is_some() {
            match self.parse_stmt() {
                Ok(stmt) => statements.push(stmt),
                Err(diag) => {
                    self.diagnostics.push(diag);
                    self.synchronize_in_block();
                }
            }
        }

        let end_tok = self.expect(TokenKind::RBrace)?;

        Ok(Block {
            statements,
            span: start_tok.span.merge(end_tok.span),
        })
    }

    pub(crate) fn parse_stmt(&mut self) -> Result<Stmt, Diagnostic> {
        if self.check(&TokenKind::Let) || self.check(&TokenKind::Var) {
            let is_mut = self.check(&TokenKind::Var);
            let start_tok = self.expect(if is_mut {
                TokenKind::Var
            } else {
                TokenKind::Let
            })?;
            if self.check(&TokenKind::LParen) {
                self.advance();
                let mut names = Vec::new();
                while !self.check(&TokenKind::RParen) && self.current.is_some() {
                    let n_tok = self.current.take().ok_or_else(|| {
                        Diagnostic::error("Expected identifier in tuple destructuring")
                            .with_span(self.current_span())
                    })?;
                    match n_tok.kind {
                        TokenKind::Ident(n) => names.push(Ident {
                            name: pace_span::intern(n),
                            span: n_tok.span,
                        }),
                        _ => {
                            return Err(Diagnostic::error(
                                "Expected identifier in tuple destructuring",
                            )
                            .with_span(n_tok.span));
                        }
                    }
                    self.advance();
                    if self.check(&TokenKind::Comma) {
                        self.advance();
                    } else {
                        break;
                    }
                }
                let _rparen = self.expect(TokenKind::RParen)?;
                if names.len() < 2 {
                    return Err(Diagnostic::error(
                        "Tuple destructuring requires at least two bindings",
                    )
                    .with_span(start_tok.span));
                }
                self.expect(TokenKind::Eq)?;
                let value = self.parse_expr()?;
                let span = start_tok.span.merge(value.span());
                if self.check(&TokenKind::Semi) {
                    self.advance();
                }
                return Ok(Stmt::TupleDestructure {
                    names,
                    is_mut,
                    value,
                    span,
                });
            }
            let name_tok = self.current.take().ok_or_else(|| {
                Diagnostic::error(if is_mut {
                    "Expected identifier after 'var'"
                } else {
                    "Expected identifier after 'let'"
                })
                .with_span(self.current_span())
            })?;
            let name = match name_tok.kind {
                TokenKind::Ident(n) => Ident {
                    name: pace_span::intern(n),
                    span: name_tok.span,
                },
                _ => {
                    return Err(Diagnostic::error(if is_mut {
                        "Expected identifier after 'var'"
                    } else {
                        "Expected identifier after 'let'"
                    })
                    .with_span(self.current_span()));
                }
            };
            self.advance();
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
                let s = expr.span();
                value = Some(expr);
                s
            } else {
                if ty.is_none() {
                    return Err(Diagnostic::error(
                        "Type annotation is required when an initializer is omitted",
                    )
                    .with_span(self.current_span()));
                }
                start_tok.span
            };

            if self.check(&TokenKind::Semi) {
                self.advance();
            }

            let span = start_tok.span.merge(span_end);
            Ok(if is_mut {
                Stmt::Var {
                    name,
                    ty,
                    value,
                    span,
                }
            } else {
                Stmt::Let {
                    name,
                    ty,
                    value,
                    span,
                }
            })
        } else if self.check(&TokenKind::Return) {
            let start_tok = self.expect(TokenKind::Return)?;

            let mut expr = None;
            let mut end_span = start_tok.span;

            if !self.check(&TokenKind::RBrace) {
                let e = self.parse_expr()?;
                end_span = end_span.merge(e.span());
                expr = Some(e);
            }

            Ok(Stmt::Return(expr, start_tok.span.merge(end_span)))
        } else if self.check(&TokenKind::Break) {
            let tok = self.expect(TokenKind::Break)?;
            Ok(Stmt::Break(tok.span))
        } else if self.check(&TokenKind::Continue) {
            let tok = self.expect(TokenKind::Continue)?;
            Ok(Stmt::Continue(tok.span))
        } else if self.check(&TokenKind::Defer) {
            let tok = self.expect(TokenKind::Defer)?;
            let block = self.parse_block()?;
            let span = tok.span.merge(block.span);
            Ok(Stmt::Defer(block, span))
        } else if self.check(&TokenKind::For) {
            let start_tok = self.expect(TokenKind::For)?;
            let var_tok = self.current.take().ok_or_else(|| {
                Diagnostic::error("Expected variable name after 'for'")
                    .with_span(self.current_span())
            })?;
            let var = match var_tok.kind {
                TokenKind::Ident(n) => Ident {
                    name: pace_span::intern(n),
                    span: var_tok.span,
                },
                _ => {
                    return Err(Diagnostic::error("Expected variable name after 'for'")
                        .with_span(self.current_span()));
                }
            };
            self.advance();
            self.expect(TokenKind::In)?;
            let iter = self.parse_expr()?;
            let body = self.parse_block()?;
            let span = start_tok.span.merge(body.span);
            Ok(Stmt::For {
                var,
                iter,
                body,
                span,
            })
        } else if self.check(&TokenKind::Catch) {
            let span = self.current_span();
            self.advance();
            Err(Diagnostic::error(
                "'catch' must follow an expression (e.g. 'expr catch err { ... }' or 'expr catch => fallback').",
            ).with_span(span))
        } else {
            let expr = self.parse_expr()?;
            let span = expr.span();
            Ok(Stmt::ExprStmt(expr, span))
        }
    }
}
