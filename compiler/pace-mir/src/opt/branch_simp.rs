use std::collections::{HashMap, HashSet, VecDeque};

use crate::mir::{
    BasicBlockId, Constant, Local, Lvalue, MirBody, MirProgram, Rvalue, Statement, Terminator,
};

/// Folds constant `Branch` conditions, removes unreachable blocks, and merges
/// trivial single-predecessor `Goto` chains in MIR basic-block graphs.
pub struct BranchSimplifier;

impl Default for BranchSimplifier {
    fn default() -> Self {
        Self::new()
    }
}

impl BranchSimplifier {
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
        let mut any_changed = false;
        loop {
            let mut changed = false;

            // 1. Fold constant branch conditions and identical-target branches.
            for block in &mut body.blocks {
                let mut known_bools: HashMap<Local, bool> = HashMap::new();
                for stmt in &block.statements {
                    if let Statement::Assign(Lvalue::Local(dst), rval) = stmt {
                        match rval {
                            Rvalue::Constant(Constant::Bool(b)) => {
                                known_bools.insert(*dst, *b);
                            }
                            Rvalue::Use(src) => {
                                if let Some(&b) = known_bools.get(src) {
                                    known_bools.insert(*dst, b);
                                } else {
                                    known_bools.remove(dst);
                                }
                            }
                            _ => {
                                known_bools.remove(dst);
                            }
                        }
                    }
                }
                if let Some(Terminator::Branch {
                    cond,
                    then_block,
                    else_block,
                }) = block.terminator
                {
                    if then_block == else_block {
                        block.terminator = Some(Terminator::Goto(then_block));
                        changed = true;
                    } else if let Some(&val) = known_bools.get(&cond) {
                        let target = if val { then_block } else { else_block };
                        block.terminator = Some(Terminator::Goto(target));
                        changed = true;
                    }
                }
            }

            // 2. Compute reachable blocks and predecessor counts from entry block 0.
            let reachable = Self::compute_reachable(body);
            let mut pred_counts: HashMap<BasicBlockId, usize> = HashMap::new();
            for &bb in &reachable {
                if let Some(term) = &body.blocks[bb.0 as usize].terminator {
                    match term {
                        Terminator::Goto(t) => {
                            *pred_counts.entry(*t).or_insert(0) += 1;
                        }
                        Terminator::Branch {
                            then_block,
                            else_block,
                            ..
                        } => {
                            *pred_counts.entry(*then_block).or_insert(0) += 1;
                            *pred_counts.entry(*else_block).or_insert(0) += 1;
                        }
                        Terminator::Return(_) => {}
                    }
                }
            }

            // 3. Merge `a -> Goto(b)` when `b != 0` has `a` as its sole predecessor.
            for &bb in &reachable {
                let idx = bb.0 as usize;
                if let Some(Terminator::Goto(target)) = body.blocks[idx].terminator
                    && target != bb
                    && target.0 != 0
                    && pred_counts.get(&target).copied().unwrap_or(0) == 1
                {
                    let target_idx = target.0 as usize;
                    let tail_stmts = std::mem::take(&mut body.blocks[target_idx].statements);
                    let tail_term = body.blocks[target_idx].terminator.take();
                    body.blocks[idx].statements.extend(tail_stmts);
                    body.blocks[idx].terminator = tail_term;
                    changed = true;
                    break;
                }
            }

            // 4. Prune unreachable blocks and compact block IDs.
            let reachable_after = Self::compute_reachable(body);
            if reachable_after.len() < body.blocks.len() {
                Self::compact_unreachable_blocks(body, &reachable_after);
                changed = true;
            }

            if !changed {
                break;
            }
            any_changed = true;
        }
        any_changed
    }

    fn compute_reachable(body: &MirBody) -> HashSet<BasicBlockId> {
        let mut reachable = HashSet::new();
        if body.blocks.is_empty() {
            return reachable;
        }
        let mut queue = VecDeque::new();
        queue.push_back(BasicBlockId(0));
        reachable.insert(BasicBlockId(0));

        while let Some(bb) = queue.pop_front() {
            if let Some(block) = body.blocks.get(bb.0 as usize)
                && let Some(term) = &block.terminator
            {
                let targets: Vec<BasicBlockId> = match term {
                    Terminator::Goto(t) => vec![*t],
                    Terminator::Branch {
                        then_block,
                        else_block,
                        ..
                    } => vec![*then_block, *else_block],
                    Terminator::Return(_) => vec![],
                };
                for t in targets {
                    if (t.0 as usize) < body.blocks.len() && reachable.insert(t) {
                        queue.push_back(t);
                    }
                }
            }
        }
        reachable
    }

    fn compact_unreachable_blocks(body: &mut MirBody, reachable: &HashSet<BasicBlockId>) {
        let mut old_to_new: HashMap<BasicBlockId, BasicBlockId> = HashMap::new();
        let mut new_blocks = Vec::with_capacity(reachable.len());
        for (old_idx, block) in body.blocks.drain(..).enumerate() {
            let old_id = BasicBlockId(old_idx as u32);
            if reachable.contains(&old_id) {
                let new_id = BasicBlockId(new_blocks.len() as u32);
                old_to_new.insert(old_id, new_id);
                new_blocks.push(block);
            }
        }
        for block in &mut new_blocks {
            if let Some(term) = &mut block.terminator {
                match term {
                    Terminator::Goto(t) => {
                        if let Some(&mapped) = old_to_new.get(t) {
                            *t = mapped;
                        }
                    }
                    Terminator::Branch {
                        then_block,
                        else_block,
                        ..
                    } => {
                        if let Some(&mapped) = old_to_new.get(then_block) {
                            *then_block = mapped;
                        }
                        if let Some(&mapped) = old_to_new.get(else_block) {
                            *else_block = mapped;
                        }
                    }
                    Terminator::Return(_) => {}
                }
            }
        }
        body.blocks = new_blocks;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mir::BasicBlock;
    use pace_ty::Ty;

    #[test]
    fn test_folds_constant_branch_and_merges_goto_chain() {
        let mut body = MirBody {
            locals: vec![Ty::Bool, Ty::Int],
            blocks: vec![
                BasicBlock {
                    statements: vec![Statement::Assign(
                        Lvalue::Local(Local(0)),
                        Rvalue::Constant(Constant::Bool(true)),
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
                        Rvalue::Constant(Constant::Int("42".to_string())),
                    )],
                    terminator: Some(Terminator::Return(Local(1))),
                },
                BasicBlock {
                    statements: vec![Statement::Assign(
                        Lvalue::Local(Local(1)),
                        Rvalue::Constant(Constant::Int("99".to_string())),
                    )],
                    terminator: Some(Terminator::Return(Local(1))),
                },
            ],
        };

        BranchSimplifier::optimize_body(&mut body);
        assert_eq!(body.blocks.len(), 1);
        assert!(matches!(
            body.blocks[0].terminator,
            Some(Terminator::Return(Local(1)))
        ));
        assert!(matches!(
            &body.blocks[0].statements[1],
            Statement::Assign(Lvalue::Local(Local(1)), Rvalue::Constant(Constant::Int(v))) if v == "42"
        ));
    }
}
