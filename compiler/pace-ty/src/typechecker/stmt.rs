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
        for stmt in &block.statements {
            self.check_stmt(stmt, expected_ret_ty)?;
        }
        self.pop_env_scope(outer_env);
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
                    let mut expected_ty = None;
                    if let Some(explicit) = explicit_ty {
                        expected_ty = Some(self.resolve_type(explicit).map_err(|e| {
                            self.reporter.report(
                                Diagnostic::error(e.clone())
                                    .with_span(explicit.span())
                                    .with_code(ErrorCode::UndefinedType),
                            );
                            e
                        })?);
                    }

                    let mut ty = if let Some(val) = value {
                        self.initialized_bindings.insert(*id);
                        let prev_expected = self.current_expected_ty.take();
                        self.current_expected_ty = expected_ty.clone();
                        let res = self.check_expr(val);
                        self.current_expected_ty = prev_expected;
                        let inferred = res?;
                        if explicit_ty.is_none() && inferred != Ty::Void {
                            self.inlay_hints.push((*span, format!(": {}", self.display_ty(&inferred))));
                        }
                        inferred
                    } else {
                        // Uninitialized variable
                        let expected = match expected_ty.clone() {
                            Some(ty) => ty,
                            None => {
                                self.reporter.report(
                                    pace_errors::Diagnostic::error("Variable declaration must have a type or an initializer")
                                        .with_span(*span)
                                        .with_code(pace_errors::ErrorCode::TypeMismatch),
                                );
                                return Err("Variable declaration must have a type or an initializer".to_string());
                            }
                        };
                        if let Ty::Optional(_) = expected {
                            self.initialized_bindings.insert(*id); // Implicitly initialized to null
                        }
                        expected
                    };

                    if let Some(expected) = expected_ty {
                        if !self.is_assignable(&expected, &ty) {
                            self.reporter.report(
                                pace_errors::Diagnostic::error(format!(
                                    "Type mismatch: expected {}, got {}",
                                    self.display_ty(&expected),
                                    self.display_ty(&ty)
                                ))
                                .with_span(explicit_ty.as_ref().map(|t| t.span()).unwrap_or(*span))
                                .with_code(pace_errors::ErrorCode::TypeMismatch),
                            );
                            return Err("Type mismatch".to_string());
                        }
                        ty = expected;
                    }
                    self.env_insert(*id, ty.clone());
                    self.local_types.insert(*id, ty.clone());
                    self.mutability_env.insert(*id, false); // Let is immutable
                    let name_span = self.name_spans.get(id).copied().unwrap_or(*span);
                    self.declared_bindings
                        .push((*id, name.to_string(), name_span));
                }
                pace_hir::Stmt::Var {
                    id,
                    name,
                    ty: explicit_ty,
                    value,
                    span,
                } => {
                    let mut ty = if let Some(val) = value {
                        self.initialized_bindings.insert(*id);
                        let expected_val_ty = explicit_ty
                            .as_ref()
                            .and_then(|t| self.resolve_type(t).ok());
                        let prev_expected = self.current_expected_ty.take();
                        self.current_expected_ty = expected_val_ty;
                        let res = self.check_expr(val);
                        self.current_expected_ty = prev_expected;
                        let inferred = res?;
                        if explicit_ty.is_none() && inferred != Ty::Void {
                            self.inlay_hints.push((*span, format!(": {}", self.display_ty(&inferred))));
                        }
                        inferred
                    } else {
                        // Uninitialized variable
                        let explicit = match explicit_ty.as_ref() {
                            Some(t) => t,
                            None => {
                                self.reporter.report(
                                    pace_errors::Diagnostic::error("Function parameter must have a type")
                                        .with_span(*span)
                                        .with_code(pace_errors::ErrorCode::TypeMismatch),
                                );
                                return Err("Function parameter must have a type".to_string());
                            }
                        };
                        let expected = self.resolve_type(explicit)?;
                        if let Ty::Optional(_) = expected {
                            self.initialized_bindings.insert(*id); // Implicitly initialized to null
                        }
                        expected
                    };

                    if let Some(explicit) = explicit_ty {
                        let expected = self.resolve_type(explicit)?;
                        let mut type_matches = ty == expected;
                        if !type_matches {
                            if expected == Ty::Optional(Box::new(ty.clone())) {
                                type_matches = true;
                            } else if let (Ty::Optional(_), Ty::Optional(inner_val)) =
                                (&expected, &ty)
                                && **inner_val == Ty::Void
                            {
                                type_matches = true;
                            }
                        }

                        if !type_matches {
                            self.reporter.report(
                                pace_errors::Diagnostic::error(format!(
                                    "Type mismatch: expected {}, got {}",
                                    self.display_ty(&expected),
                                    self.display_ty(&ty)
                                ))
                                .with_span(explicit.span())
                                .with_code(pace_errors::ErrorCode::TypeMismatch),
                            );
                            return Err("Type mismatch".to_string());
                        }
                        ty = expected; // Promote to Optional
                    }
                    self.env_insert(*id, ty.clone());
                    self.local_types.insert(*id, ty.clone());
                    self.mutability_env.insert(*id, true); // Var is mutable
                    let name_span = self.name_spans.get(id).copied().unwrap_or(*span);
                    self.declared_bindings
                        .push((*id, name.to_string(), name_span));
                }
                pace_hir::Stmt::ExprStmt(expr, span) => {
                    let ty = self.check_expr(expr)?;
                    if matches!(ty, Ty::Result(_, _)) {
                        self.reporter.report(
                            Diagnostic::warning(
                                "Unused 'Result' value must be handled with '?', '!', '??', 'catch', 'match', or assigned to '_'",
                            )
                            .with_span(*span),
                        );
                    }
                }
                pace_hir::Stmt::Return(expr, span) => {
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
                            self.reporter.report(
                                Diagnostic::error(format!(
                                    "Type mismatch: function expects to return {}, but returned {}",
                                    self.display_ty(expected),
                                    self.display_ty(&ret_ty)
                                ))
                                .with_span(*span)
                                .with_code(ErrorCode::TypeMismatch),
                            );
                        }
                    } else if self.current_return_ty.is_none() {
                        self.current_return_ty = Some(ret_ty);
                    }
                }
                pace_hir::Stmt::Break(span) => {
                    if self.loop_depth == 0 {
                        self.reporter.report(
                            Diagnostic::error("Cannot 'break' outside of a loop")
                                .with_span(*span),
                        );
                        return Err("Cannot 'break' outside of a loop".to_string());
                    }
                }
                pace_hir::Stmt::Continue(span) => {
                    if self.loop_depth == 0 {
                        self.reporter.report(
                            Diagnostic::error("Cannot 'continue' outside of a loop")
                                .with_span(*span),
                        );
                        return Err("Cannot 'continue' outside of a loop".to_string());
                    }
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
            pace_hir::Expr::Catch { expr, body: _, .. } => self.expr_always_returns(expr),
            pace_hir::Expr::BuiltinCall(name, _, _) => {
                name == "panic" || name == "pace_process_exit"
            }
            _ => false,
        }
    }

}
