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

    pub fn optimize_program(&self, program: &mut MirProgram) {
        for func in &mut program.functions {
            Self::optimize_body(&func.params, &mut func.body);
        }
        Self::optimize_body(&[], &mut program.main_body);
    }

    pub fn optimize_body(params: &[Local], body: &mut MirBody) {
        let mut def_counts: HashMap<Local, usize> = HashMap::new();
        for &p in params {
            *def_counts.entry(p).or_insert(0) += 1;
        }

        let mut arc_or_boxed: HashSet<Local> = HashSet::new();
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
                    Statement::Retain(Lvalue::Local(l)) | Statement::Release(Lvalue::Local(l)) => {
                        arc_or_boxed.insert(*l);
                    }
                    Statement::Retain(Lvalue::FieldAccess(l, _))
                    | Statement::Release(Lvalue::FieldAccess(l, _))
                    | Statement::Retain(Lvalue::EnumFieldAccess(l, _, _))
                    | Statement::Release(Lvalue::EnumFieldAccess(l, _, _)) => {
                        arc_or_boxed.insert(*l);
                    }
                    Statement::BoxSet(cell, _) => {
                        arc_or_boxed.insert(*cell);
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
                    || arc_or_boxed.contains(&cur)
                    || arc_or_boxed.contains(&next)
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
            if cur != start {
                Some(cur)
            } else {
                None
            }
        };

        let mut repl: HashMap<Local, Local> = HashMap::new();
        for &dst in copies.keys() {
            if let Some(root) = eligible_root(dst) {
                repl.insert(dst, root);
            }
        }
        if repl.is_empty() {
            return;
        }

        let resolve = |l: &mut Local| {
            if let Some(&r) = repl.get(l) {
                *l = r;
            }
        };

        for block in &mut body.blocks {
            for stmt in &mut block.statements {
                match stmt {
                    Statement::Assign(lval, rval) => {
                        match lval {
                            Lvalue::Local(_) => {}
                            Lvalue::FieldAccess(l, _) | Lvalue::EnumFieldAccess(l, _, _) => {
                                resolve(l);
                            }
                        }
                        Self::rewrite_rvalue(rval, &repl);
                    }
                    Statement::GlobalWrite(_, l) => resolve(l),
                    Statement::BoxSet(cell, val) => {
                        resolve(cell);
                        resolve(val);
                    }
                    Statement::Retain(_) | Statement::Release(_) => {}
                }
            }
            if let Some(term) = &mut block.terminator {
                match term {
                    Terminator::Return(l) => resolve(l),
                    Terminator::Branch { cond, .. } => resolve(cond),
                    Terminator::Goto(_) => {}
                }
            }
        }
    }

    fn rewrite_rvalue(rval: &mut Rvalue, repl: &HashMap<Local, Local>) {
        let sub = |l: &mut Local| {
            if let Some(&r) = repl.get(l) {
                *l = r;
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
            | Rvalue::BoxNew(l)
            | Rvalue::BoxGet(l, _) => sub(l),
            Rvalue::BinaryOp(_, a, b) | Rvalue::ListGet(a, b) | Rvalue::MapGet(a, b) => {
                sub(a);
                sub(b);
            }
            Rvalue::ListSet(a, b, c) | Rvalue::MapSet(a, b, c) => {
                sub(a);
                sub(b);
                sub(c);
            }
            Rvalue::Call(f, args) | Rvalue::VirtualCall(_, f, args) => {
                sub(f);
                for a in args {
                    sub(a);
                }
            }
            Rvalue::BuiltinCall(_, args)
            | Rvalue::GlobalCall(_, args)
            | Rvalue::Instantiate(_, args)
            | Rvalue::StackInstantiate(_, args)
            | Rvalue::InstantiateEnum(_, _, args)
            | Rvalue::MakeClosure(_, args) => {
                for a in args {
                    sub(a);
                }
            }
            Rvalue::Constant(_) | Rvalue::GlobalRead(_) | Rvalue::MapNew(_, _) | Rvalue::SetNew(_) => {}
        }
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
        assert_eq!(body.blocks[0].terminator, Some(Terminator::Return(Local(0))));
        assert!(matches!(
            &body.blocks[0].statements[2],
            Statement::Assign(Lvalue::Local(Local(3)), Rvalue::Use(Local(0)))
        ));
    }
}
