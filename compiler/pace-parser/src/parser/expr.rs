use pace_ast::{Expr, Ident, MatchArm, Pattern, Type};
use pace_errors::Diagnostic;
use pace_lexer::{Token, TokenKind};

use super::Parser;

impl<'a> Parser<'a> {
    pub(crate) fn parse_postfix_expr(&mut self) -> Result<Expr, Diagnostic> {
        self.parse_postfix_expr_inner(true)
    }

    fn parse_postfix_expr_inner(&mut self, allow_try_bang: bool) -> Result<Expr, Diagnostic> {
        let mut left = if self.check(&TokenKind::Await) {
            let start_tok = self.expect(TokenKind::Await)?;
            let inner = self.parse_postfix_expr_inner(false)?;
            let span = start_tok.span.merge(inner.span());
            Expr::Await(Box::new(inner), span)
        } else {
            self.parse_primary()?
        };

        loop {
            if self.check(&TokenKind::Dot) || self.check(&TokenKind::OptChain) {
                let is_opt = self.check(&TokenKind::OptChain);
                self.advance();
                let member_name = match &self.current {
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
                    Some(Token {
                        kind: TokenKind::Int(n),
                        span,
                    }) => {
                        let ident = Ident {
                            name: pace_span::intern(&format!("_{}", n)),
                            span: *span,
                        };
                        self.advance();
                        ident
                    }
                    _ => {
                        return Err(Diagnostic::error("Expected member name after '.' or '?.'")
                            .with_span(self.current_span()));
                    }
                };

                let span = left.span().merge(member_name.span);
                if is_opt {
                    left = Expr::OptionalMemberAccess {
                        span,
                        object: Box::new(left),
                        member: member_name,
                    };
                } else {
                    left = Expr::MemberAccess {
                        span,
                        object: Box::new(left),
                        member: member_name,
                    };
                }
            } else if self.check(&TokenKind::LParen) {
                self.advance();
                let mut args = Vec::new();
                if !self.check(&TokenKind::RParen) {
                    loop {
                        // Check for named argument: `ident:`
                        let mut label = None;

                        let mut parsed_expr = self.parse_expr()?;

                        if let Expr::Ident(ref ident, _) = parsed_expr
                            && self.check(&TokenKind::Colon)
                        {
                            self.advance(); // consume `:`
                            label = Some(*ident);
                            parsed_expr = self.parse_expr()?;
                        }
                        args.push(pace_ast::CallArg {
                            label,
                            expr: parsed_expr,
                        });
                        if self.check(&TokenKind::Comma) {
                            self.advance();
                            if self.check(&TokenKind::RParen) {
                                break;
                            }
                        } else {
                            break;
                        }
                    }
                }
                let rparen = self.expect(TokenKind::RParen)?;
                left = Expr::Call {
                    span: left.span().merge(rparen.span),
                    callee: Box::new(left),
                    args,
                };
            } else if allow_try_bang && self.check(&TokenKind::Question) {
                let q_tok = self.expect(TokenKind::Question)?;
                let span = left.span().merge(q_tok.span);
                left = Expr::Try(Box::new(left), span);
            } else if allow_try_bang && self.check(&TokenKind::Bang) {
                let b_tok = self.expect(TokenKind::Bang)?;
                let span = left.span().merge(b_tok.span);
                left = Expr::ForceUnwrap(Box::new(left), span);
            } else if self.check(&TokenKind::LBracket) || self.check(&TokenKind::OptIndex) {
                let is_opt = self.check(&TokenKind::OptIndex);
                self.advance();
                let index_expr = self.parse_expr()?;
                let rbracket = self.expect(TokenKind::RBracket)?;
                let span = left.span().merge(rbracket.span);
                if is_opt {
                    left = Expr::OptionalIndex {
                        target: Box::new(left),
                        index: Box::new(index_expr),
                        span,
                    };
                } else {
                    left = Expr::Index {
                        target: Box::new(left),
                        index: Box::new(index_expr),
                        span,
                    };
                }
            } else {
                break;
            }
        }
        Ok(left)
    }

    fn parse_unary_expr(&mut self) -> Result<Expr, Diagnostic> {
        if let Some((op, tok_span)) = self.current.as_ref().and_then(|t| match t.kind {
            TokenKind::Minus => Some((pace_ast::UnaryOp::Neg, t.span)),
            TokenKind::Bang => Some((pace_ast::UnaryOp::Not, t.span)),
            _ => None,
        }) {
            self.advance();
            let expr = self.parse_unary_expr()?;
            let span = tok_span.merge(expr.span());
            return Ok(Expr::Unary {
                op,
                expr: Box::new(expr),
                span,
            });
        }
        self.parse_postfix_expr()
    }

    fn peek_binary_op(&self) -> Option<(pace_ast::BinaryOp, u8)> {
        let op = if self.check(&TokenKind::OrOr) {
            (pace_ast::BinaryOp::Or, 1)
        } else if self.check(&TokenKind::AndAnd) {
            (pace_ast::BinaryOp::And, 2)
        } else if self.check(&TokenKind::NullCoalesce) {
            (pace_ast::BinaryOp::NullCoalesce, 3)
        } else if self.check(&TokenKind::Pipe) {
            (pace_ast::BinaryOp::BitOr, 4)
        } else if self.check(&TokenKind::Caret) {
            (pace_ast::BinaryOp::BitXor, 5)
        } else if self.check(&TokenKind::Amp) {
            (pace_ast::BinaryOp::BitAnd, 6)
        } else if self.check(&TokenKind::EqEq) {
            (pace_ast::BinaryOp::EqEq, 7)
        } else if self.check(&TokenKind::NotEq) {
            (pace_ast::BinaryOp::NotEq, 7)
        } else if self.check(&TokenKind::Gt) {
            (pace_ast::BinaryOp::Gt, 8)
        } else if self.check(&TokenKind::Lt) {
            (pace_ast::BinaryOp::Lt, 8)
        } else if self.check(&TokenKind::GtEq) {
            (pace_ast::BinaryOp::GtEq, 8)
        } else if self.check(&TokenKind::LtEq) {
            (pace_ast::BinaryOp::LtEq, 8)
        } else if self.check(&TokenKind::Shl) {
            (pace_ast::BinaryOp::Shl, 9)
        } else if self.check(&TokenKind::Shr) {
            (pace_ast::BinaryOp::Shr, 9)
        } else if self.check(&TokenKind::Plus) {
            (pace_ast::BinaryOp::Add, 10)
        } else if self.check(&TokenKind::Minus) {
            (pace_ast::BinaryOp::Sub, 10)
        } else if self.check(&TokenKind::Star) {
            (pace_ast::BinaryOp::Mul, 11)
        } else if self.check(&TokenKind::Slash) {
            (pace_ast::BinaryOp::Div, 11)
        } else if self.check(&TokenKind::Percent) {
            (pace_ast::BinaryOp::Mod, 11)
        } else {
            return None;
        };
        Some(op)
    }

    pub(crate) fn parse_expr(&mut self) -> Result<Expr, Diagnostic> {
        let left = self.parse_unary_expr()?;

        if self.check(&TokenKind::Eq) {
            self.advance();
            let right = self.parse_expr()?;
            let span = left.span().merge(right.span());
            return Ok(Expr::Assign {
                target: Box::new(left),
                value: Box::new(right),
                span,
            });
        }

        let compound_op = if self.check(&TokenKind::PlusEq) {
            Some(pace_ast::BinaryOp::Add)
        } else if self.check(&TokenKind::MinusEq) {
            Some(pace_ast::BinaryOp::Sub)
        } else if self.check(&TokenKind::StarEq) {
            Some(pace_ast::BinaryOp::Mul)
        } else if self.check(&TokenKind::SlashEq) {
            Some(pace_ast::BinaryOp::Div)
        } else if self.check(&TokenKind::PercentEq) {
            Some(pace_ast::BinaryOp::Mod)
        } else if self.check(&TokenKind::AmpEq) {
            Some(pace_ast::BinaryOp::BitAnd)
        } else if self.check(&TokenKind::PipeEq) {
            Some(pace_ast::BinaryOp::BitOr)
        } else if self.check(&TokenKind::CaretEq) {
            Some(pace_ast::BinaryOp::BitXor)
        } else if self.check(&TokenKind::ShlEq) {
            Some(pace_ast::BinaryOp::Shl)
        } else if self.check(&TokenKind::ShrEq) {
            Some(pace_ast::BinaryOp::Shr)
        } else {
            None
        };
        if let Some(op) = compound_op {
            self.advance();
            let right = self.parse_expr()?;
            let span = left.span().merge(right.span());
            return Ok(Expr::CompoundAssign {
                target: Box::new(left),
                op,
                value: Box::new(right),
                span,
            });
        }

        let expr = self.parse_binary_rhs(left, 1)?;
        if self.check(&TokenKind::DotDot) || self.check(&TokenKind::DotDotEq) {
            let inclusive = self.check(&TokenKind::DotDotEq);
            self.advance();
            let end_head = self.parse_unary_expr()?;
            let end = self.parse_binary_rhs(end_head, 1)?;
            let span = expr.span().merge(end.span());
            return Ok(Expr::Range {
                start: Box::new(expr),
                end: Box::new(end),
                inclusive,
                span,
            });
        }
        Ok(expr)
    }

    fn parse_binary_rhs(&mut self, mut left: Expr, min_prec: u8) -> Result<Expr, Diagnostic> {
        loop {
            if self.check(&TokenKind::Is) && 8 >= min_prec {
                self.advance();
                let ty = self.parse_type()?;
                let span = left.span().merge(ty.span());
                left = Expr::Is {
                    expr: Box::new(left),
                    ty,
                    span,
                };
                continue;
            }
            if self.check(&TokenKind::As) && 8 >= min_prec {
                self.advance();
                self.expect(TokenKind::Question)?;
                let ty = self.parse_type()?;
                let span = left.span().merge(ty.span());
                left = Expr::AsOpt {
                    expr: Box::new(left),
                    ty,
                    span,
                };
                continue;
            }
            if self.check(&TokenKind::Catch) && 3 >= min_prec {
                self.advance();
                let err_binding = if let Some(tok) = self.current.as_ref() {
                    if let TokenKind::Ident(n) = &tok.kind {
                        let ident = pace_ast::Ident {
                            name: pace_span::intern(n),
                            span: tok.span,
                        };
                        self.advance();
                        Some(ident)
                    } else {
                        None
                    }
                } else {
                    None
                };
                let (body, end_span) = if self.check(&TokenKind::FatArrow) {
                    self.advance();
                    let right_head = self.parse_unary_expr()?;
                    let fallback = self.parse_binary_rhs(right_head, 4)?;
                    let sp = fallback.span();
                    (pace_ast::CatchBody::Expr(Box::new(fallback)), sp)
                } else {
                    let block = self.parse_block()?;
                    let sp = block.span;
                    (pace_ast::CatchBody::Block(block), sp)
                };
                let span = left.span().merge(end_span);
                left = Expr::Catch {
                    expr: Box::new(left),
                    err_binding,
                    body,
                    span,
                };
                continue;
            }
            let Some((op, prec)) = self.peek_binary_op() else {
                break;
            };
            if prec < min_prec {
                break;
            }
            self.advance();
            let mut right = self.parse_unary_expr()?;
            while let Some(next_prec) = self.peek_rhs_prec() {
                if next_prec > prec {
                    right = self.parse_binary_rhs(right, prec + 1)?;
                } else {
                    break;
                }
            }
            left = Expr::Binary {
                span: left.span().merge(right.span()),
                left: Box::new(left),
                op,
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn peek_rhs_prec(&self) -> Option<u8> {
        if self.check(&TokenKind::Is) || self.check(&TokenKind::As) {
            Some(8)
        } else if self.check(&TokenKind::Catch) {
            Some(3)
        } else {
            self.peek_binary_op().map(|(_, p)| p)
        }
    }

    fn try_parse_generic_args_expr(&mut self) -> Option<Vec<Type>> {
        let saved_lexer = self.lexer.clone();
        let saved_current = self.current.clone();
        let saved_diag_len = self.diagnostics.len();
        match self.parse_generic_args() {
            Ok(Some(args))
                if self.current.as_ref().is_none_or(|t| {
                    matches!(
                        t.kind,
                        TokenKind::LParen
                            | TokenKind::Dot
                            | TokenKind::Comma
                            | TokenKind::RParen
                            | TokenKind::RBracket
                            | TokenKind::RBrace
                            | TokenKind::Colon
                            | TokenKind::Question
                            | TokenKind::FatArrow
                    )
                }) =>
            {
                Some(args)
            }
            _ => {
                self.lexer = saved_lexer;
                self.current = saved_current;
                self.diagnostics.truncate(saved_diag_len);
                None
            }
        }
    }

    fn try_parse_closure_expr(&mut self) -> Result<Option<Expr>, Diagnostic> {
        let saved_lexer = self.lexer.clone();
        let saved_current = self.current.clone();
        let saved_diag_len = self.diagnostics.len();

        // Must start with '('
        if !self.check(&TokenKind::LParen) {
            return Ok(None);
        }
        let start_span = self.current_span();
        self.advance(); // consume '('

        let mut params = Vec::new();
        let mut valid_params = true;

        if !self.check(&TokenKind::RParen) {
            loop {
                if let Some(Token {
                    kind: TokenKind::Ident(name),
                    span,
                }) = &self.current
                {
                    let ident = Ident {
                        name: pace_span::intern(name),
                        span: *span,
                    };
                    self.advance();

                    let ty = if self.check(&TokenKind::Colon) {
                        self.advance();
                        if let Ok(t) = self.parse_type() {
                            Some(t)
                        } else {
                            valid_params = false;
                            break;
                        }
                    } else {
                        None
                    };

                    params.push(pace_ast::ClosureParam { name: ident, ty });

                    if self.check(&TokenKind::Comma) {
                        self.advance();
                        if self.check(&TokenKind::RParen) {
                            break;
                        }
                    } else {
                        break;
                    }
                } else {
                    valid_params = false;
                    break;
                }
            }
        }

        if !valid_params || !self.check(&TokenKind::RParen) {
            self.lexer = saved_lexer;
            self.current = saved_current;
            self.diagnostics.truncate(saved_diag_len);
            return Ok(None);
        }
        self.advance(); // consume ')'

        let return_type = if self.check(&TokenKind::Arrow) {
            self.advance();
            if let Ok(t) = self.parse_type() {
                Some(t)
            } else {
                self.lexer = saved_lexer;
                self.current = saved_current;
                self.diagnostics.truncate(saved_diag_len);
                return Ok(None);
            }
        } else {
            None
        };

        if !self.check(&TokenKind::FatArrow) {
            self.lexer = saved_lexer;
            self.current = saved_current;
            self.diagnostics.truncate(saved_diag_len);
            return Ok(None);
        }
        self.advance(); // consume '=>'

        let body = if self.check(&TokenKind::LBrace) {
            pace_ast::ClosureBody::Block(self.parse_block()?)
        } else {
            pace_ast::ClosureBody::Expr(Box::new(self.parse_expr()?))
        };

        let body_span = match &body {
            pace_ast::ClosureBody::Expr(e) => e.span(),
            pace_ast::ClosureBody::Block(b) => b.span,
        };
        let span = start_span.merge(body_span);
        Ok(Some(Expr::Closure {
            params,
            return_type,
            body,
            span,
        }))
    }

    pub(crate) fn parse_primary(&mut self) -> Result<Expr, Diagnostic> {
        if let Some(closure) = self.try_parse_closure_expr()? {
            return Ok(closure);
        }

        if self.check(&TokenKind::If) {
            return self.parse_if_expr();
        }
        if self.check(&TokenKind::While) {
            let start_tok = self.expect(TokenKind::While)?;
            let cond = self.parse_expr()?;
            let body = self.parse_block()?;
            return Ok(Expr::While {
                cond: Box::new(cond),
                span: start_tok.span.merge(body.span),
                body,
            });
        }
        if self.check(&TokenKind::Match) {
            return self.parse_match_expr();
        }
        if self.check(&TokenKind::Unsafe) {
            let start_tok = self.expect(TokenKind::Unsafe)?;
            let block = self.parse_block()?;
            return Ok(Expr::Unsafe {
                span: start_tok.span.merge(block.span),
                block,
            });
        }

        if self.check(&TokenKind::LBracket) {
            let start_tok = self.expect(TokenKind::LBracket)?;
            let mut elements = Vec::new();
            if !self.check(&TokenKind::RBracket) {
                loop {
                    elements.push(self.parse_expr()?);
                    if self.check(&TokenKind::Comma) {
                        self.advance();
                        if self.check(&TokenKind::RBracket) {
                            break;
                        }
                    } else {
                        break;
                    }
                }
            }
            let rbracket = self.expect(TokenKind::RBracket)?;
            return Ok(Expr::ListLiteral(
                elements,
                start_tok.span.merge(rbracket.span),
            ));
        }

        if self.check(&TokenKind::LBrace) {
            let start_tok = self.expect(TokenKind::LBrace)?;
            if self.check(&TokenKind::RBrace) {
                let rbrace = self.expect(TokenKind::RBrace)?;
                return Ok(Expr::MapLiteral(
                    Vec::new(),
                    start_tok.span.merge(rbrace.span),
                ));
            }

            let first = self.parse_expr()?;
            if self.check(&TokenKind::Colon) {
                self.advance();
                let val = self.parse_expr()?;
                let mut entries = vec![(first, val)];
                while self.check(&TokenKind::Comma) {
                    self.advance();
                    if self.check(&TokenKind::RBrace) {
                        break;
                    }
                    let k = self.parse_expr()?;
                    self.expect(TokenKind::Colon)?;
                    let v = self.parse_expr()?;
                    entries.push((k, v));
                }
                let rbrace = self.expect(TokenKind::RBrace)?;
                return Ok(Expr::MapLiteral(entries, start_tok.span.merge(rbrace.span)));
            } else {
                let mut set_elems = vec![first];
                while self.check(&TokenKind::Comma) {
                    self.advance();
                    if self.check(&TokenKind::RBrace) {
                        break;
                    }
                    set_elems.push(self.parse_expr()?);
                }
                let rbrace = self.expect(TokenKind::RBrace)?;
                return Ok(Expr::SetLiteral(
                    set_elems,
                    start_tok.span.merge(rbrace.span),
                ));
            }
        }

        let tok = self.current.take().ok_or_else(|| {
            Diagnostic::error("Expected expression, found EOF").with_span(self.current_span())
        })?;
        self.advance();

        match tok.kind {
            TokenKind::Int(val) => Ok(Expr::IntLiteral(val.to_string(), tok.span)),
            TokenKind::Float(val) => Ok(Expr::FloatLiteral(val.to_string(), tok.span)),
            TokenKind::RawString(val) => {
                let escaped = raw_string_to_escaped_literal(val);
                if escaped.contains('$') {
                    Ok(Expr::InterpolatedString(
                        vec![Expr::StringLiteral(escaped, tok.span)],
                        tok.span,
                    ))
                } else {
                    Ok(Expr::StringLiteral(escaped, tok.span))
                }
            }
            TokenKind::MultiLineString(val) => {
                let inner = multiline_string_to_escaped_inner(val);
                let wrapped = format!("\"{}\"", inner);
                self.parse_string_literal_or_interpolated(&wrapped, tok.span)
            }
            TokenKind::String(val) => self.parse_string_literal_or_interpolated(val, tok.span),
            TokenKind::Ident(name) => {
                let ident = Ident {
                    name: pace_span::intern(name),
                    span: tok.span,
                };
                let generic_args = self.try_parse_generic_args_expr();
                Ok(Expr::Ident(ident, generic_args))
            }
            TokenKind::Null => Ok(Expr::Null(tok.span)),
            TokenKind::LParen => {
                let first = self.parse_expr()?;
                if self.check(&TokenKind::Comma) {
                    let mut elems = vec![first];
                    while self.check(&TokenKind::Comma) {
                        self.advance();
                        if self.check(&TokenKind::RParen) {
                            break;
                        }
                        elems.push(self.parse_expr()?);
                    }
                    let rparen = self.expect(TokenKind::RParen)?;
                    Ok(Expr::Tuple(elems, tok.span.merge(rparen.span)))
                } else {
                    let _rparen = self.expect(TokenKind::RParen)?;
                    Ok(first)
                }
            }
            _ => Err(Diagnostic::error(format!(
                "Unexpected {} in expression",
                tok.kind.display_name()
            ))
            .with_span(tok.span)),
        }
    }

    fn parse_pattern_int_literal(&mut self) -> Result<(String, pace_span::Span), Diagnostic> {
        let neg = if self.check(&TokenKind::Minus) {
            let sp = self.current_span();
            self.advance();
            Some(sp)
        } else {
            None
        };
        if let Some(Token {
            kind: TokenKind::Int(val),
            span,
        }) = &self.current
        {
            let v = if neg.is_some() {
                format!("-{}", val)
            } else {
                val.to_string()
            };
            let sp = neg.map_or(*span, |m| m.merge(*span));
            self.advance();
            return Ok((v, sp));
        }
        Err(Diagnostic::error("Expected integer literal in pattern").with_span(self.current_span()))
    }

    pub(crate) fn parse_destructure_tuple(
        &mut self,
    ) -> Result<(Vec<pace_ast::DestructureTarget>, pace_span::Span), Diagnostic> {
        let lparen = self.expect(TokenKind::LParen)?;
        let mut targets = Vec::new();
        while !self.check(&TokenKind::RParen) && self.current.is_some() {
            if self.check(&TokenKind::LParen) {
                let (nested, nspan) = self.parse_destructure_tuple()?;
                targets.push(pace_ast::DestructureTarget::Tuple(nested, nspan));
            } else {
                let n_tok = self.current.take().ok_or_else(|| {
                    Diagnostic::error("Expected identifier in tuple destructuring")
                        .with_span(self.current_span())
                })?;
                match n_tok.kind {
                    TokenKind::Ident(n) => {
                        targets.push(pace_ast::DestructureTarget::Ident(Ident {
                            name: pace_span::intern(n),
                            span: n_tok.span,
                        }));
                    }
                    _ => {
                        return Err(Diagnostic::error(
                            "Expected identifier or nested tuple in tuple destructuring",
                        )
                        .with_span(n_tok.span));
                    }
                }
                self.advance();
            }
            if self.check(&TokenKind::Comma) {
                self.advance();
            } else {
                break;
            }
        }
        let rparen = self.expect(TokenKind::RParen)?;
        if targets.len() < 2 {
            return Err(
                Diagnostic::error("Tuple destructuring requires at least two bindings")
                    .with_span(lparen.span.merge(rparen.span)),
            );
        }
        Ok((targets, lparen.span.merge(rparen.span)))
    }

    fn parse_pattern_atom(&mut self) -> Result<Pattern, Diagnostic> {
        if self.check(&TokenKind::Null) {
            let sp = self.current_span();
            self.advance();
            return Ok(Pattern::Null(sp));
        }
        if self.check(&TokenKind::LParen) {
            let lparen = self.expect(TokenKind::LParen)?;
            let mut elems = Vec::new();
            while !self.check(&TokenKind::RParen) && self.current.is_some() {
                elems.push(self.parse_pattern()?);
                if self.check(&TokenKind::Comma) {
                    self.advance();
                } else {
                    break;
                }
            }
            let rparen = self.expect(TokenKind::RParen)?;
            if elems.len() == 1 {
                let Some(single) = elems.pop() else {
                    return Err(
                        Diagnostic::error("ICE: expected single parenthesized pattern")
                            .with_span(rparen.span),
                    );
                };
                return Ok(single);
            }
            if elems.len() < 2 {
                return Err(Diagnostic::error("Empty tuple pattern is not supported")
                    .with_span(lparen.span.merge(rparen.span)));
            }
            return Ok(Pattern::Tuple(elems, lparen.span.merge(rparen.span)));
        }
        if self.check(&TokenKind::Minus)
            || matches!(
                self.current.as_ref().map(|t| &t.kind),
                Some(TokenKind::Int(_))
            )
        {
            let (start, start_sp) = self.parse_pattern_int_literal()?;
            if self.check(&TokenKind::DotDot) || self.check(&TokenKind::DotDotEq) {
                let inclusive = self.check(&TokenKind::DotDotEq);
                self.advance();
                let (end, end_sp) = self.parse_pattern_int_literal()?;
                return Ok(Pattern::Range {
                    start,
                    end,
                    inclusive,
                    span: start_sp.merge(end_sp),
                });
            }
            return Ok(Pattern::IntLiteral(start, start_sp));
        }
        if let Some(Token { kind, span }) = &self.current {
            match kind {
                TokenKind::RawString(val) => {
                    let v = raw_string_to_escaped_literal(val);
                    let sp = *span;
                    self.advance();
                    return Ok(Pattern::StringLiteral(v, sp));
                }
                TokenKind::String(val) => {
                    let v = val.to_string();
                    let sp = *span;
                    self.advance();
                    return Ok(Pattern::StringLiteral(v, sp));
                }
                TokenKind::Ident(name) => {
                    if *name == "_" {
                        let s = *span;
                        self.advance();
                        return Ok(Pattern::CatchAll(s));
                    }
                    if *name == "true" {
                        let s = *span;
                        self.advance();
                        return Ok(Pattern::BoolLiteral(true, s));
                    }
                    if *name == "false" {
                        let s = *span;
                        self.advance();
                        return Ok(Pattern::BoolLiteral(false, s));
                    }
                    let ident = Ident {
                        name: pace_span::intern(name),
                        span: *span,
                    };
                    self.advance();
                    if self.check(&TokenKind::LParen) {
                        self.advance();
                        let mut fields = Vec::new();
                        while !self.check(&TokenKind::RParen) && self.current.is_some() {
                            if let Some(Token {
                                kind: TokenKind::Ident(n),
                                span: fspan,
                            }) = &self.current
                            {
                                fields.push(Ident {
                                    name: pace_span::intern(n),
                                    span: *fspan,
                                });
                                self.advance();
                                if self.check(&TokenKind::Comma) {
                                    self.advance();
                                }
                            } else {
                                return Err(Diagnostic::error(
                                    "Expected identifier in match pattern",
                                )
                                .with_span(self.current_span()));
                            }
                        }
                        let end_rparen = self.expect(TokenKind::RParen)?;
                        return Ok(Pattern::Variant {
                            name: ident,
                            fields: Some(fields),
                            span: ident.span.merge(end_rparen.span),
                        });
                    }
                    return Ok(Pattern::Ident(ident));
                }
                _ => {}
            }
        }
        Err(Diagnostic::error("Expected pattern").with_span(self.current_span()))
    }

    fn parse_pattern(&mut self) -> Result<Pattern, Diagnostic> {
        let first = self.parse_pattern_atom()?;
        if !self.check(&TokenKind::Pipe) {
            return Ok(first);
        }
        let first_span = first.span();
        let mut pats = vec![first];
        while self.check(&TokenKind::Pipe) {
            self.advance();
            pats.push(self.parse_pattern_atom()?);
        }
        let span = pats
            .last()
            .map_or(first_span, |last| first_span.merge(last.span()));
        Ok(Pattern::Or(pats, span))
    }

    pub(crate) fn parse_match_expr(&mut self) -> Result<Expr, Diagnostic> {
        let start_tok = self.expect(TokenKind::Match)?;
        let subject = self.parse_expr()?;
        self.expect(TokenKind::LBrace)?;

        let mut arms = Vec::new();
        while !self.check(&TokenKind::RBrace) && self.current.is_some() {
            match self.parse_match_arm() {
                Ok(arm) => arms.push(arm),
                Err(diag) => {
                    self.diagnostics.push(diag);
                    self.synchronize_in_block();
                    if self.check(&TokenKind::Comma) {
                        self.advance();
                    }
                }
            }
        }

        let end_tok = self.expect(TokenKind::RBrace)?;
        Ok(Expr::Match {
            subject: Box::new(subject),
            arms,
            span: start_tok.span.merge(end_tok.span),
        })
    }

    fn parse_match_arm(&mut self) -> Result<MatchArm, Diagnostic> {
        let pattern = self.parse_pattern()?;
        let guard = if self.check(&TokenKind::If) {
            self.advance();
            Some(self.parse_expr()?)
        } else {
            None
        };

        self.expect(TokenKind::FatArrow)?;
        let (body, end_span) = if self.check(&TokenKind::LBrace) {
            let block = self.parse_block()?;
            let sp = block.span;
            (pace_ast::MatchBody::Block(block), sp)
        } else {
            let expr = self.parse_expr()?;
            let sp = expr.span();
            (pace_ast::MatchBody::Expr(Box::new(expr)), sp)
        };

        if self.check(&TokenKind::Comma) {
            self.advance();
        }

        let p_span = pattern.span();
        Ok(MatchArm {
            pattern,
            guard,
            body,
            span: p_span.merge(end_span),
        })
    }

    fn parse_if_expr(&mut self) -> Result<Expr, Diagnostic> {
        let start_tok = self.expect(TokenKind::If)?;
        let cond = self.parse_expr()?;
        let then_block = self.parse_block()?;
        let mut else_block = None;
        let mut end_span = then_block.span;
        if self.check(&TokenKind::Else) {
            self.advance();
            let b = if self.check(&TokenKind::If) {
                let nested_if = self.parse_if_expr()?;
                let span = nested_if.span();
                pace_ast::Block {
                    statements: vec![pace_ast::Stmt::ExprStmt(nested_if, span)],
                    span,
                }
            } else {
                self.parse_block()?
            };
            end_span = b.span;
            else_block = Some(b);
        }
        Ok(Expr::If {
            cond: Box::new(cond),
            then_block,
            else_block,
            span: start_tok.span.merge(end_span),
        })
    }

    fn parse_string_literal_or_interpolated(
        &mut self,
        val: &str,
        span: pace_span::Span,
    ) -> Result<Expr, Diagnostic> {
        let inner = &val[1..val.len() - 1];
        if !inner.contains('$') {
            return Ok(Expr::StringLiteral(val.to_string(), span));
        }

        let mut exprs = Vec::new();
        let mut chars = inner.char_indices().peekable();
        let mut current_str = String::new();
        let mut seg_start: Option<u32> = None;

        while let Some((idx, c)) = chars.next() {
            if c == '\\' {
                if seg_start.is_none() {
                    seg_start = Some(span.start + 1 + idx as u32);
                }
                if let Some(&(_, '$')) = chars.peek() {
                    chars.next();
                    current_str.push('$');
                } else {
                    current_str.push('\\');
                    if let Some((_, next_c)) = chars.next() {
                        current_str.push(next_c);
                    }
                }
                continue;
            }
            if c == '$' {
                if !current_str.is_empty() {
                    let end_idx = span.start + 1 + idx as u32;
                    let start_idx = seg_start.unwrap_or(end_idx);
                    exprs.push(Expr::StringLiteral(
                        format!("\"{}\"", current_str),
                        pace_span::Span::new(span.file_id, start_idx, end_idx),
                    ));
                    current_str.clear();
                    seg_start = None;
                }

                if let Some(&(_, '{')) = chars.peek() {
                    chars.next(); // consume '{'
                    let mut expr_str = String::new();
                    let mut brace_count = 1;
                    let mut in_nested_str = false;
                    let mut escaped = false;
                    for (_, inner_c) in chars.by_ref() {
                        if in_nested_str {
                            if escaped {
                                escaped = false;
                            } else if inner_c == '\\' {
                                escaped = true;
                            } else if inner_c == '"' {
                                in_nested_str = false;
                            }
                            expr_str.push(inner_c);
                            continue;
                        }
                        if inner_c == '"' {
                            in_nested_str = true;
                        } else if inner_c == '{' {
                            brace_count += 1;
                        } else if inner_c == '}' {
                            brace_count -= 1;
                            if brace_count == 0 {
                                break;
                            }
                        }
                        expr_str.push(inner_c);
                    }

                    let brace_pos = span.start as usize + 1 + idx + 1;
                    let interp_span = pace_span::Span::new(
                        span.file_id,
                        span.start + 1 + idx as u32,
                        (brace_pos + 1 + expr_str.len()).min(span.end as usize) as u32,
                    );
                    if brace_count != 0 {
                        self.diagnostics.push(
                            Diagnostic::error("Unterminated string interpolation '${...}'")
                                .with_span(interp_span),
                        );
                        continue;
                    }
                    let sub_lexer = pace_lexer::Lexer::with_offset(
                        &expr_str,
                        self.lexer.file_id,
                        brace_pos + 1, // Skip '{'
                    );
                    let mut sub_parser = crate::Parser::new(sub_lexer);
                    let (decls, diags, _) = sub_parser.parse_program();
                    let had_diags = !diags.is_empty();
                    self.diagnostics.extend(diags);
                    if decls.len() == 1
                        && let pace_ast::Decl::Expr(e, _) = &decls[0]
                    {
                        exprs.push(e.clone());
                    } else if !had_diags {
                        let msg = if decls.is_empty() {
                            "Empty string interpolation '${}'"
                        } else {
                            "Expected expression inside string interpolation '${...}'"
                        };
                        self.diagnostics
                            .push(Diagnostic::error(msg).with_span(interp_span));
                    }
                } else {
                    // Parse $var
                    let mut var_str = String::new();
                    while let Some(&(_, inner_c)) = chars.peek() {
                        if inner_c.is_alphanumeric() || inner_c == '_' {
                            var_str.push(inner_c);
                            chars.next();
                        } else {
                            break;
                        }
                    }
                    if !var_str.is_empty() {
                        let start_pos = span.start + 1 + idx as u32 + 1;
                        let end_pos = start_pos + var_str.len() as u32;
                        exprs.push(Expr::Ident(
                            Ident {
                                name: pace_span::intern(&var_str),
                                span: pace_span::Span::new(span.file_id, start_pos, end_pos),
                            },
                            None,
                        ));
                    } else {
                        if seg_start.is_none() {
                            seg_start = Some(span.start + 1 + idx as u32);
                        }
                        current_str.push('$');
                    }
                }
            } else {
                if seg_start.is_none() {
                    seg_start = Some(span.start + 1 + idx as u32);
                }
                current_str.push(c);
            }
        }

        if !current_str.is_empty() {
            let end_idx = span.end - 1;
            let start_idx = seg_start.unwrap_or(end_idx);
            exprs.push(Expr::StringLiteral(
                format!("\"{}\"", current_str),
                pace_span::Span::new(span.file_id, start_idx, end_idx),
            ));
        }

        Ok(Expr::InterpolatedString(exprs, span))
    }
}

fn raw_string_to_escaped_literal(val: &str) -> String {
    let inner = &val[2..val.len() - 1];
    let mut out = String::with_capacity(inner.len() + 2);
    out.push('"');
    for ch in inner.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

fn multiline_string_to_escaped_inner(val: &str) -> String {
    let mut inner = &val[3..val.len() - 3];
    if let Some(rest) = inner.strip_prefix("\r\n") {
        inner = rest;
    } else if let Some(rest) = inner.strip_prefix('\n') {
        inner = rest;
    }
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => {
                out.push('\\');
                if let Some(next_ch) = chars.next() {
                    out.push(next_ch);
                }
            }
            '"' => out.push_str("\\\""),
            '\r' => {
                if chars.peek() != Some(&'\n') {
                    out.push_str("\\r");
                }
            }
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            _ => out.push(ch),
        }
    }
    out
}
