use std::collections::{HashMap, HashSet};

use crate::mir::{Local, Lvalue, MirBody, MirProgram, Rvalue, Statement, Terminator};

/// Eliminates redundant single-definition copy chains (`dst = Use(src)`) when types
/// match and ARC retain/release ordering cannot be affected.
pub struct CopyPropagator;

impl Default for CopyPropagator {
    fn default() -> Self {
        Self::new()
    }
}

impl CopyPropagator {
    pub fn new() -> Self {
        Self
    }

    pub fn optimize_program(&self, program: &mut MirProgram) -> bool {
        let mut changed = false;
        for func in &mut program.functions {
            if Self::optimize_body(&func.params, &mut func.body) {
                changed = true;
            }
        }
        if Self::optimize_body(&[], &mut program.main_body) {
            changed = true;
        }
        changed
    }

    pub fn optimize_body(params: &[Local], body: &mut MirBody) -> bool {
        let mut def_counts: HashMap<Local, usize> = HashMap::new();
        for &p in params {
            *def_counts.entry(p).or_insert(0) += 1;
        }

        let mut boxed_cells: HashSet<Local> = HashSet::new();
        let mut copies: HashMap<Local, Local> = HashMap::new();

        for block in &body.blocks {
            for stmt in &block.statements {
                match stmt {
                    Statement::Assign(Lvalue::Local(dst), rval) => {
                        *def_counts.entry(*dst).or_insert(0) += 1;
                        if let Rvalue::Use(src) = rval {
                            copies.insert(*dst, *src);
                        }
                    }
                    Statement::Assign(
                        Lvalue::FieldAccess(dst, _) | Lvalue::EnumFieldAccess(dst, _, _),
                        _,
                    ) => {
                        // Field writes mutate value types (structs/enums) in place, so
                        // treat them as a redefinition to avoid aliasing a copied value.
                        *def_counts.entry(*dst).or_insert(0) += 1;
                    }
                    Statement::BoxSet(cell, _) => {
                        boxed_cells.insert(*cell);
                    }
                    _ => {}
                }
            }
        }

        let eligible_root = |start: Local| -> Option<Local> {
            let mut cur = start;
            let mut visited = HashSet::new();
            while let Some(&next) = copies.get(&cur) {
                if !visited.insert(cur) || cur == next {
                    break;
                }
                if def_counts.get(&cur).copied().unwrap_or(0) != 1
                    || def_counts.get(&next).copied().unwrap_or(0) > 1
                    || boxed_cells.contains(&cur)
                    || boxed_cells.contains(&next)
                {
                    break;
                }
                let cur_ty = body.locals.get(cur.0 as usize)?;
                let next_ty = body.locals.get(next.0 as usize)?;
                if cur_ty != next_ty {
                    break;
                }
                cur = next;
            }
            if cur != start { Some(cur) } else { None }
        };

        let mut repl: HashMap<Local, Local> = HashMap::new();
        for &dst in copies.keys() {
            if let Some(root) = eligible_root(dst) {
                repl.insert(dst, root);
            }
        }
        if repl.is_empty() {
            return false;
        }

        let mut changed = false;
        let resolve = |l: &mut Local, changed: &mut bool| {
            if let Some(&r) = repl.get(l)
                && *l != r
            {
                *l = r;
                *changed = true;
            }
        };

        for block in &mut body.blocks {
            for stmt in &mut block.statements {
                match stmt {
                    Statement::Assign(lval, rval) => {
                        match lval {
                            Lvalue::Local(_) => {}
                            Lvalue::FieldAccess(l, _) | Lvalue::EnumFieldAccess(l, _, _) => {
                                resolve(l, &mut changed);
                            }
                        }
                        if Self::rewrite_rvalue(rval, &repl) {
                            changed = true;
                        }
                    }
                    Statement::GlobalWrite(_, l) => resolve(l, &mut changed),
                    Statement::BoxSet(cell, val) => {
                        resolve(cell, &mut changed);
                        resolve(val, &mut changed);
                    }
                    Statement::Retain(lval) | Statement::Release(lval) => match lval {
                        Lvalue::Local(l)
                        | Lvalue::FieldAccess(l, _)
                        | Lvalue::EnumFieldAccess(l, _, _) => resolve(l, &mut changed),
                    },
                    Statement::Line(_) => {}
                }
            }
            if let Some(term) = &mut block.terminator {
                match term {
                    Terminator::Return(l) => resolve(l, &mut changed),
                    Terminator::Branch { cond, .. } => resolve(cond, &mut changed),
                    Terminator::Goto(_) => {}
                }
            }
        }
        changed
    }

    fn rewrite_rvalue(rval: &mut Rvalue, repl: &HashMap<Local, Local>) -> bool {
        let mut changed = false;
        let mut sub = |l: &mut Local| {
            if let Some(&r) = repl.get(l)
                && *l != r
            {
                *l = r;
                changed = true;
            }
        };
        match rval {
            Rvalue::Use(l)
            | Rvalue::FieldAccess(l, _)
            | Rvalue::OptionalFieldAccess(l, _)
            | Rvalue::EnumFieldAccess(l, _, _)
            | Rvalue::EnumTag(l)
            | Rvalue::ResultIsOk(l)
            | Rvalue::ResultOk(l)
            | Rvalue::ResultErr(l)
            | Rvalue::ResultPropagateErr(l)
            | Rvalue::OptionIsSome(l)
            | Rvalue::UnaryOp(_, l)
            | Rvalue::ListNew(_, l)
            | Rvalue::MapNewWithCap(_, _, l)
            | Rvalue::BoxNew(l)
            | Rvalue::StackBoxNew(l)
            | Rvalue::BoxAny(l)
            | Rvalue::UnboxAny(l, _)
            | Rvalue::AnyIs(l, _)
            | Rvalue::AnyAsOpt(l, _)
            | Rvalue::MakeDynTrait(l, _, _)
            | Rvalue::BoxGet(l, _) => sub(l),
            Rvalue::BinaryOp(_, a, b)
            | Rvalue::ListGet(a, b)
            | Rvalue::ArrayGet(a, b, _)
            | Rvalue::MapGet(a, b) => {
                sub(a);
                sub(b);
            }
            Rvalue::ListSet(a, b, c) | Rvalue::ArraySet(a, b, c, _) | Rvalue::MapSet(a, b, c) => {
                sub(a);
                sub(b);
                sub(c);
            }
            Rvalue::Call(f, args)
            | Rvalue::VirtualCall(_, f, args)
            | Rvalue::DynCall(_, _, f, args) => {
                sub(f);
                for a in args {
                    sub(a);
                }
            }
            Rvalue::BuiltinCall(_, args)
            | Rvalue::GlobalCall(_, args)
            | Rvalue::Instantiate(_, args)
            | Rvalue::StackInstantiate(_, args)
            | Rvalue::ArrayNew(_, _, args)
            | Rvalue::InstantiateEnum(_, _, args)
            | Rvalue::MakeClosure(_, args)
            | Rvalue::StackMakeClosure(_, args) => {
                for a in args {
                    sub(a);
                }
            }
            Rvalue::Constant(_)
            | Rvalue::GlobalRead(_)
            | Rvalue::MapNew(_, _)
            | Rvalue::SetNew(_)
            | Rvalue::SizeOf(_)
            | Rvalue::AlignOf(_) => {}
            Rvalue::PtrAlloc(_, l)
            | Rvalue::PtrRead(l, _)
            | Rvalue::PtrCast(l, _)
            | Rvalue::PtrFree(l)
            | Rvalue::AddrOf(l) => sub(l),
            Rvalue::PtrWrite(a, b, _) | Rvalue::PtrOffset(a, b, _) => {
                sub(a);
                sub(b);
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mir::BasicBlock;
    use pace_ty::Ty;

    #[test]
    fn test_copy_propagation_eliminates_chain_and_preserves_type_cast() {
        let mut body = MirBody {
            locals: vec![Ty::Int, Ty::Int, Ty::Int, Ty::Optional(Box::new(Ty::Int))],
            blocks: vec![BasicBlock {
                statements: vec![
                    Statement::Assign(Lvalue::Local(Local(1)), Rvalue::Use(Local(0))),
                    Statement::Assign(Lvalue::Local(Local(2)), Rvalue::Use(Local(1))),
                    Statement::Assign(
                        Lvalue::Local(Local(3)),
                        Rvalue::Use(Local(2)), // Int -> Optional<Int> implicit cast must keep Local(0), not drop Local(3)
                    ),
                ],
                terminator: Some(Terminator::Return(Local(2))),
            }],
        };

        CopyPropagator::optimize_body(&[Local(0)], &mut body);
        assert_eq!(
            body.blocks[0].terminator,
            Some(Terminator::Return(Local(0)))
        );
        assert!(matches!(
            &body.blocks[0].statements[2],
            Statement::Assign(Lvalue::Local(Local(3)), Rvalue::Use(Local(0)))
        ));
    }

    #[test]
    fn test_copy_prop_propagates_through_retain_and_release() {
        let mut body = MirBody {
            locals: vec![Ty::String, Ty::String],
            blocks: vec![BasicBlock {
                statements: vec![
                    Statement::Assign(Lvalue::Local(Local(1)), Rvalue::Use(Local(0))),
                    Statement::Retain(Lvalue::Local(Local(1))),
                    Statement::Release(Lvalue::Local(Local(1))),
                ],
                terminator: Some(Terminator::Return(Local(1))),
            }],
        };

        assert!(CopyPropagator::optimize_body(&[Local(0)], &mut body));
        assert_eq!(
            body.blocks[0].statements[1],
            Statement::Retain(Lvalue::Local(Local(0)))
        );
        assert_eq!(
            body.blocks[0].statements[2],
            Statement::Release(Lvalue::Local(Local(0)))
        );
        assert_eq!(
            body.blocks[0].terminator,
            Some(Terminator::Return(Local(0)))
        );
    }

    #[test]
    fn test_copy_prop_does_not_alias_field_mutated_struct_copy() {
        let mut body = MirBody {
            locals: vec![
                Ty::Struct(pace_hir::HirId(1)),
                Ty::Struct(pace_hir::HirId(1)),
                Ty::Int,
            ],
            blocks: vec![BasicBlock {
                statements: vec![
                    Statement::Assign(Lvalue::Local(Local(1)), Rvalue::Use(Local(0))),
                    Statement::Assign(
                        Lvalue::FieldAccess(Local(1), "x".to_string()),
                        Rvalue::Use(Local(2)),
                    ),
                ],
                terminator: Some(Terminator::Return(Local(1))),
            }],
        };

        assert!(!CopyPropagator::optimize_body(&[Local(0)], &mut body));
        assert_eq!(
            body.blocks[0].statements[1],
            Statement::Assign(
                Lvalue::FieldAccess(Local(1), "x".to_string()),
                Rvalue::Use(Local(2)),
            )
        );
        assert_eq!(
            body.blocks[0].terminator,
            Some(Terminator::Return(Local(1)))
        );
    }
}
