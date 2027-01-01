use std::collections::HashMap;

use pace_ty::Ty;

use crate::mir::{
    BasicBlock, BasicBlockId, Constant, Local, Lvalue, MirBody, MirFunction, MirProgram, Rvalue,
    Statement, Terminator,
};

/// Inlines `@inline`-annotated small helper functions into callers at direct `GlobalCall` sites.
pub struct MirInliner;

const MAX_INLINE_STMTS: usize = 40;
const MAX_INLINE_BLOCKS: usize = 8;
const MAX_AUTO_INLINE_STMTS: usize = 10;
const MAX_AUTO_INLINE_BLOCKS: usize = 2;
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

    pub fn optimize_program(&self, program: &mut MirProgram) -> bool {
        let mut inline_candidates: HashMap<String, MirFunction> = HashMap::new();
        for func in &program.functions {
            if Self::is_eligible_callee(func) {
                inline_candidates.insert(func.name.clone(), func.clone());
            }
        }
        if inline_candidates.is_empty() {
            return false;
        }

        let mut changed = false;
        for func in &mut program.functions {
            if Self::inline_into_body(&func.name, &mut func.body, &inline_candidates) {
                changed = true;
            }
        }
        if Self::inline_into_body("pace_init", &mut program.main_body, &inline_candidates) {
            changed = true;
        }
        changed
    }

    fn is_eligible_callee(func: &MirFunction) -> bool {
        if func.is_async || func.env_layout.is_some() || func.body.blocks.is_empty() {
            return false;
        }
        let stmt_count: usize = func.body.blocks.iter().map(|b| b.statements.len()).sum();
        if func.is_inline {
            if func.body.blocks.len() > MAX_INLINE_BLOCKS || stmt_count > MAX_INLINE_STMTS {
                return false;
            }
        } else {
            if func.body.blocks.len() > MAX_AUTO_INLINE_BLOCKS || stmt_count > MAX_AUTO_INLINE_STMTS
            {
                return false;
            }
            // Reject loops (back-edges) in non-@inline helpers.
            for (idx, block) in func.body.blocks.iter().enumerate() {
                let has_back_edge = match block.terminator {
                    Some(Terminator::Goto(t)) => t.0 as usize <= idx,
                    Some(Terminator::Branch {
                        then_block,
                        else_block,
                        ..
                    }) => then_block.0 as usize <= idx || else_block.0 as usize <= idx,
                    _ => false,
                };
                if has_back_edge {
                    return false;
                }
            }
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
    ) -> bool {
        let mut changed = false;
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

            if !matches!(
                &body.blocks[bb_idx].statements[stmt_idx],
                Statement::Assign(_, Rvalue::GlobalCall(..))
            ) {
                bb_idx += 1;
                continue;
            }
            let Statement::Assign(call_lval, Rvalue::GlobalCall(callee_name, args)) =
                body.blocks[bb_idx].statements.remove(stmt_idx)
            else {
                bb_idx += 1;
                continue;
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
            // Zero-initialize non-param pointer/RC locals at the inlined entry so
            // loop-inlined functions don't read or double-free stale pointers from
            // a previous iteration.
            for (idx, ty) in callee.body.locals.iter().enumerate() {
                let orig_local = Local(idx as u32);
                if !callee.params.contains(&orig_local) && Self::is_nullable_rc_ty(ty) {
                    body.blocks[bb_idx].statements.push(Statement::Assign(
                        Lvalue::Local(Local(idx as u32 + local_offset)),
                        Rvalue::Constant(Constant::Int("0".to_string())),
                    ));
                }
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
            changed = true;
            bb_idx += 1;
        }
        changed
    }

    fn is_nullable_rc_ty(ty: &Ty) -> bool {
        match ty {
            Ty::String
            | Ty::Class(_)
            | Ty::Actor(_)
            | Ty::Function(_, _)
            | Ty::Closure(_, _)
            | Ty::List(_)
            | Ty::Map(_, _)
            | Ty::Set(_)
            | Ty::StringBuilder
            | Ty::Bytes
            | Ty::Any
            | Ty::Future(_)
            | Ty::Weak(_)
            | Ty::Ptr(_) => true,
            Ty::Optional(inner) => matches!(**inner, Ty::Void) || Self::is_nullable_rc_ty(inner),
            _ => false,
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
                Statement::Line(_) => {}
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
            | Rvalue::MapNewWithCap(_, _, l)
            | Rvalue::BoxNew(l)
            | Rvalue::StackBoxNew(l)
            | Rvalue::BoxAny(l)
            | Rvalue::UnboxAny(l, _)
            | Rvalue::AnyIs(l, _)
            | Rvalue::AnyAsOpt(l, _)
            | Rvalue::MakeDynTrait(l, _, _)
            | Rvalue::BoxGet(l, _) => s(l),
            Rvalue::BinaryOp(_, a, b)
            | Rvalue::ListGet(a, b)
            | Rvalue::ArrayGet(a, b, _)
            | Rvalue::MapGet(a, b) => {
                s(a);
                s(b);
            }
            Rvalue::ListSet(a, b, c) | Rvalue::ArraySet(a, b, c, _) | Rvalue::MapSet(a, b, c) => {
                s(a);
                s(b);
                s(c);
            }
            Rvalue::Call(f, args)
            | Rvalue::VirtualCall(_, f, args)
            | Rvalue::DynCall(_, _, f, args) => {
                s(f);
                for a in args {
                    s(a);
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
                    s(a);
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
            | Rvalue::AddrOf(l) => s(l),
            Rvalue::PtrWrite(a, b, _) | Rvalue::PtrOffset(a, b, _) => {
                s(a);
                s(b);
            }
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
            is_actor_method: false,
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
            is_actor_method: false,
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
            extern_functions: vec![],
            link_libs: vec![],
            extern_consts: vec![],
            functions: vec![add_one, main_fn],
            main_body: MirBody {
                blocks: vec![],
                locals: vec![],
            },
            struct_defs: HashMap::new(),
            class_defs: HashMap::new(),
            actor_defs: Default::default(),
            class_parents: Default::default(),
            class_vtables: HashMap::new(),
            trait_vtables: HashMap::new(),
            trait_impls: Vec::new(),
            enum_defs: HashMap::new(),
            type_layouts: Default::default(),
            global_vars: vec![],
            function_modules: std::collections::HashMap::new(),
            function_spans: std::collections::HashMap::new(),
            thread_local_locals: std::collections::HashMap::new(),
        };

        MirInliner::new().optimize_program(&mut prog);
        let main_after = prog.functions.iter().find(|f| f.name == "main").unwrap();
        let has_global_call = main_after.body.blocks.iter().any(|b| {
            b.statements.iter().any(
                |s| matches!(s, Statement::Assign(_, Rvalue::GlobalCall(n, _)) if n == "addOne"),
            )
        });
        assert!(!has_global_call, "expected addOne call to be inlined");
    }

    #[test]
    fn test_inlines_across_then_and_else_branches() {
        let helper = MirFunction {
            name: "inc".to_string(),
            params: vec![Local(0)],
            return_type: Ty::Int,
            is_async: false,
            is_actor_method: false,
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
        // main: bb0 branches to bb1 (then) or bb2 (else); both call `inc`.
        let main_fn = MirFunction {
            name: "main".to_string(),
            params: vec![Local(0)],
            return_type: Ty::Int,
            is_async: false,
            is_actor_method: false,
            is_inline: false,
            env_layout: None,
            body: MirBody {
                locals: vec![Ty::Bool, Ty::Int, Ty::Int],
                blocks: vec![
                    BasicBlock {
                        statements: vec![Statement::Assign(
                            Lvalue::Local(Local(1)),
                            Rvalue::Constant(crate::mir::Constant::Int("5".to_string())),
                        )],
                        terminator: Some(Terminator::Branch {
                            cond: Local(0),
                            then_block: BasicBlockId(1),
                            else_block: BasicBlockId(2),
                        }),
                    },
                    BasicBlock {
                        statements: vec![Statement::Assign(
                            Lvalue::Local(Local(2)),
                            Rvalue::GlobalCall("inc".to_string(), vec![Local(1)]),
                        )],
                        terminator: Some(Terminator::Return(Local(2))),
                    },
                    BasicBlock {
                        statements: vec![Statement::Assign(
                            Lvalue::Local(Local(2)),
                            Rvalue::GlobalCall("inc".to_string(), vec![Local(1)]),
                        )],
                        terminator: Some(Terminator::Return(Local(2))),
                    },
                ],
            },
        };
        let mut prog = MirProgram {
            extern_functions: vec![],
            link_libs: vec![],
            extern_consts: vec![],
            functions: vec![helper, main_fn],
            main_body: MirBody {
                blocks: vec![],
                locals: vec![],
            },
            struct_defs: HashMap::new(),
            class_defs: HashMap::new(),
            actor_defs: Default::default(),
            class_parents: Default::default(),
            class_vtables: HashMap::new(),
            trait_vtables: HashMap::new(),
            trait_impls: Vec::new(),
            enum_defs: HashMap::new(),
            type_layouts: Default::default(),
            global_vars: vec![],
            function_modules: std::collections::HashMap::new(),
            function_spans: std::collections::HashMap::new(),
            thread_local_locals: std::collections::HashMap::new(),
        };

        assert!(MirInliner::new().optimize_program(&mut prog));
        let main_after = prog.functions.iter().find(|f| f.name == "main").unwrap();
        let remaining_calls = main_after
            .body
            .blocks
            .iter()
            .flat_map(|b| &b.statements)
            .filter(|s| matches!(s, Statement::Assign(_, Rvalue::GlobalCall(n, _)) if n == "inc"))
            .count();
        assert_eq!(
            remaining_calls, 0,
            "expected both then and else calls to be inlined"
        );
    }

    #[test]
    fn test_auto_inlines_small_non_annotated_helper_but_skips_loop() {
        let small_helper = MirFunction {
            name: "small".to_string(),
            params: vec![Local(0)],
            return_type: Ty::Int,
            is_async: false,
            is_actor_method: false,
            is_inline: false,
            env_layout: None,
            body: MirBody {
                locals: vec![Ty::Int],
                blocks: vec![BasicBlock {
                    statements: vec![],
                    terminator: Some(Terminator::Return(Local(0))),
                }],
            },
        };
        let loop_fn = MirFunction {
            name: "loopy".to_string(),
            params: vec![Local(0)],
            return_type: Ty::Int,
            is_async: false,
            is_actor_method: false,
            is_inline: false,
            env_layout: None,
            body: MirBody {
                locals: vec![Ty::Int],
                blocks: vec![BasicBlock {
                    statements: vec![],
                    terminator: Some(Terminator::Goto(BasicBlockId(0))),
                }],
            },
        };
        let main_fn = MirFunction {
            name: "main".to_string(),
            params: vec![],
            return_type: Ty::Int,
            is_async: false,
            is_actor_method: false,
            is_inline: false,
            env_layout: None,
            body: MirBody {
                locals: vec![Ty::Int, Ty::Int, Ty::Int],
                blocks: vec![BasicBlock {
                    statements: vec![
                        Statement::Assign(
                            Lvalue::Local(Local(0)),
                            Rvalue::Constant(crate::mir::Constant::Int("7".to_string())),
                        ),
                        Statement::Assign(
                            Lvalue::Local(Local(1)),
                            Rvalue::GlobalCall("small".to_string(), vec![Local(0)]),
                        ),
                        Statement::Assign(
                            Lvalue::Local(Local(2)),
                            Rvalue::GlobalCall("loopy".to_string(), vec![Local(1)]),
                        ),
                    ],
                    terminator: Some(Terminator::Return(Local(2))),
                }],
            },
        };
        let mut prog = MirProgram {
            extern_functions: vec![],
            link_libs: vec![],
            extern_consts: vec![],
            functions: vec![small_helper, loop_fn, main_fn],
            main_body: MirBody {
                blocks: vec![],
                locals: vec![],
            },
            struct_defs: HashMap::new(),
            class_defs: HashMap::new(),
            actor_defs: Default::default(),
            class_parents: Default::default(),
            class_vtables: HashMap::new(),
            trait_vtables: HashMap::new(),
            trait_impls: Vec::new(),
            enum_defs: HashMap::new(),
            type_layouts: Default::default(),
            global_vars: vec![],
            function_modules: std::collections::HashMap::new(),
            function_spans: std::collections::HashMap::new(),
            thread_local_locals: std::collections::HashMap::new(),
        };

        assert!(MirInliner::new().optimize_program(&mut prog));
        let main_after = prog.functions.iter().find(|f| f.name == "main").unwrap();
        let has_small = main_after.body.blocks.iter().any(|b| {
            b.statements.iter().any(
                |s| matches!(s, Statement::Assign(_, Rvalue::GlobalCall(n, _)) if n == "small"),
            )
        });
        let has_loopy = main_after.body.blocks.iter().any(|b| {
            b.statements.iter().any(
                |s| matches!(s, Statement::Assign(_, Rvalue::GlobalCall(n, _)) if n == "loopy"),
            )
        });
        assert!(!has_small, "small non-@inline helper should be inlined");
        assert!(
            has_loopy,
            "looping non-@inline function should not be inlined"
        );
    }

    #[test]
    fn test_inliner_zero_initializes_rc_locals_for_loop_safety() {
        let helper = MirFunction {
            name: "make_opt".to_string(),
            params: vec![Local(0)],
            return_type: Ty::Void,
            is_async: false,
            is_actor_method: false,
            is_inline: true,
            env_layout: None,
            body: MirBody {
                locals: vec![Ty::Bool, Ty::String],
                blocks: vec![BasicBlock {
                    statements: vec![Statement::Release(Lvalue::Local(Local(1)))],
                    terminator: Some(Terminator::Return(Local(0))),
                }],
            },
        };
        let main_fn = MirFunction {
            name: "main".to_string(),
            params: vec![Local(0)],
            return_type: Ty::Int,
            is_async: false,
            is_actor_method: false,
            is_inline: false,
            env_layout: None,
            body: MirBody {
                locals: vec![Ty::Bool, Ty::Int, Ty::Int],
                blocks: vec![BasicBlock {
                    statements: vec![
                        Statement::Assign(
                            Lvalue::Local(Local(1)),
                            Rvalue::GlobalCall("make_opt".to_string(), vec![Local(0)]),
                        ),
                        Statement::Assign(
                            Lvalue::Local(Local(2)),
                            Rvalue::Constant(Constant::Int("0".to_string())),
                        ),
                    ],
                    terminator: Some(Terminator::Return(Local(2))),
                }],
            },
        };
        let mut prog = MirProgram {
            extern_functions: vec![],
            link_libs: vec![],
            extern_consts: vec![],
            functions: vec![helper, main_fn],
            main_body: MirBody {
                blocks: vec![],
                locals: vec![],
            },
            struct_defs: HashMap::new(),
            class_defs: HashMap::new(),
            actor_defs: Default::default(),
            class_parents: Default::default(),
            class_vtables: HashMap::new(),
            trait_vtables: HashMap::new(),
            trait_impls: Vec::new(),
            enum_defs: HashMap::new(),
            type_layouts: Default::default(),
            global_vars: vec![],
            function_modules: std::collections::HashMap::new(),
            function_spans: std::collections::HashMap::new(),
            thread_local_locals: std::collections::HashMap::new(),
        };

        assert!(MirInliner::new().optimize_program(&mut prog));
        let main_after = prog.functions.iter().find(|f| f.name == "main").unwrap();
        // The inlined non-param Ty::String local (Local(4)) must be zero-initialized before jumping to the inlined body.
        assert!(main_after.body.blocks[0].statements.iter().any(|s| matches!(
            s,
            Statement::Assign(Lvalue::Local(Local(4)), Rvalue::Constant(Constant::Int(v))) if v == "0"
        )));
    }
}
