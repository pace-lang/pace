use pace_hir::Expr;
use std::collections::{HashMap, HashSet};

use crate::ty::Ty;
use pace_errors::{Diagnostic, ErrorCode};

use super::super::TypeChecker;

struct MatchCoverage {
    has_catch_all: bool,
    covered_variants: HashSet<pace_span::Symbol>,
    covered_ok: bool,
    covered_err: bool,
    covered_null: bool,
    covered_some: bool,
    covered_true: bool,
    covered_false: bool,
}

impl MatchCoverage {
    fn new() -> Self {
        Self {
            has_catch_all: false,
            covered_variants: HashSet::new(),
            covered_ok: false,
            covered_err: false,
            covered_null: false,
            covered_some: false,
            covered_true: false,
            covered_false: false,
        }
    }
}

impl TypeChecker {
    pub(super) fn check_member_target_mutability(
        &mut self,
        object: &Expr,
        member: &str,
        span: pace_span::Span,
    ) {
        let mut root = object;
        while let Expr::MemberAccess { object: inner, .. } = root {
            root = inner;
        }
        if let Expr::Ident(id, _, _, _) = root
            && let Some(&is_mut) = self.mutability_env.get(id)
            && !is_mut
            && matches!(self.env.get(id), Some(Ty::Struct(_)))
        {
            self.reporter.report(
                Diagnostic::error(format!(
                    "Cannot mutate field '{}' of immutable variable",
                    member
                ))
                .with_span(span)
                .with_code(ErrorCode::ImmutableAssignment)
                .with_hint("Declare this variable with 'var' instead of 'let' to make it mutable"),
            );
        }
    }

    pub(super) fn check_compound_assign_expr(
        &mut self,
        target: &Expr,
        op: pace_ast::BinaryOp,
        value: &Expr,
        span: pace_span::Span,
    ) -> Result<Ty, String> {
        let target_ty = self.check_expr(target)?;
        if let Expr::Ident(id, _, _, _) = target
            && let Some(&is_mut) = self.mutability_env.get(id)
            && !is_mut
        {
            self.reporter.report(
                Diagnostic::error("Cannot reassign immutable variable")
                    .with_span(span)
                    .with_code(ErrorCode::ImmutableAssignment)
                    .with_hint(
                        "Declare this variable with 'var' instead of 'let' to make it mutable",
                    ),
            );
        } else if let Expr::MemberAccess { object, member, .. } = target {
            self.check_member_target_mutability(object, member, span);
        }

        let prev_exp = self.current_expected_ty.take();
        self.current_expected_ty = Some(target_ty.clone());
        let val_res = self.check_expr(value);
        self.current_expected_ty = prev_exp;
        let val_ty = val_res?;

        let valid = match op {
            pace_ast::BinaryOp::Add
            | pace_ast::BinaryOp::Sub
            | pace_ast::BinaryOp::Mul
            | pace_ast::BinaryOp::Div
            | pace_ast::BinaryOp::Mod => {
                (target_ty == Ty::Int && val_ty == Ty::Int)
                    || (target_ty == Ty::Float && val_ty == Ty::Float)
            }
            pace_ast::BinaryOp::BitAnd
            | pace_ast::BinaryOp::BitOr
            | pace_ast::BinaryOp::BitXor
            | pace_ast::BinaryOp::Shl
            | pace_ast::BinaryOp::Shr => target_ty == Ty::Int && val_ty == Ty::Int,
            _ => false,
        };
        if !valid {
            let msg = format!(
                "Invalid compound assignment for types {} and {}",
                self.display_ty(&target_ty),
                self.display_ty(&val_ty)
            );
            self.reporter
                .report(Diagnostic::error(msg.clone()).with_span(span));
            return Err(msg);
        }
        Ok(target_ty)
    }

    pub(super) fn check_match_expr(
        &mut self,
        subject: &Expr,
        arms: &[pace_hir::MatchArm],
        span: pace_span::Span,
    ) -> Result<Ty, String> {
        let prev_exp = self.current_expected_ty.take();
        let subject_ty = self.check_expr(subject)?;
        self.current_expected_ty = prev_exp;

        let expected_is_any = matches!(&self.current_expected_ty, Some(Ty::Any));
        let mut ret_ty: Option<Ty> = None;
        let mut cov = MatchCoverage::new();

        let enum_variants = if let Ty::Enum(enum_id) = subject_ty {
            self.enum_defs.get(&enum_id).cloned()
        } else {
            None
        };

        for arm in arms {
            let mut arm_env = HashMap::new();
            let has_guard = arm.guard.is_some();
            self.check_match_pattern(
                &arm.pattern,
                &subject_ty,
                &enum_variants,
                has_guard,
                &mut arm_env,
                &mut cov,
            )?;

            let outer_env = self.push_env_scope();
            for (k, v) in arm_env {
                self.env_insert(k, v);
            }

            if let Some(guard) = &arm.guard {
                let guard_ty = self.check_expr(guard)?;
                if guard_ty != Ty::Bool {
                    let msg = format!(
                        "Match guard must be bool, found {}",
                        self.display_ty(&guard_ty)
                    );
                    self.reporter
                        .report(Diagnostic::error(msg.clone()).with_span(guard.span()));
                    self.pop_env_scope(outer_env);
                    return Err(msg);
                }
            }

            let arm_ty = self.check_match_body(&arm.body)?;
            self.pop_env_scope(outer_env);

            if let Some(expected) = &ret_ty {
                if *expected != arm_ty {
                    if let Some(unified) = self.unify_types(expected, &arm_ty) {
                        ret_ty = Some(unified);
                    } else if expected_is_any {
                        ret_ty = Some(Ty::Any);
                    } else {
                        self.reporter.report(
                            Diagnostic::error(format!(
                                "Match arms have incompatible types: {} and {}",
                                self.display_ty(expected),
                                self.display_ty(&arm_ty)
                            ))
                            .with_span(arm.span)
                            .with_code(ErrorCode::TypeMismatch),
                        );
                    }
                }
            } else {
                ret_ty = Some(arm_ty);
            }
        }

        if !cov.has_catch_all {
            match &subject_ty {
                Ty::Enum(_) => {
                    if let Some(variants) = &enum_variants {
                        let missing: Vec<String> = variants
                            .iter()
                            .filter(|v| !cov.covered_variants.contains(&v.name))
                            .map(|v| v.name.to_string())
                            .collect();
                        if !missing.is_empty() {
                            let msg = format!(
                                "Non-exhaustive match: missing variant '{}'",
                                missing.join("', '")
                            );
                            self.reporter.report(
                                Diagnostic::error(&msg).with_span(span).with_hint(
                                    "Handle all enum variants or add a '_ =>' catch-all arm",
                                ),
                            );
                            return Err(msg);
                        }
                    }
                }
                Ty::Result(_, _) => {
                    if !(cov.covered_ok && cov.covered_err) {
                        let msg = "Non-exhaustive match on Result: handle both 'ok(...)' and 'error(...)' or add '_ =>'".to_string();
                        self.reporter
                            .report(Diagnostic::error(&msg).with_span(span));
                        return Err(msg);
                    }
                }
                Ty::Optional(_) => {
                    if !(cov.covered_null && cov.covered_some) {
                        let msg = "Non-exhaustive match on optional: handle both 'null' and value or add '_ =>'".to_string();
                        self.reporter
                            .report(Diagnostic::error(&msg).with_span(span));
                        return Err(msg);
                    }
                }
                Ty::Bool => {
                    if !(cov.covered_true && cov.covered_false) {
                        let msg = "Non-exhaustive match on bool: handle both 'true' and 'false' or add '_ =>'".to_string();
                        self.reporter
                            .report(Diagnostic::error(&msg).with_span(span));
                        return Err(msg);
                    }
                }
                Ty::Int | Ty::String => {
                    let msg = format!(
                        "Non-exhaustive match on {}: add a '_ =>' catch-all arm",
                        self.display_ty(&subject_ty)
                    );
                    self.reporter
                        .report(Diagnostic::error(&msg).with_span(span));
                    return Err(msg);
                }
                _ => {}
            }
        }

        Ok(ret_ty.unwrap_or(Ty::Void))
    }

    fn check_match_pattern(
        &mut self,
        pattern: &pace_hir::Pattern,
        subject_ty: &Ty,
        enum_variants: &Option<Vec<pace_hir::EnumVariant>>,
        has_guard: bool,
        arm_env: &mut HashMap<pace_hir::HirId, Ty>,
        cov: &mut MatchCoverage,
    ) -> Result<(), String> {
        match pattern {
            pace_hir::Pattern::CatchAll(_) => {
                if !has_guard {
                    cov.has_catch_all = true;
                }
            }
            pace_hir::Pattern::Or(pats, _) => {
                for p in pats {
                    self.check_match_pattern(
                        p,
                        subject_ty,
                        enum_variants,
                        has_guard,
                        arm_env,
                        cov,
                    )?;
                }
            }
            pace_hir::Pattern::Null(pspan) => {
                if !matches!(subject_ty, Ty::Optional(_)) {
                    let msg = format!(
                        "'null' pattern requires an optional type, found {}",
                        self.display_ty(subject_ty)
                    );
                    self.reporter
                        .report(Diagnostic::error(msg.clone()).with_span(*pspan));
                    return Err(msg);
                }
                if !has_guard {
                    cov.covered_null = true;
                }
            }
            pace_hir::Pattern::BoolLiteral(b, pspan) => {
                if *subject_ty != Ty::Bool {
                    let msg = format!(
                        "Boolean pattern requires bool subject, found {}",
                        self.display_ty(subject_ty)
                    );
                    self.reporter
                        .report(Diagnostic::error(msg.clone()).with_span(*pspan));
                    return Err(msg);
                }
                if !has_guard {
                    if *b {
                        cov.covered_true = true;
                    } else {
                        cov.covered_false = true;
                    }
                }
            }
            pace_hir::Pattern::Tuple(pats, pspan) => {
                let field_tys: Vec<Ty> = if let Ty::Struct(sid) = subject_ty
                    && let Some(fields) = self.struct_defs.get(sid)
                {
                    fields.iter().map(|f| f.ty.clone()).collect()
                } else {
                    let msg = format!(
                        "Tuple pattern requires a tuple subject, found {}",
                        self.display_ty(subject_ty)
                    );
                    self.reporter
                        .report(Diagnostic::error(msg.clone()).with_span(*pspan));
                    return Err(msg);
                };
                if field_tys.len() != pats.len() {
                    let msg = format!(
                        "Tuple pattern has {} elements, expected {}",
                        pats.len(),
                        field_tys.len()
                    );
                    self.reporter
                        .report(Diagnostic::error(msg.clone()).with_span(*pspan));
                    return Err(msg);
                }
                let mut all_irrefutable = true;
                for (p, fty) in pats.iter().zip(field_tys.iter()) {
                    let mut sub_cov = MatchCoverage::new();
                    self.check_match_pattern(p, fty, &None, has_guard, arm_env, &mut sub_cov)?;
                    if !sub_cov.has_catch_all {
                        all_irrefutable = false;
                    }
                }
                if all_irrefutable && !has_guard {
                    cov.has_catch_all = true;
                }
            }
            pace_hir::Pattern::Range { span: pspan, .. } => {
                if *subject_ty != Ty::Int
                    && !matches!(subject_ty, Ty::Optional(inner) if matches!(&**inner, Ty::Int))
                {
                    let msg = format!(
                        "Range pattern requires int subject, found {}",
                        self.display_ty(subject_ty)
                    );
                    self.reporter
                        .report(Diagnostic::error(msg.clone()).with_span(*pspan));
                    return Err(msg);
                }
            }
            pace_hir::Pattern::IntLiteral(_, pspan) => {
                if *subject_ty != Ty::Int
                    && !matches!(subject_ty, Ty::Optional(inner) if matches!(&**inner, Ty::Int))
                {
                    let msg = format!(
                        "Integer pattern requires int subject, found {}",
                        self.display_ty(subject_ty)
                    );
                    self.reporter
                        .report(Diagnostic::error(msg.clone()).with_span(*pspan));
                    return Err(msg);
                }
            }
            pace_hir::Pattern::StringLiteral(_, pspan) => {
                if *subject_ty != Ty::String {
                    let msg = format!(
                        "String pattern requires string subject, found {}",
                        self.display_ty(subject_ty)
                    );
                    self.reporter
                        .report(Diagnostic::error(msg.clone()).with_span(*pspan));
                    return Err(msg);
                }
            }
            pace_hir::Pattern::Variant { name, fields, span } => {
                if let Ty::Result(ok_ty, err_ty) = subject_ty {
                    if name.as_str() == "ok" {
                        if let Some(fs) = fields
                            && fs.len() == 1
                        {
                            arm_env.insert(fs[0].0, (**ok_ty).clone());
                            self.local_types.insert(fs[0].0, (**ok_ty).clone());
                            self.initialized_bindings.insert(fs[0].0);
                        }
                        if !has_guard {
                            cov.covered_ok = true;
                        }
                    } else if name.as_str() == "error" {
                        if let Some(fs) = fields
                            && fs.len() == 1
                        {
                            arm_env.insert(fs[0].0, (**err_ty).clone());
                            self.local_types.insert(fs[0].0, (**err_ty).clone());
                            self.initialized_bindings.insert(fs[0].0);
                        }
                        if !has_guard {
                            cov.covered_err = true;
                        }
                    } else {
                        let msg = format!(
                            "Unknown Result pattern '{}', expected 'ok' or 'error'",
                            name
                        );
                        self.reporter
                            .report(Diagnostic::error(msg.clone()).with_span(*span));
                        return Err(msg);
                    }
                } else {
                    if !has_guard {
                        cov.covered_variants.insert(*name);
                    }
                    if let Some(variants) = enum_variants
                        && let Some(v) = variants.iter().find(|v| v.name == *name)
                        && let Some(vfields) = &v.fields
                        && let Some(pfields) = fields
                        && vfields.len() == pfields.len()
                    {
                        for (i, (pf_id, _, _)) in pfields.iter().enumerate() {
                            let fty = self.resolve_type(&vfields[i].1)?;
                            arm_env.insert(*pf_id, fty.clone());
                            self.local_types.insert(*pf_id, fty);
                        }
                    }
                }
            }
            pace_hir::Pattern::Ident(id, name, _) => {
                if let Some(variants) = enum_variants
                    && variants.iter().any(|v| v.name == *name)
                {
                    if !has_guard {
                        cov.covered_variants.insert(*name);
                    }
                } else if let Ty::Optional(inner) = subject_ty {
                    arm_env.insert(*id, (**inner).clone());
                    self.local_types.insert(*id, (**inner).clone());
                    self.initialized_bindings.insert(*id);
                    if !has_guard {
                        cov.covered_some = true;
                    }
                } else {
                    arm_env.insert(*id, subject_ty.clone());
                    self.local_types.insert(*id, subject_ty.clone());
                    self.initialized_bindings.insert(*id);
                    if !has_guard {
                        cov.has_catch_all = true;
                    }
                }
            }
        }
        Ok(())
    }

    fn check_match_body(&mut self, body: &pace_hir::MatchBody) -> Result<Ty, String> {
        match body {
            pace_hir::MatchBody::Expr(e) => self.check_expr(e),
            pace_hir::MatchBody::Block(block) => {
                if block.statements.is_empty() {
                    return Ok(Ty::Void);
                }
                let outer_env = self.push_env_scope();
                let last_idx = block.statements.len() - 1;
                for stmt in &block.statements[..last_idx] {
                    self.check_stmt(stmt, None)?;
                }
                let res = match &block.statements[last_idx] {
                    pace_hir::Stmt::ExprStmt(tail_expr, _) => self.check_expr(tail_expr),
                    last_stmt => {
                        self.check_stmt(last_stmt, None)?;
                        if self.block_always_diverges(block) {
                            Ok(Ty::Never)
                        } else {
                            Ok(Ty::Void)
                        }
                    }
                };
                self.pop_env_scope(outer_env);
                res
            }
        }
    }

    pub(super) fn check_catch_expr(
        &mut self,
        expr: &Expr,
        err_binding: Option<&(pace_hir::HirId, pace_span::Symbol, pace_span::Span)>,
        body: &pace_hir::CatchBody,
        span: pace_span::Span,
    ) -> Result<Ty, String> {
        let prev_expected = self.current_expected_ty.take();
        let target_ty = self.check_expr_un_narrowed(expr)?;
        self.current_expected_ty = prev_expected;

        let (ok_ty, err_ty, is_optional) = match target_ty {
            Ty::Result(ok, err) => (*ok, Some(*err), false),
            Ty::Optional(inner) => (*inner, None, true),
            other => {
                let msg = format!(
                    "'catch' requires a Result<T, E> or optional T? value, found {}",
                    self.display_ty(&other)
                );
                self.reporter
                    .report(Diagnostic::error(msg.clone()).with_span(span));
                return Err(msg);
            }
        };

        if is_optional && let Some((_, err_name, err_span)) = err_binding {
            let msg = format!(
                "Cannot bind error variable '{}' in 'catch' on optional '{}'; omit the binding and use 'catch {{ ... }}' or 'catch => ...'",
                err_name,
                self.display_ty(&Ty::Optional(Box::new(ok_ty)))
            );
            self.reporter
                .report(Diagnostic::error(msg.clone()).with_span(*err_span));
            return Err(msg);
        }

        let outer_env = self.push_env_scope();
        if let (Some((err_id, err_name, err_span)), Some(ety)) = (err_binding, err_ty) {
            self.env_insert(*err_id, ety.clone());
            self.local_types.insert(*err_id, ety.clone());
            self.mutability_env.insert(*err_id, false);
            self.initialized_bindings.insert(*err_id);
            self.declared_bindings
                .push((*err_id, err_name.to_string(), *err_span));
            self.inlay_hints
                .push((*err_span, format!(": {}", self.display_ty(&ety))));
        }

        let result = match body {
            pace_hir::CatchBody::Expr(fallback) => {
                let prev = self.current_expected_ty.take();
                self.current_expected_ty = Some(ok_ty.clone());
                let fb_res = self.check_expr(fallback);
                self.current_expected_ty = prev;
                let fb_ty = fb_res?;
                if fb_ty == Ty::Never {
                    Ok(ok_ty)
                } else if let Some(unified) = self.unify_types(&ok_ty, &fb_ty) {
                    Ok(unified)
                } else {
                    let msg = format!(
                        "Type mismatch in 'catch' fallback: expected {}, found {}",
                        self.display_ty(&ok_ty),
                        self.display_ty(&fb_ty)
                    );
                    self.reporter
                        .report(Diagnostic::error(msg.clone()).with_span(fallback.span()));
                    Err(msg)
                }
            }
            pace_hir::CatchBody::Block(block) => self.check_catch_block(block, &ok_ty, span),
        };

        self.pop_env_scope(outer_env);
        result
    }

    fn check_catch_block(
        &mut self,
        block: &pace_hir::Block,
        ok_ty: &Ty,
        span: pace_span::Span,
    ) -> Result<Ty, String> {
        if block.statements.is_empty() {
            if *ok_ty == Ty::Void {
                return Ok(Ty::Void);
            }
            let msg = format!(
                "'catch' block must either diverge ('return', 'break', 'continue', 'panic') or end with an expression of type {}",
                self.display_ty(ok_ty)
            );
            self.reporter
                .report(Diagnostic::error(msg.clone()).with_span(span));
            return Err(msg);
        }

        let last_idx = block.statements.len() - 1;
        for stmt in &block.statements[..last_idx] {
            self.check_stmt(stmt, None)?;
        }

        match &block.statements[last_idx] {
            pace_hir::Stmt::ExprStmt(tail_expr, tail_span) => {
                let prev = self.current_expected_ty.take();
                self.current_expected_ty = Some(ok_ty.clone());
                let tail_res = self.check_expr(tail_expr);
                self.current_expected_ty = prev;
                let tail_ty = tail_res?;
                if tail_ty == Ty::Never
                    || (*ok_ty == Ty::Void && self.expr_always_diverges(tail_expr))
                {
                    Ok(ok_ty.clone())
                } else if let Some(unified) = self.unify_types(ok_ty, &tail_ty) {
                    Ok(unified)
                } else {
                    let msg = format!(
                        "Type mismatch in 'catch' block: expected {}, found {}",
                        self.display_ty(ok_ty),
                        self.display_ty(&tail_ty)
                    );
                    self.reporter
                        .report(Diagnostic::error(msg.clone()).with_span(*tail_span));
                    Err(msg)
                }
            }
            last_stmt => {
                self.check_stmt(last_stmt, None)?;
                if self.block_always_diverges(block) || *ok_ty == Ty::Void {
                    Ok(ok_ty.clone())
                } else {
                    let msg = format!(
                        "'catch' block must either diverge ('return', 'break', 'continue', 'panic') or end with an expression of type {}",
                        self.display_ty(ok_ty)
                    );
                    self.reporter
                        .report(Diagnostic::error(msg.clone()).with_span(span));
                    Err(msg)
                }
            }
        }
    }
}
