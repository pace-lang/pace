pub mod arc_peephole;
pub mod branch_simp;
pub mod constant_fold;
pub mod copy_prop;
pub mod dce;
pub mod dse;
pub mod escape_analysis;
pub mod inliner;
pub mod licm;
pub mod tco;
pub mod tree_shake;

pub use arc_peephole::ArcPeephole;
pub use branch_simp::BranchSimplifier;
pub use constant_fold::ConstantFolder;
pub use copy_prop::CopyPropagator;
pub use dce::{DceOptimizer, Devirtualizer};
pub use dse::DseOptimizer;
pub use escape_analysis::EscapeAnalyzer;
pub use inliner::MirInliner;
pub use licm::LicmOptimizer;
pub use tco::TcoOptimizer;
pub use tree_shake::TreeShaker;

const MAX_OUTER_OPT_ROUNDS: usize = 4;
const MAX_INNER_OPT_ROUNDS: usize = 4;

/// Runs `TreeShaker` first to prune unreachable stdlib code, then all MIR optimization passes
/// to a bounded fixed point, followed by `TcoOptimizer` and a final `TreeShaker` pass.
pub fn optimize_program(program: &mut crate::mir::MirProgram) {
    TreeShaker::new().optimize_program(program);

    let devirt = Devirtualizer::new();
    let inliner = MirInliner::new();
    let mut folder = ConstantFolder::new();
    let copy_prop = CopyPropagator::new();
    let branch_simp = BranchSimplifier::new();
    let licm = LicmOptimizer::new();
    let escape = EscapeAnalyzer::new();
    let arc_peephole = ArcPeephole::new();
    let dse = DseOptimizer::new();
    let dce = DceOptimizer::new();

    for _ in 0..MAX_OUTER_OPT_ROUNDS {
        let mut changed = false;
        changed |= devirt.optimize_program(program);
        changed |= inliner.optimize_program(program);

        for _ in 0..MAX_INNER_OPT_ROUNDS {
            let mut inner_changed = false;
            inner_changed |= folder.optimize_program(program);
            inner_changed |= copy_prop.optimize_program(program);
            inner_changed |= branch_simp.optimize_program(program);
            if !inner_changed {
                break;
            }
            changed = true;
        }

        changed |= licm.optimize_program(program);
        changed |= escape.optimize_program(program);
        changed |= arc_peephole.optimize_program(program);
        changed |= dse.optimize_program(program);
        changed |= dce.optimize_program(program);

        if !changed {
            break;
        }
    }

    TcoOptimizer::new().optimize_program(program);
    TreeShaker::new().optimize_program(program);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mir::{
        BasicBlock, BasicBlockId, Constant, Local, Lvalue, MirBody, MirFunction, MirProgram,
        Rvalue, Statement, Terminator,
    };
    use pace_ast::BinaryOp;
    use pace_ty::Ty;
    use std::collections::HashMap;

    #[test]
    fn test_fixed_point_optimize_program_converges() {
        let helper = MirFunction {
            name: "always_true".to_string(),
            params: vec![],
            return_type: Ty::Bool,
            is_async: false,
            is_actor_method: false,
            is_inline: false,
            env_layout: None,
            body: MirBody {
                locals: vec![Ty::Bool],
                blocks: vec![BasicBlock {
                    statements: vec![Statement::Assign(
                        Lvalue::Local(Local(0)),
                        Rvalue::Constant(Constant::Bool(true)),
                    )],
                    terminator: Some(Terminator::Return(Local(0))),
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
                locals: vec![Ty::Bool, Ty::Int, Ty::Int],
                blocks: vec![
                    BasicBlock {
                        statements: vec![Statement::Assign(
                            Lvalue::Local(Local(0)),
                            Rvalue::GlobalCall("always_true".to_string(), vec![]),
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
                            Rvalue::Constant(Constant::Int("1".to_string())),
                        )],
                        terminator: Some(Terminator::Return(Local(1))),
                    },
                    BasicBlock {
                        statements: vec![Statement::Assign(
                            Lvalue::Local(Local(2)),
                            Rvalue::BinaryOp(BinaryOp::Add, Local(1), Local(1)),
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

        optimize_program(&mut prog);
        // `always_true` should be inlined and then pruned by TreeShaker, and dead `else` block removed.
        assert_eq!(prog.functions.len(), 1);
        assert_eq!(prog.functions[0].name, "main");
        assert_eq!(prog.functions[0].body.blocks.len(), 1);
    }
}
