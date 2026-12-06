use std::collections::{HashMap, HashSet, VecDeque};

use crate::mir::{
    BasicBlock, BasicBlockId, Constant, Local, Lvalue, MirBody, MirProgram, Rvalue, Statement,
    Terminator,
};
use pace_ast::BinaryOp;

/// Loop-Invariant Code Motion (LICM): hoists pure and read-only invariant computations
/// (such as `pace_list_len` / `pace_map_len` / `pace_set_len`, pure arithmetic, and
/// invariant constants) out of natural loop headers into a loop preheader.
pub struct LicmOptimizer;

impl Default for LicmOptimizer {
    fn default() -> Self {
        Self::new()
    }
}

impl LicmOptimizer {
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
        if body.blocks.len() < 2 {
            return false;
        }
        // Fast-path: skip dominator computation entirely for acyclic/straight-line bodies.
        let has_back_edge = body.blocks.iter().enumerate().any(|(i, b)| {
            Self::successors(b, body.blocks.len())
                .into_iter()
                .any(|s| s <= i)
        });
        if !has_back_edge {
            return false;
        }
        let mut any_changed = false;

        // Limit passes per body to avoid unbounded growth on unusual CFGs.
        for _ in 0..8 {
            let doms = Self::compute_dominators(body);
            let loops = Self::find_natural_loops(body, &doms);
            let mut round_changed = false;

            for (header, loop_blocks) in loops {
                if Self::hoist_from_loop(body, header, &loop_blocks) {
                    round_changed = true;
                    any_changed = true;
                    break; // Recompute dominators/loops after inserting a preheader.
                }
            }
            if !round_changed {
                break;
            }
        }

        any_changed
    }

    fn successors(block: &BasicBlock, n: usize) -> Vec<usize> {
        let mut out = Vec::new();
        if let Some(term) = &block.terminator {
            match term {
                Terminator::Goto(t) if (t.0 as usize) < n => out.push(t.0 as usize),
                Terminator::Branch {
                    then_block,
                    else_block,
                    ..
                } => {
                    if (then_block.0 as usize) < n {
                        out.push(then_block.0 as usize);
                    }
                    if (else_block.0 as usize) < n && else_block != then_block {
                        out.push(else_block.0 as usize);
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// Computes `doms[b]` = set of dominators of block `b`.
    fn compute_dominators(body: &MirBody) -> Vec<HashSet<usize>> {
        let n = body.blocks.len();
        let mut preds: Vec<Vec<usize>> = vec![Vec::new(); n];
        for (i, b) in body.blocks.iter().enumerate() {
            for s in Self::successors(b, n) {
                preds[s].push(i);
            }
        }

        let all: HashSet<usize> = (0..n).collect();
        let mut doms: Vec<HashSet<usize>> = vec![all; n];
        doms[0] = HashSet::from([0]);

        loop {
            let mut changed = false;
            for b in 1..n {
                if preds[b].is_empty() {
                    continue;
                }
                let mut iter = preds[b].iter();
                let first = *iter.next().unwrap();
                let mut new_dom = doms[first].clone();
                for &p in iter {
                    new_dom.retain(|d| doms[p].contains(d));
                }
                new_dom.insert(b);
                if new_dom != doms[b] {
                    doms[b] = new_dom;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        doms
    }

    /// Finds natural loops `(header, loop_block_set)` from back-edges `tail -> header`
    /// where `header` dominates `tail`.
    fn find_natural_loops(
        body: &MirBody,
        doms: &[HashSet<usize>],
    ) -> Vec<(usize, HashSet<usize>)> {
        let n = body.blocks.len();
        let mut preds: Vec<Vec<usize>> = vec![Vec::new(); n];
        for (i, b) in body.blocks.iter().enumerate() {
            for s in Self::successors(b, n) {
                preds[s].push(i);
            }
        }

        let mut by_header: HashMap<usize, HashSet<usize>> = HashMap::new();
        for (tail, block) in body.blocks.iter().enumerate() {
            for head in Self::successors(block, n) {
                if doms[tail].contains(&head) {
                    let entry = by_header.entry(head).or_insert_with(|| HashSet::from([head]));
                    if tail != head && entry.insert(tail) {
                        let mut work = VecDeque::from([tail]);
                        while let Some(cur) = work.pop_front() {
                            for &p in &preds[cur] {
                                if entry.insert(p) {
                                    work.push_back(p);
                                }
                            }
                        }
                    }
                }
            }
        }

        let mut loops: Vec<(usize, HashSet<usize>)> = by_header.into_iter().collect();
        loops.sort_by_key(|(h, _)| *h);
        loops
    }

    fn hoist_from_loop(
        body: &mut MirBody,
        header: usize,
        loop_blocks: &HashSet<usize>,
    ) -> bool {
        if header == 0 {
            return false; // Entry block cannot have a preheader without shifting block 0.
        }

        // Collect all locals defined, retained/released, or mutated inside the loop.
        let mut loop_defs: HashMap<Local, usize> = HashMap::new();
        let mut arc_locals: HashSet<Local> = HashSet::new();
        let mut mutated_colls: HashSet<Local> = HashSet::new();
        let mut has_call_or_field_write = false;

        for &bb in loop_blocks {
            for stmt in &body.blocks[bb].statements {
                match stmt {
                    Statement::Assign(lval, rval) => {
                        match lval {
                            Lvalue::Local(dst) => {
                                *loop_defs.entry(*dst).or_insert(0) += 1;
                            }
                            Lvalue::FieldAccess(_, _) | Lvalue::EnumFieldAccess(_, _, _) => {
                                has_call_or_field_write = true;
                            }
                        }
                        match rval {
                            Rvalue::ListSet(c, _, _) | Rvalue::MapSet(c, _, _) => {
                                mutated_colls.insert(*c);
                            }
                            Rvalue::GlobalCall(name, args) => {
                                has_call_or_field_write = true;
                                for a in args {
                                    mutated_colls.insert(*a);
                                }
                                let _ = name;
                            }
                            Rvalue::VirtualCall(_, obj, args) | Rvalue::Call(obj, args) => {
                                has_call_or_field_write = true;
                                mutated_colls.insert(*obj);
                                for a in args {
                                    mutated_colls.insert(*a);
                                }
                            }
                            Rvalue::BuiltinCall(name, args) => {
                                if !Self::is_readonly_len_builtin(name) {
                                    has_call_or_field_write = true;
                                    for a in args {
                                        mutated_colls.insert(*a);
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    Statement::Retain(lval) | Statement::Release(lval) => match lval {
                        Lvalue::Local(l)
                        | Lvalue::FieldAccess(l, _)
                        | Lvalue::EnumFieldAccess(l, _, _) => {
                            arc_locals.insert(*l);
                        }
                    },
                    Statement::GlobalWrite(_, _) => {
                        has_call_or_field_write = true;
                    }
                    Statement::BoxSet(cell, _) => {
                        mutated_colls.insert(*cell);
                        has_call_or_field_write = true;
                    }
                }
            }
        }

        // Propagate mutated collections across `Use` aliases in the body.
        loop {
            let mut added = false;
            for block in &body.blocks {
                for stmt in &block.statements {
                    if let Statement::Assign(Lvalue::Local(dst), Rvalue::Use(src)) = stmt {
                        if mutated_colls.contains(src) && mutated_colls.insert(*dst) {
                            added = true;
                        } else if mutated_colls.contains(dst) && mutated_colls.insert(*src) {
                            added = true;
                        }
                    }
                }
            }
            if !added {
                break;
            }
        }

        // Also ensure we never hoist a local defined more than once across the whole body
        // (or used as a phi-like variable across loop iterations).
        let mut total_defs: HashMap<Local, usize> = HashMap::new();
        for block in &body.blocks {
            for stmt in &block.statements {
                if let Statement::Assign(Lvalue::Local(dst), _) = stmt {
                    *total_defs.entry(*dst).or_insert(0) += 1;
                }
            }
        }

        // Scan the loop header (guaranteed to execute on every loop entry) for invariant statements.
        let mut hoisted_indices: Vec<usize> = Vec::new();
        let mut hoisted_locals: HashSet<Local> = HashSet::new();

        for (idx, stmt) in body.blocks[header].statements.iter().enumerate() {
            let Statement::Assign(Lvalue::Local(dst), rval) = stmt else {
                continue;
            };
            if total_defs.get(dst).copied().unwrap_or(0) != 1
                || loop_defs.get(dst).copied().unwrap_or(0) != 1
                || arc_locals.contains(dst)
            {
                continue;
            }
            if Self::is_hoistable_rvalue(
                rval,
                &loop_defs,
                &hoisted_locals,
                &mutated_colls,
                &arc_locals,
                has_call_or_field_write,
            ) {
                hoisted_indices.push(idx);
                hoisted_locals.insert(*dst);
            }
        }

        if hoisted_indices.is_empty() {
            return false;
        }

        // Extract hoisted statements from `header`.
        let hoisted_set: HashSet<usize> = hoisted_indices.iter().copied().collect();
        let mut hoisted_stmts = Vec::with_capacity(hoisted_indices.len());
        let mut new_header_stmts = Vec::with_capacity(body.blocks[header].statements.len());
        for (i, stmt) in body.blocks[header].statements.drain(..).enumerate() {
            if hoisted_set.contains(&i) {
                hoisted_stmts.push(stmt);
            } else {
                new_header_stmts.push(stmt);
            }
        }
        body.blocks[header].statements = new_header_stmts;

        // Create preheader block and redirect outside predecessors of `header` to it.
        let preheader_id = BasicBlockId(body.blocks.len() as u32);
        let header_id = BasicBlockId(header as u32);
        for (bi, block) in body.blocks.iter_mut().enumerate() {
            if loop_blocks.contains(&bi) {
                continue;
            }
            if let Some(term) = &mut block.terminator {
                match term {
                    Terminator::Goto(t) if *t == header_id => *t = preheader_id,
                    Terminator::Branch {
                        then_block,
                        else_block,
                        ..
                    } => {
                        if *then_block == header_id {
                            *then_block = preheader_id;
                        }
                        if *else_block == header_id {
                            *else_block = preheader_id;
                        }
                    }
                    _ => {}
                }
            }
        }

        body.blocks.push(BasicBlock {
            statements: hoisted_stmts,
            terminator: Some(Terminator::Goto(header_id)),
        });

        true
    }

    fn is_readonly_len_builtin(name: &str) -> bool {
        matches!(
            name,
            "pace_list_len" | "pace_map_len" | "pace_set_len" | "pace_string_len"
        )
    }

    fn is_invariant_operand(
        l: Local,
        loop_defs: &HashMap<Local, usize>,
        hoisted_locals: &HashSet<Local>,
    ) -> bool {
        !loop_defs.contains_key(&l) || hoisted_locals.contains(&l)
    }

    fn is_hoistable_rvalue(
        rval: &Rvalue,
        loop_defs: &HashMap<Local, usize>,
        hoisted_locals: &HashSet<Local>,
        mutated_colls: &HashSet<Local>,
        arc_locals: &HashSet<Local>,
        has_call_or_field_write: bool,
    ) -> bool {
        let inv = |l: Local| Self::is_invariant_operand(l, loop_defs, hoisted_locals);
        match rval {
            Rvalue::Constant(c) => !matches!(c, Constant::String(_)),
            Rvalue::UnaryOp(_, l)
            | Rvalue::OptionIsSome(l)
            | Rvalue::ResultIsOk(l)
            | Rvalue::EnumTag(l) => inv(*l) && !arc_locals.contains(l),
            Rvalue::BinaryOp(op, a, b) => {
                !matches!(op, BinaryOp::Div | BinaryOp::Mod)
                    && inv(*a)
                    && inv(*b)
                    && !arc_locals.contains(a)
                    && !arc_locals.contains(b)
            }
            Rvalue::BuiltinCall(name, args) if Self::is_readonly_len_builtin(name) => {
                !has_call_or_field_write
                    && args.len() == 1
                    && inv(args[0])
                    && !mutated_colls.contains(&args[0])
            }
            Rvalue::FieldAccess(obj, _) | Rvalue::OptionalFieldAccess(obj, _) => {
                !has_call_or_field_write && inv(*obj) && !mutated_colls.contains(obj)
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pace_ty::Ty;

    #[test]
    fn test_licm_hoists_invariant_list_len_out_of_loop_header() {
        // bb0 -> bb1 (header: len = pace_list_len(list); cond = idx < len; Branch(cond, bb2, bb3))
        // bb2 (body) -> Goto(bb1)
        // bb3 (exit) -> Return(idx)
        let mut body = MirBody {
            locals: vec![Ty::List(Box::new(Ty::Int)), Ty::Int, Ty::Int, Ty::Bool],
            blocks: vec![
                BasicBlock {
                    statements: vec![Statement::Assign(
                        Lvalue::Local(Local(1)),
                        Rvalue::Constant(Constant::Int("0".to_string())),
                    )],
                    terminator: Some(Terminator::Goto(BasicBlockId(1))),
                },
                BasicBlock {
                    statements: vec![
                        Statement::Assign(
                            Lvalue::Local(Local(2)),
                            Rvalue::BuiltinCall("pace_list_len".to_string(), vec![Local(0)]),
                        ),
                        Statement::Assign(
                            Lvalue::Local(Local(3)),
                            Rvalue::BinaryOp(BinaryOp::Lt, Local(1), Local(2)),
                        ),
                    ],
                    terminator: Some(Terminator::Branch {
                        cond: Local(3),
                        then_block: BasicBlockId(2),
                        else_block: BasicBlockId(3),
                    }),
                },
                BasicBlock {
                    statements: vec![],
                    terminator: Some(Terminator::Goto(BasicBlockId(1))),
                },
                BasicBlock {
                    statements: vec![],
                    terminator: Some(Terminator::Return(Local(1))),
                },
            ],
        };

        assert!(LicmOptimizer::optimize_body(&mut body));
        // `pace_list_len` should be hoisted out of bb1 into the newly created preheader (bb4),
        // and bb0 should jump to bb4.
        assert_eq!(body.blocks[0].terminator, Some(Terminator::Goto(BasicBlockId(4))));
        assert!(
            !body.blocks[1]
                .statements
                .iter()
                .any(|s| matches!(s, Statement::Assign(_, Rvalue::BuiltinCall(n, _)) if n == "pace_list_len"))
        );
        assert!(
            body.blocks[4]
                .statements
                .iter()
                .any(|s| matches!(s, Statement::Assign(_, Rvalue::BuiltinCall(n, _)) if n == "pace_list_len"))
        );
    }

    #[test]
    fn test_licm_does_not_hoist_len_when_list_mutated_in_loop() {
        let mut body = MirBody {
            locals: vec![
                Ty::List(Box::new(Ty::Int)),
                Ty::Int,
                Ty::Int,
                Ty::Bool,
                Ty::Void,
            ],
            blocks: vec![
                BasicBlock {
                    statements: vec![Statement::Assign(
                        Lvalue::Local(Local(1)),
                        Rvalue::Constant(Constant::Int("0".to_string())),
                    )],
                    terminator: Some(Terminator::Goto(BasicBlockId(1))),
                },
                BasicBlock {
                    statements: vec![
                        Statement::Assign(
                            Lvalue::Local(Local(2)),
                            Rvalue::BuiltinCall("pace_list_len".to_string(), vec![Local(0)]),
                        ),
                        Statement::Assign(
                            Lvalue::Local(Local(3)),
                            Rvalue::BinaryOp(BinaryOp::Lt, Local(1), Local(2)),
                        ),
                    ],
                    terminator: Some(Terminator::Branch {
                        cond: Local(3),
                        then_block: BasicBlockId(2),
                        else_block: BasicBlockId(3),
                    }),
                },
                BasicBlock {
                    statements: vec![Statement::Assign(
                        Lvalue::Local(Local(4)),
                        Rvalue::BuiltinCall("pace_list_push".to_string(), vec![Local(0), Local(1)]),
                    )],
                    terminator: Some(Terminator::Goto(BasicBlockId(1))),
                },
                BasicBlock {
                    statements: vec![],
                    terminator: Some(Terminator::Return(Local(1))),
                },
            ],
        };

        assert!(!LicmOptimizer::optimize_body(&mut body));
    }

    #[test]
    fn test_licm_does_not_hoist_len_when_loop_has_call_or_mutated_alias() {
        let mut body = MirBody {
            locals: vec![
                Ty::List(Box::new(Ty::Int)),
                Ty::List(Box::new(Ty::Int)),
                Ty::Int,
                Ty::Int,
                Ty::Bool,
                Ty::Void,
            ],
            blocks: vec![
                BasicBlock {
                    statements: vec![
                        Statement::Assign(Lvalue::Local(Local(1)), Rvalue::Use(Local(0))),
                        Statement::Assign(
                            Lvalue::Local(Local(2)),
                            Rvalue::Constant(Constant::Int("0".to_string())),
                        ),
                    ],
                    terminator: Some(Terminator::Goto(BasicBlockId(1))),
                },
                BasicBlock {
                    statements: vec![
                        Statement::Assign(
                            Lvalue::Local(Local(3)),
                            Rvalue::BuiltinCall("pace_list_len".to_string(), vec![Local(0)]),
                        ),
                        Statement::Assign(
                            Lvalue::Local(Local(4)),
                            Rvalue::BinaryOp(BinaryOp::Lt, Local(2), Local(3)),
                        ),
                    ],
                    terminator: Some(Terminator::Branch {
                        cond: Local(4),
                        then_block: BasicBlockId(2),
                        else_block: BasicBlockId(3),
                    }),
                },
                BasicBlock {
                    statements: vec![Statement::Assign(
                        Lvalue::Local(Local(5)),
                        Rvalue::GlobalCall("maybe_mutate".to_string(), vec![]),
                    )],
                    terminator: Some(Terminator::Goto(BasicBlockId(1))),
                },
                BasicBlock {
                    statements: vec![],
                    terminator: Some(Terminator::Return(Local(2))),
                },
            ],
        };

        assert!(!LicmOptimizer::optimize_body(&mut body));
    }
}
