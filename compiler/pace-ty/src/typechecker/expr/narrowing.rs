use pace_hir::Expr;
use std::collections::HashSet;

use crate::ty::Ty;

use super::super::TypeChecker;

type NarrowingFacts = (Vec<(pace_hir::HirId, Ty)>, Vec<(pace_hir::HirId, Ty)>);

impl TypeChecker {
    pub(super) fn check_expr_un_narrowed(&mut self, expr: &Expr) -> Result<Ty, String> {
        if let Expr::Ident(id, _, _, span) = expr
            && let Some(orig_ty) = self.local_types.get(id).cloned()
            && matches!(orig_ty, Ty::Optional(_))
        {
            let prev = self.env_insert(*id, orig_ty);
            let res = self.check_expr(expr);
            self.narrowed_ident_spans.remove(span);
            if let Some(p) = prev {
                self.env_insert(*id, p);
            }
            return res;
        }
        self.check_expr(expr)
    }

    pub(super) fn extract_null_facts(
        &self,
        expr: &Expr,
    ) -> (Vec<pace_hir::HirId>, Vec<pace_hir::HirId>) {
        match expr {
            Expr::Unary {
                op: pace_ast::UnaryOp::Not,
                expr: inner,
                ..
            } => {
                let (t, f) = self.extract_null_facts(inner);
                (f, t)
            }
            Expr::Binary {
                left,
                op: pace_ast::BinaryOp::NotEq,
                right,
                ..
            } => {
                if let Some(id) = self.null_cmp_ident(left, right) {
                    (vec![id], vec![])
                } else {
                    (vec![], vec![])
                }
            }
            Expr::Binary {
                left,
                op: pace_ast::BinaryOp::EqEq,
                right,
                ..
            } => {
                if let Some(id) = self.null_cmp_ident(left, right) {
                    (vec![], vec![id])
                } else {
                    (vec![], vec![])
                }
            }
            Expr::Binary {
                left,
                op: pace_ast::BinaryOp::And,
                right,
                ..
            } => {
                let (mut lt, _) = self.extract_null_facts(left);
                let (rt, _) = self.extract_null_facts(right);
                lt.extend(rt);
                (lt, vec![])
            }
            Expr::Binary {
                left,
                op: pace_ast::BinaryOp::Or,
                right,
                ..
            } => {
                let (_, mut lf) = self.extract_null_facts(left);
                let (_, rf) = self.extract_null_facts(right);
                lf.extend(rf);
                (vec![], lf)
            }
            _ => (vec![], vec![]),
        }
    }

    pub(super) fn extract_is_facts(&mut self, expr: &Expr) -> NarrowingFacts {
        match expr {
            Expr::Unary {
                op: pace_ast::UnaryOp::Not,
                expr: inner,
                ..
            } => {
                let (t, f) = self.extract_is_facts(inner);
                (f, t)
            }
            Expr::Is {
                expr: inner, ty, ..
            } => {
                if let Expr::Ident(id, _, _, _) = &**inner
                    && let Ok(resolved) = self.resolve_type(ty).or_else(|_| {
                        self.resolve_trait_hir_id(ty, self.current_module.as_deref())
                            .map(Ty::DynTrait)
                    })
                {
                    (vec![(*id, resolved)], vec![])
                } else {
                    (vec![], vec![])
                }
            }
            Expr::Binary {
                left,
                op: pace_ast::BinaryOp::And,
                right,
                ..
            } => {
                let (mut lt, _) = self.extract_is_facts(left);
                let (rt, _) = self.extract_is_facts(right);
                lt.extend(rt);
                (lt, vec![])
            }
            _ => (vec![], vec![]),
        }
    }

    pub(super) fn narrow_is_facts(&mut self, facts: &[(pace_hir::HirId, Ty)]) {
        for (id, ty) in facts {
            if let Some(curr) = self.env.get(id).cloned()
                && curr == Ty::Any
                && *ty != Ty::Any
            {
                self.env_insert(*id, ty.clone());
            }
        }
    }

    fn null_cmp_ident(&self, a: &Expr, b: &Expr) -> Option<pace_hir::HirId> {
        let candidate = match (a, b) {
            (Expr::Ident(id, _, _, _), Expr::Null(_))
            | (Expr::Null(_), Expr::Ident(id, _, _, _)) => *id,
            _ => return None,
        };
        if self.captured_vars.contains(&candidate)
            && self
                .mutability_env
                .get(&candidate)
                .copied()
                .unwrap_or(false)
        {
            return None;
        }
        if matches!(self.local_types.get(&candidate), Some(Ty::Optional(_))) {
            Some(candidate)
        } else {
            None
        }
    }

    pub(super) fn narrow_ids(&mut self, ids: &[pace_hir::HirId]) {
        for id in ids {
            if self.captured_vars.contains(id)
                && self.mutability_env.get(id).copied().unwrap_or(false)
            {
                continue;
            }
            if let Some(Ty::Optional(inner)) = self.local_types.get(id).cloned() {
                self.env_insert(*id, *inner);
            }
        }
    }

    pub(super) fn collect_mutated_vars_in_block(
        &self,
        block: &pace_hir::Block,
        out: &mut HashSet<pace_hir::HirId>,
    ) {
        for stmt in &block.statements {
            match stmt {
                pace_hir::Stmt::ExprStmt(e, _)
                | pace_hir::Stmt::Return(Some(e), _)
                | pace_hir::Stmt::Let { value: Some(e), .. }
                | pace_hir::Stmt::Var { value: Some(e), .. } => {
                    self.collect_mutated_vars_in_expr(e, out);
                }
                _ => {}
            }
        }
    }

    pub(super) fn collect_mutated_vars_in_expr(
        &self,
        expr: &Expr,
        out: &mut HashSet<pace_hir::HirId>,
    ) {
        match expr {
            Expr::Assign { target, value, .. } | Expr::CompoundAssign { target, value, .. } => {
                if let Expr::Ident(id, _, _, _) = &**target {
                    out.insert(*id);
                }
                self.collect_mutated_vars_in_expr(value, out);
            }
            Expr::If {
                cond,
                then_block,
                else_block,
                ..
            } => {
                self.collect_mutated_vars_in_expr(cond, out);
                self.collect_mutated_vars_in_block(then_block, out);
                if let Some(eb) = else_block {
                    self.collect_mutated_vars_in_block(eb, out);
                }
            }
            Expr::While { cond, body, .. } => {
                self.collect_mutated_vars_in_expr(cond, out);
                self.collect_mutated_vars_in_block(body, out);
            }
            Expr::Unsafe { block, .. } => {
                self.collect_mutated_vars_in_block(block, out);
            }
            Expr::Binary { left, right, .. } => {
                self.collect_mutated_vars_in_expr(left, out);
                self.collect_mutated_vars_in_expr(right, out);
            }
            Expr::Unary { expr: inner, .. }
            | Expr::Await(inner, _)
            | Expr::Try(inner, _)
            | Expr::ForceUnwrap(inner, _) => {
                self.collect_mutated_vars_in_expr(inner, out);
            }
            Expr::Catch { expr, body, .. } => {
                self.collect_mutated_vars_in_expr(expr, out);
                match body {
                    pace_hir::CatchBody::Expr(e) => self.collect_mutated_vars_in_expr(e, out),
                    pace_hir::CatchBody::Block(b) => self.collect_mutated_vars_in_block(b, out),
                }
            }
            Expr::Match { subject, arms, .. } => {
                self.collect_mutated_vars_in_expr(subject, out);
                for arm in arms {
                    if let Some(g) = &arm.guard {
                        self.collect_mutated_vars_in_expr(g, out);
                    }
                    match &arm.body {
                        pace_hir::MatchBody::Expr(e) => self.collect_mutated_vars_in_expr(e, out),
                        pace_hir::MatchBody::Block(b) => self.collect_mutated_vars_in_block(b, out),
                    }
                }
            }
            Expr::Call { callee, args, .. } => {
                self.collect_mutated_vars_in_expr(callee, out);
                for a in args {
                    self.collect_mutated_vars_in_expr(&a.expr, out);
                }
            }
            Expr::BuiltinCall(_, args, _)
            | Expr::ListLiteral(args, _)
            | Expr::SetLiteral(args, _) => {
                for a in args {
                    self.collect_mutated_vars_in_expr(a, out);
                }
            }
            _ => {}
        }
    }

    pub(in crate::typechecker) fn collect_captured_vars_in_block(
        &mut self,
        block: &pace_hir::Block,
    ) {
        let mut declared = HashSet::new();
        self.scan_block_for_captures(block, &mut declared, false);
    }

    fn scan_block_for_captures(
        &mut self,
        block: &pace_hir::Block,
        declared_in_closure: &mut HashSet<pace_hir::HirId>,
        in_closure: bool,
    ) {
        for stmt in &block.statements {
            match stmt {
                pace_hir::Stmt::Let { id, value, .. } | pace_hir::Stmt::Var { id, value, .. } => {
                    if in_closure {
                        declared_in_closure.insert(*id);
                    }
                    if let Some(v) = value {
                        self.scan_expr_for_captures(v, declared_in_closure, in_closure);
                    }
                }
                pace_hir::Stmt::ExprStmt(e, _) | pace_hir::Stmt::Return(Some(e), _) => {
                    self.scan_expr_for_captures(e, declared_in_closure, in_closure);
                }
                _ => {}
            }
        }
    }

    fn scan_expr_for_captures(
        &mut self,
        expr: &Expr,
        declared_in_closure: &mut HashSet<pace_hir::HirId>,
        in_closure: bool,
    ) {
        match expr {
            Expr::Ident(id, _, _, _) if in_closure && !declared_in_closure.contains(id) => {
                self.captured_vars.insert(*id);
            }
            Expr::Closure { params, body, .. } => {
                let mut inner_declared = if in_closure {
                    declared_in_closure.clone()
                } else {
                    HashSet::new()
                };
                for p in params {
                    inner_declared.insert(p.id);
                }
                match body {
                    pace_hir::ClosureBody::Expr(e) => {
                        self.scan_expr_for_captures(e, &mut inner_declared, true);
                    }
                    pace_hir::ClosureBody::Block(b) => {
                        self.scan_block_for_captures(b, &mut inner_declared, true);
                    }
                }
            }
            Expr::Binary { left, right, .. } => {
                self.scan_expr_for_captures(left, declared_in_closure, in_closure);
                self.scan_expr_for_captures(right, declared_in_closure, in_closure);
            }
            Expr::Unary { expr: inner, .. }
            | Expr::Await(inner, _)
            | Expr::Try(inner, _)
            | Expr::ForceUnwrap(inner, _) => {
                self.scan_expr_for_captures(inner, declared_in_closure, in_closure);
            }
            Expr::Assign { target, value, .. } => {
                self.scan_expr_for_captures(target, declared_in_closure, in_closure);
                self.scan_expr_for_captures(value, declared_in_closure, in_closure);
            }
            Expr::If {
                cond,
                then_block,
                else_block,
                ..
            } => {
                self.scan_expr_for_captures(cond, declared_in_closure, in_closure);
                self.scan_block_for_captures(then_block, declared_in_closure, in_closure);
                if let Some(eb) = else_block {
                    self.scan_block_for_captures(eb, declared_in_closure, in_closure);
                }
            }
            Expr::While { cond, body, .. } => {
                self.scan_expr_for_captures(cond, declared_in_closure, in_closure);
                self.scan_block_for_captures(body, declared_in_closure, in_closure);
            }
            Expr::Unsafe { block, .. } => {
                self.scan_block_for_captures(block, declared_in_closure, in_closure);
            }
            Expr::Catch { expr, body, .. } => {
                self.scan_expr_for_captures(expr, declared_in_closure, in_closure);
                match body {
                    pace_hir::CatchBody::Expr(e) => {
                        self.scan_expr_for_captures(e, declared_in_closure, in_closure)
                    }
                    pace_hir::CatchBody::Block(b) => {
                        self.scan_block_for_captures(b, declared_in_closure, in_closure)
                    }
                }
            }
            Expr::Match { subject, arms, .. } => {
                self.scan_expr_for_captures(subject, declared_in_closure, in_closure);
                for arm in arms {
                    if let Some(g) = &arm.guard {
                        self.scan_expr_for_captures(g, declared_in_closure, in_closure);
                    }
                    match &arm.body {
                        pace_hir::MatchBody::Expr(e) => {
                            self.scan_expr_for_captures(e, declared_in_closure, in_closure)
                        }
                        pace_hir::MatchBody::Block(b) => {
                            self.scan_block_for_captures(b, declared_in_closure, in_closure)
                        }
                    }
                }
            }
            Expr::Call { callee, args, .. } => {
                self.scan_expr_for_captures(callee, declared_in_closure, in_closure);
                for a in args {
                    self.scan_expr_for_captures(&a.expr, declared_in_closure, in_closure);
                }
            }
            Expr::BuiltinCall(_, args, _)
            | Expr::ListLiteral(args, _)
            | Expr::SetLiteral(args, _) => {
                for a in args {
                    self.scan_expr_for_captures(a, declared_in_closure, in_closure);
                }
            }
            Expr::MemberAccess { object, .. } | Expr::OptionalMemberAccess { object, .. } => {
                self.scan_expr_for_captures(object, declared_in_closure, in_closure);
            }
            Expr::Index { target, index, .. } | Expr::OptionalIndex { target, index, .. } => {
                self.scan_expr_for_captures(target, declared_in_closure, in_closure);
                self.scan_expr_for_captures(index, declared_in_closure, in_closure);
            }
            _ => {}
        }
    }
}
