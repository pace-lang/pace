use super::LoweringContext;
use crate::hir::*;
use pace_ast as ast;

impl LoweringContext {
    pub(crate) fn lower_expr(&mut self, expr: ast::Expr) -> Result<Expr, String> {
        match expr {
            ast::Expr::IntLiteral(val, span) => Ok(Expr::IntLiteral(val, span)),
            ast::Expr::FloatLiteral(val, span) => Ok(Expr::FloatLiteral(val, span)),
            ast::Expr::StringLiteral(val, span) => Ok(Expr::StringLiteral(val, span)),
            ast::Expr::InterpolatedString(exprs, span) => {
                let mut lowered_exprs = Vec::new();
                for expr in exprs {
                    lowered_exprs.push(self.lower_expr(expr)?);
                }
                Ok(Expr::InterpolatedString(lowered_exprs, span))
            }
            ast::Expr::Ident(ident, generic_args) => {
                if ident.name == "true" {
                    return Ok(Expr::BoolLiteral(true, ident.span));
                }
                if ident.name == "false" {
                    return Ok(Expr::BoolLiteral(false, ident.span));
                }
                let id = if generic_args.is_some() {
                    self.generate_id()
                } else if let Some(id) = self.resolve_local(ident.name) {
                    id
                } else if matches!(ident.name.as_str(), "List" | "Map" | "Set") {
                    self.generate_id()
                } else {
                    let id = self.generate_id();
                    self.bind_local(ident.name, id);
                    id
                };
                let lowered_args = generic_args.map(|args| args.into_iter().collect());
                Ok(Expr::Ident(id, ident.name, lowered_args, ident.span))
            }
            ast::Expr::Binary {
                left,
                op,
                right,
                span,
            } => Ok(Expr::Binary {
                left: Box::new(self.lower_expr(*left)?),
                op,
                right: Box::new(self.lower_expr(*right)?),
                span,
            }),
            ast::Expr::Unary { op, expr, span } => Ok(Expr::Unary {
                op,
                expr: Box::new(self.lower_expr(*expr)?),
                span,
            }),
            ast::Expr::Null(span) => Ok(Expr::Null(span)),
            ast::Expr::MemberAccess {
                object,
                member,
                span,
            } => Ok(Expr::MemberAccess {
                object: Box::new(self.lower_expr(*object)?),
                member: member.name,
                span,
            }),
            ast::Expr::OptionalMemberAccess {
                object,
                member,
                span,
            } => Ok(Expr::OptionalMemberAccess {
                object: Box::new(self.lower_expr(*object)?),
                member: member.name,
                span,
            }),
            ast::Expr::Call { callee, args, span } => {
                if let ast::Expr::Ident(ident, _) = &*callee
                    && (ident.name == "print"
                        || ident.name == "println"
                        || ident.name == "sleep"
                        || ident.name == "assert"
                        || ident.name == "panic"
                        || ident.name == "ok"
                        || ident.name == "error"
                        || ident.name.as_str().starts_with("pace_"))
                {
                    let mut lowered_args = Vec::new();
                    for pace_ast::CallArg { expr: arg, .. } in args {
                        lowered_args.push(self.lower_expr(arg)?);
                    }
                    return Ok(Expr::BuiltinCall(ident.name, lowered_args, span));
                }

                let mut lowered_args = Vec::new();
                for pace_ast::CallArg { label, expr: arg } in args {
                    let lowered_label = label.map(|id| id.name);
                    lowered_args.push(crate::hir::HirCallArg {
                        label: lowered_label,
                        expr: self.lower_expr(arg)?,
                    });
                }
                Ok(Expr::Call {
                    callee: Box::new(self.lower_expr(*callee)?),
                    args: lowered_args,
                    span,
                })
            }
            ast::Expr::If {
                cond,
                then_block,
                else_block,
                span,
            } => {
                let lowered_cond = self.lower_expr(*cond)?;
                let lowered_then = self.lower_block(then_block)?;
                let lowered_else = match else_block {
                    Some(b) => Some(self.lower_block(b)?),
                    None => None,
                };
                Ok(Expr::If {
                    cond: Box::new(lowered_cond),
                    then_block: lowered_then,
                    else_block: lowered_else,
                    span,
                })
            }
            ast::Expr::While { cond, body, span } => {
                let lowered_cond = self.lower_expr(*cond)?;
                let lowered_body = self.lower_block(body)?;
                Ok(Expr::While {
                    cond: Box::new(lowered_cond),
                    body: lowered_body,
                    span,
                })
            }
            ast::Expr::Unsafe { block, span } => {
                let lowered_block = self.lower_block(block)?;
                Ok(Expr::Unsafe {
                    block: lowered_block,
                    span,
                })
            }
            ast::Expr::Assign {
                target,
                value,
                span,
            } => {
                let lowered_target = self.lower_expr(*target)?;
                let lowered_val = self.lower_expr(*value)?;
                Ok(Expr::Assign {
                    target: Box::new(lowered_target),
                    value: Box::new(lowered_val),
                    span,
                })
            }
            ast::Expr::CompoundAssign {
                target,
                op,
                value,
                span,
            } => {
                let lowered_target = self.lower_expr(*target)?;
                let lowered_val = self.lower_expr(*value)?;
                Ok(Expr::CompoundAssign {
                    target: Box::new(lowered_target),
                    op,
                    value: Box::new(lowered_val),
                    span,
                })
            }
            ast::Expr::Range { .. } => Err(
                "Range expressions ('..' and '..=') are only supported in 'for ... in start..end' loops"
                    .to_string(),
            ),
            ast::Expr::Match {
                subject,
                arms,
                span,
            } => {
                let lowered_subject = self.lower_expr(*subject)?;
                let mut lowered_arms = Vec::new();
                for arm in arms {
                    let outer_scope = self.push_scope();
                    let pattern = self.lower_pattern(arm.pattern);
                    let guard = match arm.guard {
                        Some(g) => Some(self.lower_expr(g)?),
                        None => None,
                    };
                    let body = match arm.body {
                        ast::MatchBody::Expr(e) => {
                            crate::hir::MatchBody::Expr(Box::new(self.lower_expr(*e)?))
                        }
                        ast::MatchBody::Block(b) => {
                            crate::hir::MatchBody::Block(self.lower_block(b)?)
                        }
                    };
                    self.pop_scope(outer_scope);

                    lowered_arms.push(crate::hir::MatchArm {
                        pattern,
                        guard,
                        body,
                        span: arm.span,
                    });
                }

                Ok(Expr::Match {
                    subject: Box::new(lowered_subject),
                    arms: lowered_arms,
                    span,
                })
            }
            ast::Expr::Closure { params, return_type, body, span } => {
                let mut lowered_params = Vec::new();
                let inner_scope = self.push_scope();

                self.closure_stack.push(crate::lowering::ClosureContext::default());

                for param in params {
                    let id = self.generate_id();
                    self.bind_local(param.name.name, id);
                    lowered_params.push(crate::hir::HirClosureParam {
                        id,
                        name: param.name.name,
                        ty: param.ty,
                        span: param.name.span,
                    });
                }

                let lowered_body = match body {
                    pace_ast::ClosureBody::Expr(e) => crate::hir::ClosureBody::Expr(Box::new(self.lower_expr(*e)?)),
                    pace_ast::ClosureBody::Block(b) => crate::hir::ClosureBody::Block(self.lower_block(b)?),
                };

                let ctx = self.closure_stack.pop().ok_or_else(|| {
                    "ICE: closure stack underflow during HIR lowering".to_string()
                })?;
                let captured_vars: Vec<HirId> = ctx.captures.into_iter().collect();

                self.pop_scope(inner_scope);
                Ok(Expr::Closure {
                    params: lowered_params,
                    return_type,
                    body: lowered_body,
                    captured_vars,
                    span,
                })
            }
            ast::Expr::Await(inner, span) => {
                let lowered_inner = self.lower_expr(*inner)?;
                Ok(Expr::Await(Box::new(lowered_inner), span))
            }
            ast::Expr::Try(inner, span) => {
                let lowered_inner = self.lower_expr(*inner)?;
                Ok(Expr::Try(Box::new(lowered_inner), span))
            }
            ast::Expr::ForceUnwrap(inner, span) => {
                let lowered_inner = self.lower_expr(*inner)?;
                Ok(Expr::ForceUnwrap(Box::new(lowered_inner), span))
            }
            ast::Expr::Is { expr, ty, span } => {
                let lowered = self.lower_expr(*expr)?;
                Ok(Expr::Is {
                    expr: Box::new(lowered),
                    ty,
                    span,
                })
            }
            ast::Expr::AsOpt { expr, ty, span } => {
                let lowered = self.lower_expr(*expr)?;
                Ok(Expr::AsOpt {
                    expr: Box::new(lowered),
                    ty,
                    span,
                })
            }
            ast::Expr::Catch {
                expr,
                err_binding,
                body,
                span,
            } => {
                let lowered_expr = self.lower_expr(*expr)?;
                let outer_scope = self.push_scope();
                let lowered_binding = err_binding.map(|ident| {
                    let id = self.generate_id();
                    self.bind_local(ident.name, id);
                    (id, ident.name, ident.span)
                });
                let lowered_body = match body {
                    ast::CatchBody::Expr(e) => {
                        crate::hir::CatchBody::Expr(Box::new(self.lower_expr(*e)?))
                    }
                    ast::CatchBody::Block(b) => {
                        crate::hir::CatchBody::Block(self.lower_block(b)?)
                    }
                };
                self.pop_scope(outer_scope);
                Ok(Expr::Catch {
                    expr: Box::new(lowered_expr),
                    err_binding: lowered_binding,
                    body: lowered_body,
                    span,
                })
            }
            ast::Expr::ListLiteral(elements, span) => {
                let mut lowered = Vec::new();
                for e in elements {
                    lowered.push(self.lower_expr(e)?);
                }
                Ok(Expr::ListLiteral(lowered, span))
            }
            ast::Expr::MapLiteral(entries, span) => {
                let mut lowered = Vec::new();
                for (k, v) in entries {
                    lowered.push((self.lower_expr(k)?, self.lower_expr(v)?));
                }
                Ok(Expr::MapLiteral(lowered, span))
            }
            ast::Expr::SetLiteral(elements, span) => {
                let mut lowered = Vec::new();
                for e in elements {
                    lowered.push(self.lower_expr(e)?);
                }
                Ok(Expr::SetLiteral(lowered, span))
            }
            ast::Expr::Tuple(elements, span) => {
                let mut lowered = Vec::new();
                for e in elements {
                    lowered.push(self.lower_expr(e)?);
                }
                Ok(Expr::Tuple(lowered, span))
            }
            ast::Expr::Index { target, index, span } => {
                let lowered_target = self.lower_expr(*target)?;
                let lowered_index = self.lower_expr(*index)?;
                Ok(Expr::Index {
                    target: Box::new(lowered_target),
                    index: Box::new(lowered_index),
                    span,
                })
            }
            ast::Expr::OptionalIndex { target, index, span } => {
                let lowered_target = self.lower_expr(*target)?;
                let lowered_index = self.lower_expr(*index)?;
                Ok(Expr::OptionalIndex {
                    target: Box::new(lowered_target),
                    index: Box::new(lowered_index),
                    span,
                })
            }
        }
    }

    fn lower_pattern(&mut self, pattern: ast::Pattern) -> crate::hir::Pattern {
        match pattern {
            ast::Pattern::Ident(ident) => {
                let id = self.generate_id();
                self.bind_local(ident.name, id);
                crate::hir::Pattern::Ident(id, ident.name, ident.span)
            }
            ast::Pattern::Variant {
                name,
                fields,
                span: p_span,
            } => {
                let mut lowered_fields = None;
                if let Some(f) = fields {
                    let mut lf = Vec::new();
                    for fname in f {
                        let id = self.generate_id();
                        self.bind_local(fname.name, id);
                        lf.push((id, fname.name, fname.span));
                    }
                    lowered_fields = Some(lf);
                }
                crate::hir::Pattern::Variant {
                    name: name.name,
                    fields: lowered_fields,
                    span: p_span,
                }
            }
            ast::Pattern::Tuple(pats, s) => {
                let lpats = pats.into_iter().map(|p| self.lower_pattern(p)).collect();
                crate::hir::Pattern::Tuple(lpats, s)
            }
            ast::Pattern::Range {
                start,
                end,
                inclusive,
                span,
            } => crate::hir::Pattern::Range {
                start,
                end,
                inclusive,
                span,
            },
            ast::Pattern::IntLiteral(v, s) => crate::hir::Pattern::IntLiteral(v, s),
            ast::Pattern::BoolLiteral(b, s) => crate::hir::Pattern::BoolLiteral(b, s),
            ast::Pattern::StringLiteral(v, s) => crate::hir::Pattern::StringLiteral(v, s),
            ast::Pattern::Null(s) => crate::hir::Pattern::Null(s),
            ast::Pattern::Or(pats, s) => {
                let lpats = pats.into_iter().map(|p| self.lower_pattern(p)).collect();
                crate::hir::Pattern::Or(lpats, s)
            }
            ast::Pattern::CatchAll(s) => crate::hir::Pattern::CatchAll(s),
        }
    }
}
