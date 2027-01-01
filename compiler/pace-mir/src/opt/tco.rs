use pace_ty::Ty;

use crate::mir::{
    BasicBlockId, Local, Lvalue, MirFunction, MirProgram, Rvalue, Statement, Terminator,
};

/// Tail-Call Optimization (TCO): converts self-recursive tail calls in non-async,
/// non-closure functions with primitive parameters into `Goto(BasicBlockId(0))` loops.
pub struct TcoOptimizer;

impl Default for TcoOptimizer {
    fn default() -> Self {
        Self::new()
    }
}

impl TcoOptimizer {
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
        changed
    }

    pub fn optimize_function(func: &mut MirFunction) -> bool {
        if func.is_async || func.env_layout.is_some() || func.body.blocks.is_empty() {
            return false;
        }
        // Keep RC parameter ownership simple and sound: only optimize when all
        // parameters are non-RC primitives (`Int`, `Float`, `Bool`).
        let all_prim_params = func.params.iter().all(|p| {
            matches!(
                func.body.locals.get(p.0 as usize),
                Some(Ty::Int | Ty::Float | Ty::Bool)
            )
        });
        if !all_prim_params {
            return false;
        }

        let mut changed = false;
        let fn_name = func.name.clone();
        let params = func.params.clone();

        for bi in 0..func.body.blocks.len() {
            let Some(Terminator::Return(ret_local)) = func.body.blocks[bi].terminator else {
                continue;
            };

            let stmts = &func.body.blocks[bi].statements;
            // Walk backwards past trailing Release statements (scope cleanup).
            let mut idx = stmts.len();
            while idx > 0 {
                if let Statement::Release(Lvalue::Local(l)) = &stmts[idx - 1]
                    && *l != ret_local
                {
                    idx -= 1;
                } else {
                    break;
                }
            }
            if idx == 0 {
                continue;
            }

            // Allow an optional `ret_local = Use(call_dst)` right after the tail call.
            let mut call_dst_expected = ret_local;
            let mut call_stmt_idx = idx - 1;
            if let Statement::Assign(Lvalue::Local(dst), Rvalue::Use(src)) = &stmts[idx - 1]
                && *dst == ret_local
                && idx >= 2
            {
                call_dst_expected = *src;
                call_stmt_idx = idx - 2;
            }

            let Statement::Assign(Lvalue::Local(call_dst), Rvalue::GlobalCall(target, args)) =
                &stmts[call_stmt_idx]
            else {
                continue;
            };
            if *call_dst != call_dst_expected || target != &fn_name || args.len() != params.len() {
                continue;
            }

            let args_clone = args.clone();
            let trailing_releases: Vec<Statement> = stmts[idx..].to_vec();

            // Remove the tail call, optional copy, and trailing releases;
            // evaluate all arguments into fresh temporaries first (so swaps like f(b, a) work),
            // run any trailing releases, assign parameters, and jump to block 0.
            func.body.blocks[bi].statements.truncate(call_stmt_idx);

            let mut temps = Vec::with_capacity(args_clone.len());
            for (param, arg) in params.iter().zip(args_clone.iter()) {
                let param_ty = func.body.locals[param.0 as usize].clone();
                let tmp = Local(func.body.locals.len() as u32);
                func.body.locals.push(param_ty);
                func.body.blocks[bi]
                    .statements
                    .push(Statement::Assign(Lvalue::Local(tmp), Rvalue::Use(*arg)));
                temps.push(tmp);
            }

            func.body.blocks[bi].statements.extend(trailing_releases);

            for (param, tmp) in params.iter().zip(temps.iter()) {
                func.body.blocks[bi]
                    .statements
                    .push(Statement::Assign(Lvalue::Local(*param), Rvalue::Use(*tmp)));
            }
            func.body.blocks[bi].terminator = Some(Terminator::Goto(BasicBlockId(0)));
            changed = true;
        }

        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mir::{BasicBlock, MirBody};

    #[test]
    fn test_tco_converts_tail_recursive_call_with_swapped_args_to_goto_bb0() {
        let mut func = MirFunction {
            name: "swap_tail".to_string(),
            params: vec![Local(0), Local(1)],
            return_type: Ty::Int,
            is_async: false,
            is_actor_method: false,
            is_inline: false,
            env_layout: None,
            body: MirBody {
                locals: vec![Ty::Int, Ty::Int, Ty::Int],
                blocks: vec![BasicBlock {
                    statements: vec![Statement::Assign(
                        Lvalue::Local(Local(2)),
                        Rvalue::GlobalCall("swap_tail".to_string(), vec![Local(1), Local(0)]),
                    )],
                    terminator: Some(Terminator::Return(Local(2))),
                }],
            },
        };

        assert!(TcoOptimizer::optimize_function(&mut func));
        assert_eq!(
            func.body.blocks[0].terminator,
            Some(Terminator::Goto(BasicBlockId(0)))
        );
        // Should have 2 temp assignments (Local(3) = Local(1), Local(4) = Local(0))
        // followed by 2 param assignments (Local(0) = Local(3), Local(1) = Local(4)).
        assert_eq!(
            func.body.blocks[0].statements,
            vec![
                Statement::Assign(Lvalue::Local(Local(3)), Rvalue::Use(Local(1))),
                Statement::Assign(Lvalue::Local(Local(4)), Rvalue::Use(Local(0))),
                Statement::Assign(Lvalue::Local(Local(0)), Rvalue::Use(Local(3))),
                Statement::Assign(Lvalue::Local(Local(1)), Rvalue::Use(Local(4))),
            ]
        );
    }

    #[test]
    fn test_tco_skips_rc_parameter_functions() {
        let mut func = MirFunction {
            name: "walk_str".to_string(),
            params: vec![Local(0)],
            return_type: Ty::Int,
            is_async: false,
            is_actor_method: false,
            is_inline: false,
            env_layout: None,
            body: MirBody {
                locals: vec![Ty::String, Ty::Int],
                blocks: vec![BasicBlock {
                    statements: vec![Statement::Assign(
                        Lvalue::Local(Local(1)),
                        Rvalue::GlobalCall("walk_str".to_string(), vec![Local(0)]),
                    )],
                    terminator: Some(Terminator::Return(Local(1))),
                }],
            },
        };

        assert!(!TcoOptimizer::optimize_function(&mut func));
        assert_eq!(
            func.body.blocks[0].terminator,
            Some(Terminator::Return(Local(1)))
        );
    }
}
