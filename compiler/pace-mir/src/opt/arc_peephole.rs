use std::collections::{HashMap, HashSet};

use crate::mir::{
    BasicBlock, Local, Lvalue, MirBody, MirFunction, MirProgram, Rvalue, Statement, Terminator,
};

/// ARC Retain/Release Peephole Pass:
/// 1. Eliminates redundant `Retain(x)` ... `Release(x)` pairs within a basic block
///    when no intervening statement can drop an external reference or escape `x`.
/// 2. Elides `Retain(x)` ... `Release(x)` borrows of read-only function parameters
///    (and their single-definition `Use` aliases) since the caller holds a live
///    reference for the duration of the call.
pub struct ArcPeephole;

impl Default for ArcPeephole {
    fn default() -> Self {
        Self::new()
    }
}

impl ArcPeephole {
    pub fn new() -> Self {
        Self
    }

    pub fn optimize_program(&self, program: &mut MirProgram) -> bool {
        let mut changed = false;
        for func in &mut program.functions {
            if Self::optimize_function(func) {
                changed = true;
            }
        }
        if Self::optimize_body(&mut program.main_body, &[]) {
            changed = true;
        }
        changed
    }

    pub fn optimize_function(func: &mut MirFunction) -> bool {
        Self::optimize_body(&mut func.body, &func.params)
    }

    fn is_readonly_builtin(name: &str) -> bool {
        matches!(
            name,
            "pace_list_len"
                | "pace_list_is_empty"
                | "pace_string_len"
                | "pace_map_len"
                | "pace_set_len"
                | "pace_print_int"
                | "pace_print_float"
                | "pace_print_bool"
                | "pace_print_string"
                | "pace_println_int"
                | "pace_println_float"
                | "pace_println_bool"
                | "pace_println_string"
        )
    }

    fn rvalue_uses_local(rval: &Rvalue, target: Local) -> bool {
        match rval {
            Rvalue::Use(l)
            | Rvalue::UnaryOp(_, l)
            | Rvalue::FieldAccess(l, _)
            | Rvalue::OptionalFieldAccess(l, _)
            | Rvalue::EnumFieldAccess(l, _, _)
            | Rvalue::EnumTag(l)
            | Rvalue::ResultIsOk(l)
            | Rvalue::ResultOk(l)
            | Rvalue::ResultErr(l)
            | Rvalue::ResultPropagateErr(l)
            | Rvalue::BoxAny(l)
            | Rvalue::UnboxAny(l, _)
            | Rvalue::AnyIs(l, _)
            | Rvalue::AnyAsOpt(l, _)
            | Rvalue::MakeDynTrait(l, _, _)
            | Rvalue::OptionIsSome(l)
            | Rvalue::BoxNew(l)
            | Rvalue::StackBoxNew(l)
            | Rvalue::BoxGet(l, _)
            | Rvalue::ListNew(_, l)
            | Rvalue::MapNewWithCap(_, _, l)
            | Rvalue::PtrAlloc(_, l)
            | Rvalue::PtrRead(l, _)
            | Rvalue::PtrCast(l, _)
            | Rvalue::PtrFree(l)
            | Rvalue::AddrOf(l) => *l == target,
            Rvalue::BinaryOp(_, a, b)
            | Rvalue::ListGet(a, b)
            | Rvalue::MapGet(a, b)
            | Rvalue::PtrWrite(a, b, _)
            | Rvalue::PtrOffset(a, b, _) => *a == target || *b == target,
            Rvalue::ListSet(a, b, c) | Rvalue::MapSet(a, b, c) => {
                *a == target || *b == target || *c == target
            }
            Rvalue::Call(c, args)
            | Rvalue::VirtualCall(_, c, args)
            | Rvalue::DynCall(_, _, c, args) => *c == target || args.contains(&target),
            Rvalue::BuiltinCall(_, args)
            | Rvalue::GlobalCall(_, args)
            | Rvalue::Instantiate(_, args)
            | Rvalue::StackInstantiate(_, args)
            | Rvalue::InstantiateEnum(_, _, args)
            | Rvalue::MakeClosure(_, args)
            | Rvalue::StackMakeClosure(_, args) => args.contains(&target),
            Rvalue::Constant(_)
            | Rvalue::GlobalRead(_)
            | Rvalue::MapNew(_, _)
            | Rvalue::SetNew(_)
            | Rvalue::SizeOf(_)
            | Rvalue::AlignOf(_) => false,
        }
    }

    fn stmt_uses_local(stmt: &Statement, target: Local) -> bool {
        match stmt {
            Statement::Assign(lval, rval) => {
                let lh = match lval {
                    Lvalue::Local(l)
                    | Lvalue::FieldAccess(l, _)
                    | Lvalue::EnumFieldAccess(l, _, _) => *l == target,
                };
                lh || Self::rvalue_uses_local(rval, target)
            }
            Statement::Retain(lval) | Statement::Release(lval) => match lval {
                Lvalue::Local(l) | Lvalue::FieldAccess(l, _) | Lvalue::EnumFieldAccess(l, _, _) => {
                    *l == target
                }
            },
            Statement::GlobalWrite(_, l) => *l == target,
            Statement::BoxSet(c, v) => *c == target || *v == target,
            Statement::Line(_) => false,
        }
    }

    fn block_uses_local_after(block: &BasicBlock, start_idx: usize, target: Local) -> bool {
        if block.statements[start_idx..]
            .iter()
            .any(|s| Self::stmt_uses_local(s, target))
        {
            return true;
        }
        match &block.terminator {
            Some(Terminator::Return(l)) => *l == target,
            Some(Terminator::Branch { cond, .. }) => *cond == target,
            _ => false,
        }
    }

    /// Returns `true` if `stmt` is safe inside a general `Retain(x) ... Release(x)` window
    /// (cannot drop an external ref, cannot reassign `x`, and cannot escape `x`).
    fn is_safe_general_window_stmt(stmt: &Statement, x: Local) -> bool {
        match stmt {
            Statement::Assign(Lvalue::Local(dst), rval) if *dst != x => {
                if !Self::rvalue_uses_local(rval, x) {
                    return !matches!(
                        rval,
                        Rvalue::Call(_, _)
                            | Rvalue::VirtualCall(_, _, _)
                            | Rvalue::GlobalCall(_, _)
                            | Rvalue::BuiltinCall(_, _)
                    );
                }
                matches!(
                    rval,
                    Rvalue::FieldAccess(o, _)
                        | Rvalue::OptionalFieldAccess(o, _)
                        | Rvalue::OptionIsSome(o)
                        | Rvalue::ResultIsOk(o)
                        | Rvalue::EnumTag(o)
                        if *o == x
                ) || matches!(
                    rval,
                    Rvalue::BinaryOp(pace_ast::BinaryOp::EqEq | pace_ast::BinaryOp::NotEq, _, _)
                )
            }
            _ => false,
        }
    }

    /// Returns `true` if `stmt` is safe inside a read-only parameter borrow window
    /// (does not reassign `x` and does not escape `x`).
    fn is_safe_param_borrow_stmt(stmt: &Statement, x: Local) -> bool {
        match stmt {
            Statement::Assign(Lvalue::Local(dst), rval) if *dst != x => {
                if !Self::rvalue_uses_local(rval, x) {
                    return true;
                }
                match rval {
                    Rvalue::FieldAccess(o, _)
                    | Rvalue::OptionalFieldAccess(o, _)
                    | Rvalue::OptionIsSome(o)
                    | Rvalue::ResultIsOk(o)
                    | Rvalue::EnumTag(o)
                        if *o == x =>
                    {
                        true
                    }
                    Rvalue::BinaryOp(
                        pace_ast::BinaryOp::EqEq | pace_ast::BinaryOp::NotEq,
                        _,
                        _,
                    ) => true,
                    Rvalue::BuiltinCall(name, _) if Self::is_readonly_builtin(name) => true,
                    _ => false,
                }
            }
            Statement::Assign(
                Lvalue::FieldAccess(obj, _) | Lvalue::EnumFieldAccess(obj, _, _),
                rval,
            ) => *obj != x && !Self::rvalue_uses_local(rval, x),
            Statement::GlobalWrite(_, l) => *l != x,
            Statement::BoxSet(c, v) => *c != x && *v != x,
            Statement::Retain(lval) | Statement::Release(lval) => match lval {
                Lvalue::Local(l) | Lvalue::FieldAccess(l, _) | Lvalue::EnumFieldAccess(l, _, _) => {
                    *l != x
                }
            },
            _ => false,
        }
    }

    pub fn optimize_body(body: &mut MirBody, params: &[Local]) -> bool {
        let mut def_counts: HashMap<Local, usize> = HashMap::new();
        let mut released_locals: HashSet<Local> = HashSet::new();
        let mut returned_locals: HashSet<Local> = HashSet::new();
        for block in &body.blocks {
            for stmt in &block.statements {
                if let Statement::Assign(Lvalue::Local(dst), _) = stmt {
                    *def_counts.entry(*dst).or_insert(0) += 1;
                }
                if let Statement::Release(Lvalue::Local(l)) = stmt {
                    released_locals.insert(*l);
                }
            }
            if let Some(Terminator::Return(l)) = &block.terminator {
                returned_locals.insert(*l);
            }
        }

        // Read-only parameters: never reassigned, never released, never returned.
        let ro_params: HashSet<Local> = params
            .iter()
            .copied()
            .filter(|p| {
                def_counts.get(p).copied().unwrap_or(0) == 0
                    && !released_locals.contains(p)
                    && !returned_locals.contains(p)
            })
            .collect();

        // Single-def `Use(p)` aliases of read-only parameters (if not returned).
        let mut ro_param_aliases: HashSet<Local> = ro_params.clone();
        for block in &body.blocks {
            for stmt in &block.statements {
                if let Statement::Assign(Lvalue::Local(dst), Rvalue::Use(src)) = stmt
                    && ro_params.contains(src)
                    && def_counts.get(dst).copied().unwrap_or(0) == 1
                    && !returned_locals.contains(dst)
                {
                    ro_param_aliases.insert(*dst);
                }
            }
        }

        let mut changed = false;
        for block in &mut body.blocks {
            let mut to_remove: HashSet<usize> = HashSet::new();
            let stmts = &block.statements;
            for i in 0..stmts.len() {
                if to_remove.contains(&i) {
                    continue;
                }
                let Statement::Retain(Lvalue::Local(x)) = stmts[i] else {
                    continue;
                };
                let is_ro_borrow = ro_param_aliases.contains(&x);
                let is_param_self = ro_params.contains(&x);

                let mut matched_rel = None;
                for (j, s) in stmts.iter().enumerate().skip(i + 1) {
                    if to_remove.contains(&j) {
                        continue;
                    }
                    if matches!(s, Statement::Release(Lvalue::Local(l)) if *l == x) {
                        matched_rel = Some(j);
                        break;
                    }
                    let ok = if is_ro_borrow {
                        Self::is_safe_param_borrow_stmt(s, x)
                    } else {
                        Self::is_safe_general_window_stmt(s, x)
                    };
                    if !ok {
                        break;
                    }
                }

                if let Some(rel_j) = matched_rel {
                    let safe_after =
                        is_param_self || !Self::block_uses_local_after(block, rel_j + 1, x);
                    if safe_after {
                        to_remove.insert(i);
                        to_remove.insert(rel_j);
                    }
                }
            }

            if !to_remove.is_empty() {
                let mut idx = 0usize;
                block.statements.retain(|_| {
                    let keep = !to_remove.contains(&idx);
                    idx += 1;
                    keep
                });
                changed = true;
            }
        }

        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mir::BasicBlockId;
    use pace_hir::HirId;
    use pace_ty::Ty;

    #[test]
    fn test_elides_back_to_back_and_readonly_window_retain_release() {
        let mut body = MirBody {
            locals: vec![Ty::Class(HirId(1)), Ty::Int],
            blocks: vec![BasicBlock {
                statements: vec![
                    Statement::Retain(Lvalue::Local(Local(0))),
                    Statement::Assign(
                        Lvalue::Local(Local(1)),
                        Rvalue::FieldAccess(Local(0), "x".to_string()),
                    ),
                    Statement::Release(Lvalue::Local(Local(0))),
                ],
                terminator: Some(Terminator::Return(Local(1))),
            }],
        };

        assert!(ArcPeephole::optimize_body(&mut body, &[]));
        assert_eq!(body.blocks[0].statements.len(), 1);
        assert!(matches!(
            body.blocks[0].statements[0],
            Statement::Assign(Lvalue::Local(Local(1)), Rvalue::FieldAccess(Local(0), _))
        ));
    }

    #[test]
    fn test_does_not_elide_retain_release_across_call_for_non_param() {
        let mut body = MirBody {
            locals: vec![Ty::String, Ty::Int],
            blocks: vec![BasicBlock {
                statements: vec![
                    Statement::Retain(Lvalue::Local(Local(0))),
                    Statement::Assign(
                        Lvalue::Local(Local(1)),
                        Rvalue::GlobalCall("maybe_drop".to_string(), vec![]),
                    ),
                    Statement::Release(Lvalue::Local(Local(0))),
                ],
                terminator: Some(Terminator::Return(Local(1))),
            }],
        };

        assert!(!ArcPeephole::optimize_body(&mut body, &[]));
        assert_eq!(body.blocks[0].statements.len(), 3);
    }

    #[test]
    fn test_elides_readonly_param_borrow_across_calls() {
        let mut func = MirFunction {
            name: "read_param".to_string(),
            params: vec![Local(0)],
            return_type: Ty::Int,
            is_async: false,
            is_inline: false,
            env_layout: None,
            body: MirBody {
                locals: vec![Ty::String, Ty::String, Ty::Int, Ty::Int],
                blocks: vec![BasicBlock {
                    statements: vec![
                        Statement::Assign(Lvalue::Local(Local(1)), Rvalue::Use(Local(0))),
                        Statement::Retain(Lvalue::Local(Local(1))),
                        Statement::Assign(
                            Lvalue::Local(Local(2)),
                            Rvalue::BuiltinCall("pace_string_len".to_string(), vec![Local(1)]),
                        ),
                        Statement::Assign(
                            Lvalue::Local(Local(3)),
                            Rvalue::GlobalCall("side_effect".to_string(), vec![]),
                        ),
                        Statement::Release(Lvalue::Local(Local(1))),
                    ],
                    terminator: Some(Terminator::Return(Local(2))),
                }],
            },
        };

        assert!(ArcPeephole::optimize_function(&mut func));
        assert!(
            !func.body.blocks[0]
                .statements
                .iter()
                .any(|s| matches!(s, Statement::Retain(_) | Statement::Release(_)))
        );
    }

    #[test]
    fn test_does_not_elide_param_borrow_when_escaped() {
        let mut func = MirFunction {
            name: "escape_param".to_string(),
            params: vec![Local(0)],
            return_type: Ty::Int,
            is_async: false,
            is_inline: false,
            env_layout: None,
            body: MirBody {
                locals: vec![Ty::String, Ty::Int],
                blocks: vec![BasicBlock {
                    statements: vec![
                        Statement::Retain(Lvalue::Local(Local(0))),
                        Statement::GlobalWrite("G".to_string(), Local(0)),
                        Statement::Release(Lvalue::Local(Local(0))),
                    ],
                    terminator: Some(Terminator::Goto(BasicBlockId(0))),
                }],
            },
        };

        assert!(!ArcPeephole::optimize_function(&mut func));
        assert_eq!(func.body.blocks[0].statements.len(), 3);
    }
}
