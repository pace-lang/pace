use std::collections::HashSet;

use crate::mir::{BasicBlockId, Local, Lvalue, MirBody, MirProgram, Rvalue, Statement, Terminator};
use crate::opt::dce::DceOptimizer;

/// Dead Store Elimination (DSE): eliminates writes to locals and non-escaping
/// object fields that are overwritten or never read along any outgoing path.
pub struct DseOptimizer;

impl Default for DseOptimizer {
    fn default() -> Self {
        Self::new()
    }
}

impl DseOptimizer {
    pub fn new() -> Self {
        Self
    }

    pub fn optimize_program(&self, program: &mut MirProgram) -> bool {
        let mut changed = false;
        for func in &mut program.functions {
            if Self::optimize_body(&mut func.body) {
                changed = true;
            }
        }
        if Self::optimize_body(&mut program.main_body) {
            changed = true;
        }
        changed
    }

    pub fn optimize_body(body: &mut MirBody) -> bool {
        if body.blocks.is_empty() {
            return false;
        }
        let non_escaping = Self::find_non_escaping_objects(body);
        let live_outs = Self::compute_live_outs(body, &non_escaping);

        let mut changed = false;
        for (bi, block) in body.blocks.iter_mut().enumerate() {
            let (mut live_locals, mut live_fields) = live_outs[bi].clone();
            Self::add_terminator_uses(&block.terminator, &mut live_locals);
            let mut keep = vec![true; block.statements.len()];
            for (si, stmt) in block.statements.iter().enumerate().rev() {
                if Self::step_stmt_backward(
                    stmt,
                    &non_escaping,
                    &mut live_locals,
                    &mut live_fields,
                ) {
                    keep[si] = false;
                    changed = true;
                }
            }
            if keep.iter().any(|&k| !k) {
                let mut idx = 0;
                block.statements.retain(|_| {
                    let k = keep[idx];
                    idx += 1;
                    k
                });
            }
        }
        changed
    }

    /// Identifies locals that are only ever instantiated locally and accessed
    /// via `FieldAccess` / `OptionalFieldAccess` / `Retain` / `Release`.
    fn find_non_escaping_objects(body: &MirBody) -> HashSet<Local> {
        let mut candidates = HashSet::new();
        let mut escaped = HashSet::new();

        for block in &body.blocks {
            for stmt in &block.statements {
                match stmt {
                    Statement::Assign(lval, rval) => {
                        match lval {
                            Lvalue::Local(dst) => {
                                if matches!(
                                    rval,
                                    Rvalue::Instantiate(_, _) | Rvalue::StackInstantiate(_, _)
                                ) {
                                    candidates.insert(*dst);
                                } else {
                                    escaped.insert(*dst);
                                }
                            }
                            Lvalue::FieldAccess(_, _) => {}
                            Lvalue::EnumFieldAccess(obj, _, _) => {
                                escaped.insert(*obj);
                            }
                        }
                        match rval {
                            Rvalue::FieldAccess(_, _) | Rvalue::OptionalFieldAccess(_, _) => {}
                            _ => DceOptimizer::collect_rvalue_uses(rval, &mut escaped),
                        }
                    }
                    Statement::Retain(lval) | Statement::Release(lval) => {
                        if let Lvalue::EnumFieldAccess(obj, _, _) = lval {
                            escaped.insert(*obj);
                        }
                    }
                    Statement::GlobalWrite(_, l) => {
                        escaped.insert(*l);
                    }
                    Statement::BoxSet(cell, val) => {
                        escaped.insert(*cell);
                        escaped.insert(*val);
                    }
                }
            }
            if let Some(term) = &block.terminator {
                match term {
                    Terminator::Return(l) => {
                        escaped.insert(*l);
                    }
                    Terminator::Branch { cond, .. } => {
                        escaped.insert(*cond);
                    }
                    Terminator::Goto(_) => {}
                }
            }
        }

        candidates.retain(|l| !escaped.contains(l));
        candidates
    }

    fn compute_live_outs(
        body: &MirBody,
        non_escaping: &HashSet<Local>,
    ) -> Vec<(HashSet<Local>, HashSet<(Local, Option<String>)>)> {
        let n = body.blocks.len();
        let mut live_ins: Vec<(HashSet<Local>, HashSet<(Local, Option<String>)>)> =
            vec![(HashSet::new(), HashSet::new()); n];
        let mut live_outs: Vec<(HashSet<Local>, HashSet<(Local, Option<String>)>)> =
            vec![(HashSet::new(), HashSet::new()); n];

        let successors = |term: &Option<Terminator>| -> [Option<BasicBlockId>; 2] {
            match term {
                Some(Terminator::Goto(target)) => [Some(*target), None],
                Some(Terminator::Branch {
                    then_block,
                    else_block,
                    ..
                }) => [Some(*then_block), Some(*else_block)],
                Some(Terminator::Return(_)) | None => [None, None],
            }
        };

        loop {
            let mut changed = false;
            for bi in (0..n).rev() {
                let mut out_locals = HashSet::new();
                let mut out_fields = HashSet::new();
                for succ in successors(&body.blocks[bi].terminator).into_iter().flatten() {
                    if let Some((sl, sf)) = live_ins.get(succ.0 as usize) {
                        out_locals.extend(sl.iter().copied());
                        out_fields.extend(sf.iter().cloned());
                    }
                }

                let mut in_locals = out_locals.clone();
                let mut in_fields = out_fields.clone();
                Self::add_terminator_uses(&body.blocks[bi].terminator, &mut in_locals);
                for stmt in body.blocks[bi].statements.iter().rev() {
                    Self::step_stmt_backward(stmt, non_escaping, &mut in_locals, &mut in_fields);
                }

                if out_locals != live_outs[bi].0 || out_fields != live_outs[bi].1 {
                    live_outs[bi] = (out_locals, out_fields);
                    changed = true;
                }
                if in_locals != live_ins[bi].0 || in_fields != live_ins[bi].1 {
                    live_ins[bi] = (in_locals, in_fields);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }

        live_outs
    }

    /// Updates `(live_locals, live_fields)` across `stmt` in backward order.
    /// Returns `true` if `stmt` is a dead store that can be safely eliminated.
    fn step_stmt_backward(
        stmt: &Statement,
        non_escaping: &HashSet<Local>,
        live_locals: &mut HashSet<Local>,
        live_fields: &mut HashSet<(Local, Option<String>)>,
    ) -> bool {
        match stmt {
            Statement::Assign(Lvalue::Local(dst), rval) => {
                if !live_locals.contains(dst) && DceOptimizer::is_pure_rvalue(rval) {
                    return true;
                }
                live_locals.remove(dst);
                live_fields.retain(|(o, _)| o != dst);
                Self::add_rvalue_uses(rval, non_escaping, live_locals, live_fields);
                false
            }
            Statement::Assign(Lvalue::FieldAccess(obj, field), rval) => {
                let is_non_escaping = non_escaping.contains(obj);
                let is_field_live = live_fields.contains(&(*obj, Some(field.clone())))
                    || live_fields.contains(&(*obj, None));
                if is_non_escaping
                    && !is_field_live
                    && DceOptimizer::is_pure_rvalue(rval)
                {
                    return true;
                }
                if is_non_escaping {
                    live_fields.remove(&(*obj, Some(field.clone())));
                }
                live_locals.insert(*obj);
                Self::add_rvalue_uses(rval, non_escaping, live_locals, live_fields);
                false
            }
            Statement::Assign(Lvalue::EnumFieldAccess(obj, _, _), rval) => {
                live_locals.insert(*obj);
                Self::add_rvalue_uses(rval, non_escaping, live_locals, live_fields);
                false
            }
            Statement::Retain(lval) | Statement::Release(lval) => {
                let is_release = matches!(stmt, Statement::Release(_));
                match lval {
                    Lvalue::Local(l) => {
                        live_locals.insert(*l);
                        if is_release && non_escaping.contains(l) {
                            // `Release(l)` may invoke `deinit` / destructor, which can read any field of `l`.
                            live_fields.insert((*l, None));
                        }
                    }
                    Lvalue::EnumFieldAccess(l, _, _) => {
                        live_locals.insert(*l);
                    }
                    Lvalue::FieldAccess(obj, field) => {
                        live_locals.insert(*obj);
                        if non_escaping.contains(obj) {
                            live_fields.insert((*obj, Some(field.clone())));
                        }
                    }
                }
                false
            }
            Statement::GlobalWrite(_, l) => {
                live_locals.insert(*l);
                false
            }
            Statement::BoxSet(cell, val) => {
                live_locals.insert(*cell);
                live_locals.insert(*val);
                false
            }
        }
    }

    fn add_terminator_uses(term: &Option<Terminator>, live_locals: &mut HashSet<Local>) {
        match term {
            Some(Terminator::Return(l)) => {
                live_locals.insert(*l);
            }
            Some(Terminator::Branch { cond, .. }) => {
                live_locals.insert(*cond);
            }
            Some(Terminator::Goto(_)) | None => {}
        }
    }

    fn add_rvalue_uses(
        rval: &Rvalue,
        non_escaping: &HashSet<Local>,
        live_locals: &mut HashSet<Local>,
        live_fields: &mut HashSet<(Local, Option<String>)>,
    ) {
        match rval {
            Rvalue::FieldAccess(obj, field) | Rvalue::OptionalFieldAccess(obj, field) => {
                live_locals.insert(*obj);
                if non_escaping.contains(obj) {
                    live_fields.insert((*obj, Some(field.clone())));
                }
            }
            _ => DceOptimizer::collect_rvalue_uses(rval, live_locals),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mir::{BasicBlock, Constant};
    use pace_hir::HirId;
    use pace_ty::Ty;

    #[test]
    fn test_dse_eliminates_overwritten_local_store_across_blocks() {
        // bb0: x = 1; branch(cond, bb1, bb2)
        // bb1: x = 2; goto bb3
        // bb2: x = 3; goto bb3
        // bb3: return x
        let mut body = MirBody {
            locals: vec![Ty::Bool, Ty::Int],
            blocks: vec![
                BasicBlock {
                    statements: vec![Statement::Assign(
                        Lvalue::Local(Local(1)),
                        Rvalue::Constant(Constant::Int("1".to_string())),
                    )],
                    terminator: Some(Terminator::Branch {
                        cond: Local(0),
                        then_block: BasicBlockId(1),
                        else_block: BasicBlockId(2),
                    }),
                },
                BasicBlock {
                    statements: vec![Statement::Assign(
                        Lvalue::Local(Local(1)),
                        Rvalue::Constant(Constant::Int("2".to_string())),
                    )],
                    terminator: Some(Terminator::Goto(BasicBlockId(3))),
                },
                BasicBlock {
                    statements: vec![Statement::Assign(
                        Lvalue::Local(Local(1)),
                        Rvalue::Constant(Constant::Int("3".to_string())),
                    )],
                    terminator: Some(Terminator::Goto(BasicBlockId(3))),
                },
                BasicBlock {
                    statements: vec![],
                    terminator: Some(Terminator::Return(Local(1))),
                },
            ],
        };

        assert!(DseOptimizer::optimize_body(&mut body));
        assert!(body.blocks[0].statements.is_empty());
        assert_eq!(body.blocks[1].statements.len(), 1);
        assert_eq!(body.blocks[2].statements.len(), 1);
    }

    #[test]
    fn test_dse_preserves_local_store_when_read_on_one_branch_or_released() {
        // bb0: x = 1; branch(cond, bb1, bb2)
        // bb1: x = 2; goto bb3
        // bb2: Release(x); x = 3; goto bb3
        // bb3: return x
        let mut body = MirBody {
            locals: vec![Ty::Bool, Ty::Int],
            blocks: vec![
                BasicBlock {
                    statements: vec![Statement::Assign(
                        Lvalue::Local(Local(1)),
                        Rvalue::Constant(Constant::Int("1".to_string())),
                    )],
                    terminator: Some(Terminator::Branch {
                        cond: Local(0),
                        then_block: BasicBlockId(1),
                        else_block: BasicBlockId(2),
                    }),
                },
                BasicBlock {
                    statements: vec![Statement::Assign(
                        Lvalue::Local(Local(1)),
                        Rvalue::Constant(Constant::Int("2".to_string())),
                    )],
                    terminator: Some(Terminator::Goto(BasicBlockId(3))),
                },
                BasicBlock {
                    statements: vec![
                        Statement::Release(Lvalue::Local(Local(1))),
                        Statement::Assign(
                            Lvalue::Local(Local(1)),
                            Rvalue::Constant(Constant::Int("3".to_string())),
                        ),
                    ],
                    terminator: Some(Terminator::Goto(BasicBlockId(3))),
                },
                BasicBlock {
                    statements: vec![],
                    terminator: Some(Terminator::Return(Local(1))),
                },
            ],
        };

        assert!(!DseOptimizer::optimize_body(&mut body));
        assert_eq!(body.blocks[0].statements.len(), 1);
    }

    #[test]
    fn test_dse_eliminates_dead_non_escaping_field_stores() {
        // p = StackInstantiate(Point);
        // p.x = 1;  <-- dead (overwritten by p.x = 2)
        // p.z = 9;  <-- dead (never read)
        // p.x = 2;
        // out = p.x;
        // return out;
        let mut body = MirBody {
            locals: vec![Ty::Class(HirId(1)), Ty::Int, Ty::Int, Ty::Int, Ty::Int],
            blocks: vec![BasicBlock {
                statements: vec![
                    Statement::Assign(
                        Lvalue::Local(Local(0)),
                        Rvalue::StackInstantiate(Ty::Class(HirId(1)), vec![]),
                    ),
                    Statement::Assign(
                        Lvalue::Local(Local(1)),
                        Rvalue::Constant(Constant::Int("1".to_string())),
                    ),
                    Statement::Assign(
                        Lvalue::FieldAccess(Local(0), "x".to_string()),
                        Rvalue::Use(Local(1)),
                    ),
                    Statement::Assign(
                        Lvalue::Local(Local(2)),
                        Rvalue::Constant(Constant::Int("9".to_string())),
                    ),
                    Statement::Assign(
                        Lvalue::FieldAccess(Local(0), "z".to_string()),
                        Rvalue::Use(Local(2)),
                    ),
                    Statement::Assign(
                        Lvalue::Local(Local(3)),
                        Rvalue::Constant(Constant::Int("2".to_string())),
                    ),
                    Statement::Assign(
                        Lvalue::FieldAccess(Local(0), "x".to_string()),
                        Rvalue::Use(Local(3)),
                    ),
                    Statement::Assign(
                        Lvalue::Local(Local(4)),
                        Rvalue::FieldAccess(Local(0), "x".to_string()),
                    ),
                ],
                terminator: Some(Terminator::Return(Local(4))),
            }],
        };

        assert!(DseOptimizer::optimize_body(&mut body));
        // Dead field stores `p.x = 1` and `p.z = 9` are gone.
        let field_writes: Vec<&str> = body.blocks[0]
            .statements
            .iter()
            .filter_map(|s| match s {
                Statement::Assign(Lvalue::FieldAccess(_, f), _) => Some(f.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(field_writes, vec!["x"]);
    }

    #[test]
    fn test_dse_keeps_field_stores_when_object_escapes() {
        let mut body = MirBody {
            locals: vec![Ty::Class(HirId(1)), Ty::Int, Ty::Int],
            blocks: vec![BasicBlock {
                statements: vec![
                    Statement::Assign(
                        Lvalue::Local(Local(0)),
                        Rvalue::Instantiate(Ty::Class(HirId(1)), vec![]),
                    ),
                    Statement::Assign(
                        Lvalue::Local(Local(1)),
                        Rvalue::Constant(Constant::Int("1".to_string())),
                    ),
                    Statement::Assign(
                        Lvalue::FieldAccess(Local(0), "x".to_string()),
                        Rvalue::Use(Local(1)),
                    ),
                    Statement::Assign(
                        Lvalue::Local(Local(2)),
                        Rvalue::GlobalCall("sink".to_string(), vec![Local(0)]),
                    ),
                ],
                terminator: Some(Terminator::Return(Local(2))),
            }],
        };

        assert!(!DseOptimizer::optimize_body(&mut body));
        assert_eq!(body.blocks[0].statements.len(), 4);
    }

    #[test]
    fn test_dse_keeps_field_stores_before_release_for_deinit() {
        let mut body = MirBody {
            locals: vec![Ty::Class(HirId(1)), Ty::Int],
            blocks: vec![BasicBlock {
                statements: vec![
                    Statement::Assign(
                        Lvalue::Local(Local(0)),
                        Rvalue::Instantiate(Ty::Class(HirId(1)), vec![]),
                    ),
                    Statement::Assign(
                        Lvalue::Local(Local(1)),
                        Rvalue::Constant(Constant::Int("42".to_string())),
                    ),
                    Statement::Assign(
                        Lvalue::FieldAccess(Local(0), "fd".to_string()),
                        Rvalue::Use(Local(1)),
                    ),
                    Statement::Release(Lvalue::Local(Local(0))),
                ],
                terminator: Some(Terminator::Return(Local(1))),
            }],
        };

        assert!(!DseOptimizer::optimize_body(&mut body));
        assert_eq!(body.blocks[0].statements.len(), 4);
    }
}
