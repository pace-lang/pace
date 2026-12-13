use crate::ty::Ty;
use pace_errors::{Diagnostic, ErrorCode};

use super::TypeChecker;

impl TypeChecker {
    pub fn check_block(
        &mut self,
        block: &pace_hir::Block,
        expected_ret_ty: Option<&Ty>,
    ) -> Result<(), String> {
        let outer_env = self.push_env_scope();
        let mut first_err: Option<String> = None;
        for stmt in &block.statements {
            if let Err(e) = self.check_stmt(stmt, expected_ret_ty)
                && first_err.is_none()
            {
                first_err = Some(e);
            }
        }
        self.pop_env_scope(outer_env);
        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    pub(super) fn check_block_value(
        &mut self,
        block: &pace_hir::Block,
        expected_ret_ty: Option<&Ty>,
        expected_val_ty: Option<Ty>,
    ) -> Result<Ty, String> {
        let outer_env = self.push_env_scope();
        if block.statements.is_empty() {
            self.pop_env_scope(outer_env);
            return Ok(Ty::Void);
        }
        let last_idx = block.statements.len() - 1;
        let mut first_err: Option<String> = None;
        for stmt in &block.statements[..last_idx] {
            if let Err(e) = self.check_stmt(stmt, expected_ret_ty)
                && first_err.is_none()
            {
                first_err = Some(e);
            }
        }
        let val_res = match &block.statements[last_idx] {
            pace_hir::Stmt::ExprStmt(expr, _) => {
                let prev = self.current_expected_ty.take();
                self.current_expected_ty = expected_val_ty;
                let res = self.check_expr(expr);
                self.current_expected_ty = prev;
                res
            }
            last_stmt => self.check_stmt(last_stmt, expected_ret_ty).map(|_| {
                if self.block_always_diverges(block) {
                    Ty::Never
                } else {
                    Ty::Void
                }
            }),
        };
        self.pop_env_scope(outer_env);
        if let Some(e) = first_err {
            return Err(e);
        }
        val_res
    }

    fn check_binding(
        &mut self,
        id: pace_hir::HirId,
        name: &str,
        explicit_ty: &Option<pace_ast::Type>,
        value: &Option<pace_hir::Expr>,
        is_mut: bool,
        span: pace_span::Span,
    ) -> Result<(), String> {
        let mut expected_ty = None;
        if let Some(explicit) = explicit_ty {
            expected_ty = Some(self.resolve_type(explicit).inspect_err(|e| {
                self.reporter.report(
                    Diagnostic::error(e.clone())
                        .with_span(explicit.span())
                        .with_code(ErrorCode::UndefinedType),
                );
            })?);
        }

        let mut ty = if let Some(val) = value {
            self.initialized_bindings.insert(id);
            let prev_expected = self.current_expected_ty.take();
            self.current_expected_ty = expected_ty.clone();
            let res = self.check_expr(val);
            self.current_expected_ty = prev_expected;
            let inferred = res?;
            if explicit_ty.is_none() && inferred != Ty::Void {
                self.inlay_hints
                    .push((span, format!(": {}", self.display_ty(&inferred))));
            }
            inferred
        } else {
            let expected = match expected_ty.clone() {
                Some(ty) => ty,
                None => {
                    self.reporter.report(
                        Diagnostic::error("Variable declaration must have a type or an initializer")
                            .with_span(span)
                            .with_code(ErrorCode::TypeMismatch),
                    );
                    return Err("Variable declaration must have a type or an initializer".to_string());
                }
            };
            if let Ty::Optional(_) = expected {
                self.initialized_bindings.insert(id); // Implicitly initialized to null
            }
            expected
        };

        if let Some(expected) = expected_ty {
            if !self.is_assignable(&expected, &ty) {
                let msg = format!(
                    "Type mismatch: expected {}, got {}",
                    self.display_ty(&expected),
                    self.display_ty(&ty)
                );
                let err_span = explicit_ty.as_ref().map(|t| t.span()).unwrap_or(span);
                self.report_type_mismatch(msg, err_span, &expected, &ty);
                return Err("Type mismatch".to_string());
            }
            ty = expected;
        }
        self.env_insert(id, ty.clone());
        self.local_types.insert(id, ty);
        self.mutability_env.insert(id, is_mut);
        let name_span = self.name_spans.get(&id).copied().unwrap_or(span);
        self.declared_bindings
            .push((id, name.to_string(), name_span));
        Ok(())
    }

    pub(super) fn check_stmt(
        &mut self,
        stmt: &pace_hir::Stmt,
        expected_ret_ty: Option<&Ty>,
    ) -> Result<(), String> {
        match stmt {
                pace_hir::Stmt::Let {
                    id,
                    name,
                    ty: explicit_ty,
                    value,
                    span,
                } => {
                    self.check_binding(*id, name, explicit_ty, value, false, *span)?;
                }
                pace_hir::Stmt::Var {
                    id,
                    name,
                    ty: explicit_ty,
                    value,
                    span,
                } => {
                    self.check_binding(*id, name, explicit_ty, value, true, *span)?;
                }
                pace_hir::Stmt::ExprStmt(expr, span) => {
                    let ty = self.check_expr(expr)?;
                    if matches!(ty, Ty::Result(_, _)) {
                        let msg = "Unused 'Result' value must be handled with '?', '!', '??', 'catch', 'match', or assigned to '_'";
                        self.reporter.report(
                            Diagnostic::error(msg).with_span(*span),
                        );
                        return Err(msg.to_string());
                    }
                }
                pace_hir::Stmt::Return(expr, span) => {
                    if self.in_defer_depth > 0 {
                        let msg = "Cannot 'return' inside a 'defer' block".to_string();
                        self.reporter.report(Diagnostic::error(msg.clone()).with_span(*span));
                        return Err(msg);
                    }
                    let expected = expected_ret_ty.cloned().or_else(|| self.current_return_ty.clone());
                    let ret_ty = if let Some(e) = expr {
                        let prev_expected = self.current_expected_ty.take();
                        if let Some(ref exp) = expected {
                            self.current_expected_ty = Some(exp.clone());
                        }
                        let res = self.check_expr(e);
                        self.current_expected_ty = prev_expected;
                        res?
                    } else {
                        Ty::Void
                    };
                    if let Some(ref expected) = expected {
                        let mut type_matches =
                            ret_ty == *expected || self.is_assignable(expected, &ret_ty);
                        if !type_matches {
                            if *expected == Ty::Optional(Box::new(ret_ty.clone())) {
                                type_matches = true;
                            } else if let (Ty::Optional(_), Ty::Optional(inner_val)) =
                                (expected, &ret_ty)
                                && **inner_val == Ty::Void
                            {
                                type_matches = true;
                            }
                        }
                        if !type_matches
                            && expected_ret_ty.is_none()
                            && self.is_inferring_return_ty
                            && let Some(unified) = self.unify_types(expected, &ret_ty)
                        {
                            self.current_return_ty = Some(unified);
                            type_matches = true;
                        }
                        if !type_matches {
                            let msg = format!(
                                "Type mismatch: function expects to return {}, but returned {}",
                                self.display_ty(expected),
                                self.display_ty(&ret_ty)
                            );
                            self.report_type_mismatch(msg, *span, expected, &ret_ty);
                        }
                    } else if self.current_return_ty.is_none() {
                        self.current_return_ty = Some(ret_ty);
                    }
                }
                pace_hir::Stmt::Break(span) => {
                    if self.in_defer_depth > 0 {
                        let msg = "Cannot 'break' inside a 'defer' block".to_string();
                        self.reporter.report(Diagnostic::error(msg.clone()).with_span(*span));
                        return Err(msg);
                    }
                    if self.loop_depth == 0 {
                        self.reporter.report(
                            Diagnostic::error("Cannot 'break' outside of a loop")
                                .with_span(*span),
                        );
                        return Err("Cannot 'break' outside of a loop".to_string());
                    }
                }
                pace_hir::Stmt::Continue(span) => {
                    if self.in_defer_depth > 0 {
                        let msg = "Cannot 'continue' inside a 'defer' block".to_string();
                        self.reporter.report(Diagnostic::error(msg.clone()).with_span(*span));
                        return Err(msg);
                    }
                    if self.loop_depth == 0 {
                        self.reporter.report(
                            Diagnostic::error("Cannot 'continue' outside of a loop")
                                .with_span(*span),
                        );
                        return Err("Cannot 'continue' outside of a loop".to_string());
                    }
                }
                pace_hir::Stmt::Defer(block, _) => {
                    self.in_defer_depth += 1;
                    let res = self.check_block(block, expected_ret_ty);
                    self.in_defer_depth -= 1;
                    res?;
                }
        }
        Ok(())
    }

    pub(super) fn block_always_diverges(&self, block: &pace_hir::Block) -> bool {
        for stmt in &block.statements {
            match stmt {
                pace_hir::Stmt::Return(..)
                | pace_hir::Stmt::Break(..)
                | pace_hir::Stmt::Continue(..) => return true,
                pace_hir::Stmt::ExprStmt(expr, _) if self.expr_always_diverges(expr) => {
                    return true;
                }
                _ => {}
            }
        }
        false
    }

    pub(super) fn expr_always_diverges(&self, expr: &pace_hir::Expr) -> bool {
        match expr {
            pace_hir::Expr::If {
                then_block,
                else_block,
                ..
            } => {
                self.block_always_diverges(then_block)
                    && else_block
                        .as_ref()
                        .is_some_and(|b| self.block_always_diverges(b))
            }
            pace_hir::Expr::BuiltinCall(name, _, _) => name == "panic" || name == "pace_process_exit",
            pace_hir::Expr::Match { arms, .. } => {
                !arms.is_empty()
                    && arms.iter().all(|arm| match &arm.body {
                        pace_hir::MatchBody::Expr(e) => self.expr_always_diverges(e),
                        pace_hir::MatchBody::Block(b) => self.block_always_diverges(b),
                    })
            }
            pace_hir::Expr::Catch { expr, body, .. } => {
                self.expr_always_diverges(expr)
                    || match body {
                        pace_hir::CatchBody::Expr(e) => self.expr_always_diverges(e),
                        pace_hir::CatchBody::Block(b) => self.block_always_diverges(b),
                    }
            }
            _ => false,
        }
    }

    pub fn check_exhaustive_return(&self, block: &pace_hir::Block) -> bool {
        for stmt in &block.statements {
            match stmt {
                pace_hir::Stmt::Return(..) => return true,
                pace_hir::Stmt::ExprStmt(expr, _) if self.expr_always_returns(expr) => {
                    return true;
                }
                _ => {}
            }
        }
        false
    }

    fn expr_always_returns(&self, expr: &pace_hir::Expr) -> bool {
        match expr {
            pace_hir::Expr::If {
                then_block,
                else_block,
                ..
            } => {
                self.check_exhaustive_return(then_block)
                    && else_block
                        .as_ref()
                        .is_some_and(|b| self.check_exhaustive_return(b))
            }
            pace_hir::Expr::Match { arms, .. } => {
                !arms.is_empty()
                    && arms.iter().all(|arm| match &arm.body {
                        pace_hir::MatchBody::Expr(e) => self.expr_always_returns(e),
                        pace_hir::MatchBody::Block(b) => self.check_exhaustive_return(b),
                    })
            }
            pace_hir::Expr::Catch { expr, .. } => self.expr_always_returns(expr),
            pace_hir::Expr::BuiltinCall(name, _, _) => {
                name == "panic" || name == "pace_process_exit"
            }
            _ => false,
        }
    }

}
