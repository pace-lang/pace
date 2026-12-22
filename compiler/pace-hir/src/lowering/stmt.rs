use crate::hir::*;
use pace_ast as ast;

use super::LoweringContext;

impl LoweringContext {
    fn lower_destructure_tuple(
        &mut self,
        targets: Vec<ast::DestructureTarget>,
        is_mut: bool,
        lowered_val: Expr,
        span: pace_span::Span,
        statements: &mut Vec<Stmt>,
    ) {
        let tmp_id = self.generate_id();
        let tmp_sym = pace_span::intern(&format!("__tuple_{}", tmp_id.0));
        self.bind_local(tmp_sym, tmp_id);
        statements.push(Stmt::Let {
            id: tmp_id,
            name: tmp_sym,
            ty: None,
            value: Some(lowered_val),
            span,
        });
        for (idx, target) in targets.into_iter().enumerate() {
            let tspan = target.span();
            let member_access = Expr::MemberAccess {
                object: Box::new(Expr::Ident(tmp_id, tmp_sym, None, tspan)),
                member: pace_span::intern(&format!("_{}", idx)),
                span: tspan,
            };
            match target {
                ast::DestructureTarget::Ident(ident) => {
                    if ident.name.as_str() == "_" {
                        continue;
                    }
                    let id = self.generate_id();
                    self.name_spans.insert(id, ident.span);
                    self.bind_local(ident.name, id);
                    if is_mut {
                        statements.push(Stmt::Var {
                            id,
                            name: ident.name,
                            ty: None,
                            value: Some(member_access),
                            span: ident.span,
                        });
                    } else {
                        statements.push(Stmt::Let {
                            id,
                            name: ident.name,
                            ty: None,
                            value: Some(member_access),
                            span: ident.span,
                        });
                    }
                }
                ast::DestructureTarget::Tuple(nested, nspan) => {
                    self.lower_destructure_tuple(nested, is_mut, member_access, nspan, statements);
                }
            }
        }
    }

    pub fn lower_block(&mut self, block: ast::Block) -> Result<Block, String> {
        let mut statements = Vec::new();
        let outer_scope = self.push_scope();
        for stmt in block.statements {
            match stmt {
                ast::Stmt::Let {
                    name,
                    ty,
                    value,
                    span,
                } => {
                    let id = self.generate_id();
                    self.name_spans.insert(id, name.span);
                    let lowered_val = match value {
                        Some(expr) => Some(self.lower_expr(expr)?),
                        None => None,
                    };
                    self.bind_local(name.name, id);
                    statements.push(Stmt::Let {
                        id,
                        name: name.name,
                        ty,
                        value: lowered_val,
                        span,
                    });
                }
                ast::Stmt::Var {
                    name,
                    ty,
                    value,
                    span,
                } => {
                    let id = self.generate_id();
                    self.name_spans.insert(id, name.span);
                    let lowered_val = match value {
                        Some(expr) => Some(self.lower_expr(expr)?),
                        None => None,
                    };
                    self.bind_local(name.name, id);
                    statements.push(Stmt::Var {
                        id,
                        name: name.name,
                        ty,
                        value: lowered_val,
                        span,
                    });
                }
                ast::Stmt::TupleDestructure {
                    targets,
                    is_mut,
                    value,
                    span,
                } => {
                    let lowered_val = self.lower_expr(value)?;
                    self.lower_destructure_tuple(
                        targets,
                        is_mut,
                        lowered_val,
                        span,
                        &mut statements,
                    );
                }
                ast::Stmt::ExprStmt(expr, span) => {
                    statements.push(Stmt::ExprStmt(self.lower_expr(expr)?, span));
                }
                ast::Stmt::Return(expr, span) => {
                    let lowered_expr = match expr {
                        Some(e) => Some(self.lower_expr(e)?),
                        None => None,
                    };
                    statements.push(Stmt::Return(lowered_expr, span));
                }
                ast::Stmt::Break(span) => {
                    statements.push(Stmt::Break(span));
                }
                ast::Stmt::Continue(span) => {
                    statements.push(Stmt::Continue(span));
                }
                ast::Stmt::Defer(block, span) => {
                    let lowered_block = self.lower_block(block)?;
                    statements.push(Stmt::Defer(lowered_block, span));
                }
                ast::Stmt::For {
                    var,
                    iter:
                        ast::Expr::Range {
                            start,
                            end,
                            inclusive,
                            span: range_span,
                        },
                    body,
                    span,
                } => {
                    let int_ty = Some(pace_ast::Type::Named(pace_ast::Ident {
                        name: pace_span::intern("int"),
                        span: range_span,
                    }));
                    let lowered_start = self.lower_expr(*start)?;
                    let lowered_end = self.lower_expr(*end)?;

                    let cur_id = self.generate_id();
                    let cur_sym = pace_span::intern(&format!("__range_cur_{}", cur_id.0));
                    self.bind_local(cur_sym, cur_id);
                    statements.push(Stmt::Var {
                        id: cur_id,
                        name: cur_sym,
                        ty: int_ty.clone(),
                        value: Some(lowered_start),
                        span,
                    });

                    let end_id = self.generate_id();
                    let end_sym = pace_span::intern(&format!("__range_end_{}", end_id.0));
                    self.bind_local(end_sym, end_id);
                    statements.push(Stmt::Let {
                        id: end_id,
                        name: end_sym,
                        ty: int_ty,
                        value: Some(lowered_end),
                        span,
                    });

                    let cond_op = if inclusive {
                        pace_ast::BinaryOp::LtEq
                    } else {
                        pace_ast::BinaryOp::Lt
                    };
                    let cond = Expr::Binary {
                        left: Box::new(Expr::Ident(cur_id, cur_sym, None, span)),
                        op: cond_op,
                        right: Box::new(Expr::Ident(end_id, end_sym, None, span)),
                        span,
                    };

                    let loop_outer_scope = self.push_scope();
                    let var_id = self.generate_id();
                    self.bind_local(var.name, var_id);
                    let mut loop_stmts = Vec::new();
                    loop_stmts.push(Stmt::Let {
                        id: var_id,
                        name: var.name,
                        ty: None,
                        value: Some(Expr::Ident(cur_id, cur_sym, None, var.span)),
                        span: var.span,
                    });
                    // Increment before user body so `continue` cannot skip advancing the cursor.
                    loop_stmts.push(Stmt::ExprStmt(
                        Expr::Assign {
                            target: Box::new(Expr::Ident(cur_id, cur_sym, None, span)),
                            value: Box::new(Expr::Binary {
                                left: Box::new(Expr::Ident(cur_id, cur_sym, None, span)),
                                op: pace_ast::BinaryOp::Add,
                                right: Box::new(Expr::IntLiteral("1".to_string(), span)),
                                span,
                            }),
                            span,
                        },
                        span,
                    ));
                    let lowered_body = self.lower_block(body)?;
                    loop_stmts.extend(lowered_body.statements);
                    self.pop_scope(loop_outer_scope);

                    statements.push(Stmt::ExprStmt(
                        Expr::While {
                            cond: Box::new(cond),
                            body: Block {
                                statements: loop_stmts,
                                span,
                            },
                            span,
                        },
                        span,
                    ));
                }
                ast::Stmt::For {
                    var,
                    iter,
                    body,
                    span,
                } => {
                    let lowered_iter = self.lower_expr(iter)?;
                    let iter_call = Expr::Call {
                        callee: Box::new(Expr::MemberAccess {
                            object: Box::new(lowered_iter),
                            member: pace_span::intern("__iter"),
                            span,
                        }),
                        args: vec![],
                        span,
                    };
                    let iter_id = self.generate_id();
                    let iter_sym = pace_span::intern(&format!("__iter_{}", iter_id.0));
                    self.bind_local(iter_sym, iter_id);
                    statements.push(Stmt::Let {
                        id: iter_id,
                        name: iter_sym,
                        ty: None,
                        value: Some(iter_call),
                        span,
                    });

                    let idx_id = self.generate_id();
                    let idx_sym = pace_span::intern(&format!("__idx_{}", idx_id.0));
                    self.bind_local(idx_sym, idx_id);
                    statements.push(Stmt::Var {
                        id: idx_id,
                        name: idx_sym,
                        ty: None,
                        value: Some(Expr::IntLiteral("0".to_string(), span)),
                        span,
                    });

                    let len_call = Expr::Call {
                        callee: Box::new(Expr::MemberAccess {
                            object: Box::new(Expr::Ident(iter_id, iter_sym, None, span)),
                            member: pace_span::intern("len"),
                            span,
                        }),
                        args: vec![],
                        span,
                    };
                    let cond = Expr::Binary {
                        left: Box::new(Expr::Ident(idx_id, idx_sym, None, span)),
                        op: pace_ast::BinaryOp::Lt,
                        right: Box::new(len_call),
                        span,
                    };

                    let elem_access = Expr::Index {
                        target: Box::new(Expr::Ident(iter_id, iter_sym, None, span)),
                        index: Box::new(Expr::Ident(idx_id, idx_sym, None, span)),
                        span: var.span,
                    };

                    let loop_outer_scope = self.push_scope();
                    let var_id = self.generate_id();
                    self.bind_local(var.name, var_id);
                    let mut loop_stmts = Vec::new();
                    loop_stmts.push(Stmt::Let {
                        id: var_id,
                        name: var.name,
                        ty: None,
                        value: Some(elem_access),
                        span: var.span,
                    });

                    let inc_expr = Expr::Assign {
                        target: Box::new(Expr::Ident(idx_id, idx_sym, None, span)),
                        value: Box::new(Expr::Binary {
                            left: Box::new(Expr::Ident(idx_id, idx_sym, None, span)),
                            op: pace_ast::BinaryOp::Add,
                            right: Box::new(Expr::IntLiteral("1".to_string(), span)),
                            span,
                        }),
                        span,
                    };
                    // Increment before the user body so `continue` cannot skip advancing `__idx`.
                    loop_stmts.push(Stmt::ExprStmt(inc_expr, span));

                    let lowered_body = self.lower_block(body)?;
                    loop_stmts.extend(lowered_body.statements);

                    self.pop_scope(loop_outer_scope);

                    let while_stmt = Expr::While {
                        cond: Box::new(cond),
                        body: Block {
                            statements: loop_stmts,
                            span,
                        },
                        span,
                    };
                    statements.push(Stmt::ExprStmt(while_stmt, span));
                }
            }
        }
        self.pop_scope(outer_scope);
        Ok(Block {
            statements,
            span: block.span,
        })
    }
}
