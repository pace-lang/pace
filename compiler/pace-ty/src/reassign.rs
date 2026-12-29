use crate::TypeChecker;
use pace_hir::{Block, Decl, Expr, HirId, Pattern, Stmt};
use std::collections::HashMap;

pub fn reassign_decl_ids(tc: &mut TypeChecker, decl: &mut Decl) {
    let mut id_map = HashMap::new();
    reassign_decl_ids_internal(tc, decl, &mut id_map);
}

fn reassign_decl_ids_internal(
    tc: &mut TypeChecker,
    decl: &mut Decl,
    id_map: &mut HashMap<HirId, HirId>,
) {
    match decl {
        Decl::Let { id, value, .. } | Decl::Var { id, value, .. } => {
            let new_id = tc.generate_id();
            id_map.insert(*id, new_id);
            *id = new_id;
            if let Some(v) = value {
                reassign_expr_ids(tc, v, id_map);
            }
        }
        Decl::Const { id, value, .. } => {
            let new_id = tc.generate_id();
            id_map.insert(*id, new_id);
            *id = new_id;
            reassign_expr_ids(tc, value, id_map);
        }
        Decl::ExternConst { id, .. } => {
            let new_id = tc.generate_id();
            id_map.insert(*id, new_id);
            *id = new_id;
        }
        Decl::Struct {
            id,
            static_fields,
            const_fields,
            methods,
            ..
        } => {
            let new_id = tc.generate_id();
            id_map.insert(*id, new_id);
            *id = new_id;
            for f in static_fields {
                reassign_expr_ids(tc, &mut f.value, id_map);
            }
            for f in const_fields {
                reassign_expr_ids(tc, &mut f.value, id_map);
            }
            for m in methods {
                reassign_decl_ids_internal(tc, m, id_map);
            }
        }
        Decl::Class {
            id,
            static_fields,
            const_fields,
            methods,
            ..
        } => {
            let new_id = tc.generate_id();
            id_map.insert(*id, new_id);
            *id = new_id;
            for f in static_fields {
                reassign_expr_ids(tc, &mut f.value, id_map);
            }
            for f in const_fields {
                reassign_expr_ids(tc, &mut f.value, id_map);
            }
            for m in methods {
                reassign_decl_ids_internal(tc, m, id_map);
            }
        }
        Decl::Trait { id, methods, .. } | Decl::Extension { id, methods, .. } => {
            let new_id = tc.generate_id();
            id_map.insert(*id, new_id);
            *id = new_id;
            for m in methods {
                reassign_decl_ids_internal(tc, m, id_map);
            }
        }
        Decl::Enum { id, variants, .. } => {
            let new_id = tc.generate_id();
            id_map.insert(*id, new_id);
            *id = new_id;
            for v in variants {
                let new_v_id = tc.generate_id();
                id_map.insert(v.id, new_v_id);
                v.id = new_v_id;
            }
        }
        Decl::TypeAlias { .. } => {}
        Decl::Function {
            id, params, body, ..
        } => {
            let new_id = tc.generate_id();
            id_map.insert(*id, new_id);
            *id = new_id;
            for (p_id, _, _) in params {
                let new_p_id = tc.generate_id();
                id_map.insert(*p_id, new_p_id);
                *p_id = new_p_id;
            }
            reassign_block_ids(tc, body, id_map);
        }
        Decl::Expr(expr, _) => {
            reassign_expr_ids(tc, expr, id_map);
        }
        Decl::Import { .. } => {}
        Decl::Actor { id, methods, .. } => {
            let new_id = tc.generate_id();
            id_map.insert(*id, new_id);
            *id = new_id;
            for m in methods {
                reassign_decl_ids(tc, m);
            }
        }
    }
}

pub fn reassign_block_ids(
    tc: &mut TypeChecker,
    block: &mut Block,
    id_map: &mut HashMap<HirId, HirId>,
) {
    for stmt in &mut block.statements {
        match stmt {
            Stmt::Let { id, value, .. } | Stmt::Var { id, value, .. } => {
                let new_id = tc.generate_id();
                id_map.insert(*id, new_id);
                *id = new_id;
                if let Some(v) = value {
                    reassign_expr_ids(tc, v, id_map);
                }
            }
            Stmt::ExprStmt(expr, _) => {
                reassign_expr_ids(tc, expr, id_map);
            }
            Stmt::Return(expr_opt, _) => {
                if let Some(expr) = expr_opt {
                    reassign_expr_ids(tc, expr, id_map);
                }
            }
            Stmt::Break(_) | Stmt::Continue(_) => {}
            Stmt::Defer(block, _) => {
                reassign_block_ids(tc, block, id_map);
            }
        }
    }
}

pub fn reassign_expr_ids(
    tc: &mut TypeChecker,
    expr: &mut Expr,
    id_map: &mut HashMap<HirId, HirId>,
) {
    match expr {
        Expr::Ident(id, _, _, _) => {
            if let Some(new_id) = id_map.get(id) {
                *id = *new_id;
            }
        }
        Expr::InterpolatedString(exprs, _) => {
            for e in exprs {
                reassign_expr_ids(tc, e, id_map);
            }
        }
        Expr::Binary { left, right, .. } => {
            reassign_expr_ids(tc, left, id_map);
            reassign_expr_ids(tc, right, id_map);
        }
        Expr::Unary { expr, .. } => {
            reassign_expr_ids(tc, expr, id_map);
        }
        Expr::MemberAccess { object, .. } | Expr::OptionalMemberAccess { object, .. } => {
            reassign_expr_ids(tc, object, id_map);
        }
        Expr::Call { callee, args, .. } => {
            reassign_expr_ids(tc, callee, id_map);
            for arg in args {
                reassign_expr_ids(tc, &mut arg.expr, id_map);
            }
        }
        Expr::BuiltinCall(_, args, _) => {
            for arg in args {
                reassign_expr_ids(tc, arg, id_map);
            }
        }
        Expr::If {
            cond,
            then_block,
            else_block,
            ..
        } => {
            reassign_expr_ids(tc, cond, id_map);
            reassign_block_ids(tc, then_block, id_map);
            if let Some(eb) = else_block {
                reassign_block_ids(tc, eb, id_map);
            }
        }
        Expr::While { cond, body, .. } => {
            reassign_expr_ids(tc, cond, id_map);
            reassign_block_ids(tc, body, id_map);
        }
        Expr::Unsafe { block, .. } => {
            reassign_block_ids(tc, block, id_map);
        }
        Expr::Assign { target, value, .. } | Expr::CompoundAssign { target, value, .. } => {
            reassign_expr_ids(tc, target, id_map);
            reassign_expr_ids(tc, value, id_map);
        }
        Expr::Match { subject, arms, .. } => {
            reassign_expr_ids(tc, subject, id_map);
            for arm in arms {
                reassign_pattern_ids(tc, &mut arm.pattern, id_map);
                if let Some(g) = &mut arm.guard {
                    reassign_expr_ids(tc, g, id_map);
                }
                match &mut arm.body {
                    pace_hir::MatchBody::Expr(e) => reassign_expr_ids(tc, e, id_map),
                    pace_hir::MatchBody::Block(b) => reassign_block_ids(tc, b, id_map),
                }
            }
        }
        Expr::IntLiteral(..)
        | Expr::FloatLiteral(..)
        | Expr::BoolLiteral(..)
        | Expr::StringLiteral(..)
        | Expr::BytesLiteral(..)
        | Expr::Null(_) => {}
        Expr::Closure {
            params,
            body,
            captured_vars,
            ..
        } => {
            for cap in captured_vars.iter_mut() {
                if let Some(new_id) = id_map.get(cap) {
                    *cap = *new_id;
                }
            }
            for param in params {
                let new_id = tc.generate_id();
                id_map.insert(param.id, new_id);
                param.id = new_id;
            }
            match body {
                pace_hir::ClosureBody::Expr(e) => reassign_expr_ids(tc, e, id_map),
                pace_hir::ClosureBody::Block(b) => reassign_block_ids(tc, b, id_map),
            }
        }
        Expr::Await(inner, _) | Expr::Try(inner, _) | Expr::ForceUnwrap(inner, _) => {
            reassign_expr_ids(tc, inner, id_map);
        }
        Expr::Catch {
            expr,
            err_binding,
            body,
            ..
        } => {
            reassign_expr_ids(tc, expr, id_map);
            if let Some((err_id, _, _)) = err_binding {
                let new_id = tc.generate_id();
                id_map.insert(*err_id, new_id);
                *err_id = new_id;
            }
            match body {
                pace_hir::CatchBody::Expr(e) => reassign_expr_ids(tc, e, id_map),
                pace_hir::CatchBody::Block(b) => reassign_block_ids(tc, b, id_map),
            }
        }
        Expr::ListLiteral(elements, _)
        | Expr::SetLiteral(elements, _)
        | Expr::Tuple(elements, _) => {
            for elem in elements {
                reassign_expr_ids(tc, elem, id_map);
            }
        }
        Expr::MapLiteral(entries, _) => {
            for (k, v) in entries {
                reassign_expr_ids(tc, k, id_map);
                reassign_expr_ids(tc, v, id_map);
            }
        }
        Expr::Index { target, index, .. } | Expr::OptionalIndex { target, index, .. } => {
            reassign_expr_ids(tc, target, id_map);
            reassign_expr_ids(tc, index, id_map);
        }
        Expr::Is { expr, .. } | Expr::AsOpt { expr, .. } => {
            reassign_expr_ids(tc, expr, id_map);
        }
    }
}

pub fn reassign_pattern_ids(
    tc: &mut TypeChecker,
    pattern: &mut Pattern,
    id_map: &mut HashMap<HirId, HirId>,
) {
    match pattern {
        Pattern::Ident(id, _, _) => {
            let new_id = tc.generate_id();
            id_map.insert(*id, new_id);
            *id = new_id;
        }
        Pattern::Variant { fields, .. } => {
            if let Some(fs) = fields {
                for (f_id, _, _) in fs {
                    let new_id = tc.generate_id();
                    id_map.insert(*f_id, new_id);
                    *f_id = new_id;
                }
            }
        }
        Pattern::Or(pats, _) | Pattern::Tuple(pats, _) => {
            for p in pats {
                reassign_pattern_ids(tc, p, id_map);
            }
        }
        Pattern::Range { .. }
        | Pattern::IntLiteral(_, _)
        | Pattern::BoolLiteral(_, _)
        | Pattern::StringLiteral(_, _)
        | Pattern::Null(_)
        | Pattern::CatchAll(_) => {}
    }
}
