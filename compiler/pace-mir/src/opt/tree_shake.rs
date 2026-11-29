use std::collections::{HashMap, HashSet, VecDeque};

use pace_hir::HirId;
use pace_ty::Ty;

use crate::mir::{MirBody, MirFunction, MirProgram, Rvalue, Statement};

/// Prunes unreachable `MirFunction`s and unreferenced class/vtable definitions
/// starting from `main_body` and `main` before C code generation.
pub struct TreeShaker;

impl Default for TreeShaker {
    fn default() -> Self {
        Self::new()
    }
}

impl TreeShaker {
    pub fn new() -> Self {
        Self
    }

    pub fn optimize_program(&self, program: &mut MirProgram) {
        let fn_map: HashMap<&str, &MirFunction> = program
            .functions
            .iter()
            .map(|f| (f.name.as_str(), f))
            .collect();

        let mut reachable_fns: HashSet<String> = HashSet::new();
        let mut fn_queue: VecDeque<String> = VecDeque::new();
        let mut reachable_types: HashSet<HirId> = HashSet::new();
        let mut type_queue: VecDeque<HirId> = VecDeque::new();

        let enqueue_fn = |name: &str, rf: &mut HashSet<String>, q: &mut VecDeque<String>| {
            if fn_map.contains_key(name) && rf.insert(name.to_string()) {
                q.push_back(name.to_string());
            }
        };
        let mut enqueue_ty_id = |id: HirId, rt: &mut HashSet<HirId>, tq: &mut VecDeque<HirId>| {
            if rt.insert(id) {
                tq.push_back(id);
            }
        };

        for (_, ty) in &program.global_vars {
            Self::collect_ty_ids(ty, &mut reachable_types, &mut type_queue);
        }
        Self::scan_body(
            &program.main_body,
            &mut reachable_fns,
            &mut fn_queue,
            &fn_map,
            &mut reachable_types,
            &mut type_queue,
        );
        if fn_map.contains_key("main") {
            enqueue_fn("main", &mut reachable_fns, &mut fn_queue);
        }

        while !fn_queue.is_empty() || !type_queue.is_empty() {
            while let Some(fn_name) = fn_queue.pop_front() {
                if let Some(func) = fn_map.get(fn_name.as_str()) {
                    Self::collect_ty_ids(&func.return_type, &mut reachable_types, &mut type_queue);
                    Self::scan_body(
                        &func.body,
                        &mut reachable_fns,
                        &mut fn_queue,
                        &fn_map,
                        &mut reachable_types,
                        &mut type_queue,
                    );
                }
            }
            while let Some(tid) = type_queue.pop_front() {
                if let Some(fields) = program.struct_defs.get(&tid) {
                    for f in fields {
                        Self::collect_ty_ids(&f.ty, &mut reachable_types, &mut type_queue);
                    }
                }
                if let Some(fields) = program.class_defs.get(&tid) {
                    for f in fields {
                        Self::collect_ty_ids(&f.ty, &mut reachable_types, &mut type_queue);
                    }
                }
                if let Some(variants) = program.enum_defs.get(&tid) {
                    for (_, vfields) in variants {
                        if let Some(fs) = vfields {
                            for (_, fty) in fs {
                                Self::collect_ty_ids(fty, &mut reachable_types, &mut type_queue);
                            }
                        }
                    }
                }
                if let Some(vt) = program.class_vtables.get(&tid) {
                    for entry in vt {
                        Self::collect_ty_ids(&entry.ty, &mut reachable_types, &mut type_queue);
                        enqueue_fn(&entry.mangled_name, &mut reachable_fns, &mut fn_queue);
                    }
                }
                // Keep actor metadata IDs consistent if already added.
                let _ = &mut enqueue_ty_id;
            }
        }

        program.functions.retain(|f| reachable_fns.contains(&f.name));
        program.class_vtables.retain(|id, _| reachable_types.contains(id));
        program.class_defs.retain(|id, _| reachable_types.contains(id));
        program.actor_defs.retain(|id| reachable_types.contains(id));
    }

    fn scan_body(
        body: &MirBody,
        reachable_fns: &mut HashSet<String>,
        fn_queue: &mut VecDeque<String>,
        fn_map: &HashMap<&str, &MirFunction>,
        reachable_types: &mut HashSet<HirId>,
        type_queue: &mut VecDeque<HirId>,
    ) {
        for ty in &body.locals {
            Self::collect_ty_ids(ty, reachable_types, type_queue);
        }
        for block in &body.blocks {
            for stmt in &block.statements {
                if let Statement::Assign(_, rval) = stmt {
                    match rval {
                        Rvalue::GlobalCall(name, _) | Rvalue::MakeClosure(name, _) => {
                            if fn_map.contains_key(name.as_str())
                                && reachable_fns.insert(name.clone())
                            {
                                fn_queue.push_back(name.clone());
                            }
                        }
                        Rvalue::Instantiate(ty, _)
                        | Rvalue::StackInstantiate(ty, _)
                        | Rvalue::ListNew(ty, _)
                        | Rvalue::SetNew(ty)
                        | Rvalue::BoxGet(_, ty) => {
                            Self::collect_ty_ids(ty, reachable_types, type_queue);
                        }
                        Rvalue::MapNew(k, v) => {
                            Self::collect_ty_ids(k, reachable_types, type_queue);
                            Self::collect_ty_ids(v, reachable_types, type_queue);
                        }
                        Rvalue::InstantiateEnum(id, _, _) => {
                            if reachable_types.insert(*id) {
                                type_queue.push_back(*id);
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    fn collect_ty_ids(ty: &Ty, out: &mut HashSet<HirId>, queue: &mut VecDeque<HirId>) {
        match ty {
            Ty::Struct(id) | Ty::Class(id) | Ty::Actor(id) | Ty::Enum(id) => {
                if out.insert(*id) {
                    queue.push_back(*id);
                }
            }
            Ty::Optional(inner) | Ty::List(inner) | Ty::Set(inner) | Ty::Future(inner) => {
                Self::collect_ty_ids(inner, out, queue);
            }
            Ty::Map(k, v) | Ty::Result(k, v) => {
                Self::collect_ty_ids(k, out, queue);
                Self::collect_ty_ids(v, out, queue);
            }
            Ty::Function(params, ret) | Ty::Closure(params, ret) => {
                for p in params {
                    Self::collect_ty_ids(p, out, queue);
                }
                Self::collect_ty_ids(ret, out, queue);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mir::{BasicBlock, Constant, Local, Lvalue, Terminator};

    #[test]
    fn test_tree_shaker_removes_unreachable_functions() {
        let mk_fn = |name: &str| MirFunction {
            name: name.to_string(),
            params: vec![],
            return_type: Ty::Int,
            is_async: false,
            is_inline: false,
            env_layout: None,
            body: MirBody {
                locals: vec![Ty::Int],
                blocks: vec![BasicBlock {
                    statements: vec![Statement::Assign(
                        Lvalue::Local(Local(0)),
                        Rvalue::Constant(Constant::Int("1".to_string())),
                    )],
                    terminator: Some(Terminator::Return(Local(0))),
                }],
            },
        };
        let mut main_fn = mk_fn("main");
        main_fn.body.blocks[0].statements.push(Statement::Assign(
            Lvalue::Local(Local(0)),
            Rvalue::GlobalCall("used_helper".to_string(), vec![]),
        ));

        let mut prog = MirProgram {
            functions: vec![main_fn, mk_fn("used_helper"), mk_fn("unused_helper")],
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

        TreeShaker::new().optimize_program(&mut prog);
        let names: Vec<_> = prog.functions.iter().map(|f| f.name.as_str()).collect();
        assert!(names.contains(&"main"));
        assert!(names.contains(&"used_helper"));
        assert!(!names.contains(&"unused_helper"));
    }
}
