use std::collections::HashMap;

use pace_ty::Ty;

use crate::mir::{
    BasicBlock, BasicBlockId, Local, Lvalue, MirBody, MirFunction, MirProgram, Rvalue, Statement,
    Terminator,
};

/// Inlines `@inline`-annotated small helper functions into callers at direct `GlobalCall` sites.
pub struct MirInliner;

const MAX_INLINE_STMTS: usize = 40;
const MAX_INLINE_BLOCKS: usize = 8;
const MAX_EXPANSIONS_PER_BODY: usize = 16;

impl Default for MirInliner {
    fn default() -> Self {
        Self::new()
    }
}

impl MirInliner {
    pub fn new() -> Self {
        Self
    }

    pub fn optimize_program(&self, program: &mut MirProgram) {
        let mut inline_candidates: HashMap<String, MirFunction> = HashMap::new();
        for func in &program.functions {
            if Self::is_eligible_callee(func) {
                inline_candidates.insert(func.name.clone(), func.clone());
            }
        }
        if inline_candidates.is_empty() {
            return;
        }

        for func in &mut program.functions {
            Self::inline_into_body(&func.name, &mut func.body, &inline_candidates);
        }
        Self::inline_into_body("pace_init", &mut program.main_body, &inline_candidates);
    }

    fn is_eligible_callee(func: &MirFunction) -> bool {
        if !func.is_inline || func.is_async || func.env_layout.is_some() {
            return false;
        }
        if func.body.blocks.is_empty() || func.body.blocks.len() > MAX_INLINE_BLOCKS {
            return false;
        }
        let stmt_count: usize = func.body.blocks.iter().map(|b| b.statements.len()).sum();
        if stmt_count > MAX_INLINE_STMTS {
            return false;
        }
        // Reject direct self-recursion.
        for block in &func.body.blocks {
            for stmt in &block.statements {
                if let Statement::Assign(_, Rvalue::GlobalCall(target, _)) = stmt
                    && target == &func.name
                {
                    return false;
                }
            }
        }
        true
    }

    fn inline_into_body(
        caller_name: &str,
        body: &mut MirBody,
        candidates: &HashMap<String, MirFunction>,
    ) {
        let mut expansions = 0usize;
        let mut bb_idx = 0usize;
        while bb_idx < body.blocks.len() && expansions < MAX_EXPANSIONS_PER_BODY {
            let call_pos = body.blocks[bb_idx].statements.iter().position(|stmt| {
                matches!(
                    stmt,
                    Statement::Assign(_, Rvalue::GlobalCall(target, args))
                        if target != caller_name
                            && candidates
                                .get(target)
                                .is_some_and(|c| c.params.len() == args.len())
                )
            });

            let Some(stmt_idx) = call_pos else {
                bb_idx += 1;
                continue;
            };

            let Statement::Assign(call_lval, Rvalue::GlobalCall(callee_name, args)) =
                body.blocks[bb_idx].statements.remove(stmt_idx)
            else {
                unreachable!();
            };
            let callee = &candidates[&callee_name];

            let local_offset = body.locals.len() as u32;
            let block_offset = body.blocks.len() as u32;
            let cont_bb = BasicBlockId(block_offset + callee.body.blocks.len() as u32);

            body.locals.extend(callee.body.locals.iter().cloned());

            let tail_stmts = body.blocks[bb_idx].statements.split_off(stmt_idx);
            let orig_term = body.blocks[bb_idx].terminator.take();

            for (param_local, arg_local) in callee.params.iter().zip(args.iter()) {
                let mapped_param = Local(param_local.0 + local_offset);
                body.blocks[bb_idx].statements.push(Statement::Assign(
                    Lvalue::Local(mapped_param),
                    Rvalue::Use(*arg_local),
                ));
            }
            body.blocks[bb_idx].terminator = Some(Terminator::Goto(BasicBlockId(block_offset)));

            for callee_block in &callee.body.blocks {
                let mut cloned = callee_block.clone();
                Self::shift_block(&mut cloned, local_offset, block_offset);
                if let Some(Terminator::Return(ret_local)) = cloned.terminator {
                    if !matches!(callee.return_type, Ty::Void) {
                        cloned
                            .statements
                            .push(Statement::Assign(call_lval.clone(), Rvalue::Use(ret_local)));
                    }
                    cloned.terminator = Some(Terminator::Goto(cont_bb));
                }
                body.blocks.push(cloned);
            }

            body.blocks.push(BasicBlock {
                statements: tail_stmts,
                terminator: orig_term,
            });

            expansions += 1;
            bb_idx = cont_bb.0 as usize;
        }
    }

    fn shift_block(block: &mut BasicBlock, local_offset: u32, block_offset: u32) {
        let shift_l = |l: &mut Local| l.0 += local_offset;
        let shift_bb = |b: &mut BasicBlockId| b.0 += block_offset;
        let shift_lval = |lv: &mut Lvalue| match lv {
            Lvalue::Local(l) | Lvalue::FieldAccess(l, _) | Lvalue::EnumFieldAccess(l, _, _) => {
                shift_l(l)
            }
        };

        for stmt in &mut block.statements {
            match stmt {
                Statement::Assign(lval, rval) => {
                    shift_lval(lval);
                    Self::shift_rvalue(rval, local_offset);
                }
                Statement::Retain(lval) | Statement::Release(lval) => shift_lval(lval),
                Statement::GlobalWrite(_, l) => shift_l(l),
                Statement::BoxSet(c, v) => {
                    shift_l(c);
                    shift_l(v);
                }
            }
        }
        if let Some(term) = &mut block.terminator {
            match term {
                Terminator::Return(l) => shift_l(l),
                Terminator::Goto(b) => shift_bb(b),
                Terminator::Branch {
                    cond,
                    then_block,
                    else_block,
                } => {
                    shift_l(cond);
                    shift_bb(then_block);
                    shift_bb(else_block);
                }
            }
        }
    }

    fn shift_rvalue(rval: &mut Rvalue, offset: u32) {
        let s = |l: &mut Local| l.0 += offset;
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
            | Rvalue::BoxGet(l, _) => s(l),
            Rvalue::BinaryOp(_, a, b) | Rvalue::ListGet(a, b) | Rvalue::MapGet(a, b) => {
                s(a);
                s(b);
            }
            Rvalue::ListSet(a, b, c) | Rvalue::MapSet(a, b, c) => {
                s(a);
                s(b);
                s(c);
            }
            Rvalue::Call(f, args) | Rvalue::VirtualCall(_, f, args) => {
                s(f);
                for a in args {
                    s(a);
                }
            }
            Rvalue::BuiltinCall(_, args)
            | Rvalue::GlobalCall(_, args)
            | Rvalue::Instantiate(_, args)
            | Rvalue::StackInstantiate(_, args)
            | Rvalue::InstantiateEnum(_, _, args)
            | Rvalue::MakeClosure(_, args) => {
                for a in args {
                    s(a);
                }
            }
            Rvalue::Constant(_) | Rvalue::GlobalRead(_) | Rvalue::MapNew(_, _) | Rvalue::SetNew(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pace_ast::BinaryOp;

    #[test]
    fn test_inlines_annotated_helper_into_main() {
        let add_one = MirFunction {
            name: "addOne".to_string(),
            params: vec![Local(0)],
            return_type: Ty::Int,
            is_async: false,
            is_inline: true,
            env_layout: None,
            body: MirBody {
                locals: vec![Ty::Int, Ty::Int, Ty::Int],
                blocks: vec![BasicBlock {
                    statements: vec![
                        Statement::Assign(
                            Lvalue::Local(Local(1)),
                            Rvalue::Constant(crate::mir::Constant::Int("1".to_string())),
                        ),
                        Statement::Assign(
                            Lvalue::Local(Local(2)),
                            Rvalue::BinaryOp(BinaryOp::Add, Local(0), Local(1)),
                        ),
                    ],
                    terminator: Some(Terminator::Return(Local(2))),
                }],
            },
        };
        let main_fn = MirFunction {
            name: "main".to_string(),
            params: vec![],
            return_type: Ty::Int,
            is_async: false,
            is_inline: false,
            env_layout: None,
            body: MirBody {
                locals: vec![Ty::Int, Ty::Int],
                blocks: vec![BasicBlock {
                    statements: vec![
                        Statement::Assign(
                            Lvalue::Local(Local(0)),
                            Rvalue::Constant(crate::mir::Constant::Int("10".to_string())),
                        ),
                        Statement::Assign(
                            Lvalue::Local(Local(1)),
                            Rvalue::GlobalCall("addOne".to_string(), vec![Local(0)]),
                        ),
                    ],
                    terminator: Some(Terminator::Return(Local(1))),
                }],
            },
        };
        let mut prog = MirProgram {
            functions: vec![add_one, main_fn],
            main_body: MirBody {
                blocks: vec![],
                locals: vec![],
            },
            struct_defs: HashMap::new(),
            class_defs: HashMap::new(),
            actor_defs: Default::default(),
            class_vtables: HashMap::new(),
            enum_defs: HashMap::new(),
            global_vars: vec![],
        };

        MirInliner::new().optimize_program(&mut prog);
        let main_after = prog.functions.iter().find(|f| f.name == "main").unwrap();
        let has_global_call = main_after.body.blocks.iter().any(|b| {
            b.statements
                .iter()
                .any(|s| matches!(s, Statement::Assign(_, Rvalue::GlobalCall(n, _)) if n == "addOne"))
        });
        assert!(!has_global_call, "expected addOne call to be inlined");
    }
}
