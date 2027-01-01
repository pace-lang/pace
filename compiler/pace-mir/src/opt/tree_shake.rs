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

    pub fn optimize_program(&self, program: &mut MirProgram) -> bool {
        let fn_map: HashMap<&str, &MirFunction> = program
            .functions
            .iter()
            .map(|f| (f.name.as_str(), f))
            .collect();

        let mut reachable_fns: HashSet<String> = HashSet::new();
        let mut fn_queue: VecDeque<String> = VecDeque::new();
        let mut reachable_types: HashSet<HirId> = HashSet::new();
        let mut type_queue: VecDeque<HirId> = VecDeque::new();
        let mut reachable_globals: HashSet<String> = HashSet::new();
        let mut reachable_externs: HashSet<String> = HashSet::new();
        let mut used_vtable_slots: HashSet<usize> = HashSet::new();
        let mut processed_vtable_slots: HashSet<usize> = HashSet::new();
        let mut used_trait_ids: HashSet<HirId> = HashSet::new();

        let enqueue_fn = |name: &str, rf: &mut HashSet<String>, q: &mut VecDeque<String>| {
            if !name.is_empty() && fn_map.contains_key(name) && rf.insert(name.to_string()) {
                q.push_back(name.to_string());
            }
        };

        Self::scan_body(
            &program.main_body,
            &mut reachable_fns,
            &mut fn_queue,
            &fn_map,
            &mut reachable_types,
            &mut type_queue,
            &mut reachable_globals,
            &mut reachable_externs,
            &mut used_vtable_slots,
            &mut used_trait_ids,
        );
        if fn_map.contains_key("main") {
            enqueue_fn("main", &mut reachable_fns, &mut fn_queue);
        }

        while !fn_queue.is_empty()
            || !type_queue.is_empty()
            || used_vtable_slots.len() > processed_vtable_slots.len()
        {
            while let Some(fn_name) = fn_queue.pop_front() {
                if let Some(func) = fn_map.get(fn_name.as_str()) {
                    Self::collect_ty_ids(
                        &func.return_type,
                        &mut reachable_types,
                        &mut type_queue,
                        &mut used_trait_ids,
                    );
                    Self::scan_body(
                        &func.body,
                        &mut reachable_fns,
                        &mut fn_queue,
                        &fn_map,
                        &mut reachable_types,
                        &mut type_queue,
                        &mut reachable_globals,
                        &mut reachable_externs,
                        &mut used_vtable_slots,
                        &mut used_trait_ids,
                    );
                }
            }
            while let Some(tid) = type_queue.pop_front() {
                if let Some(fields) = program.struct_defs.get(&tid) {
                    for f in fields {
                        Self::collect_ty_ids(
                            &f.ty,
                            &mut reachable_types,
                            &mut type_queue,
                            &mut used_trait_ids,
                        );
                    }
                }
                if let Some(fields) = program.class_defs.get(&tid) {
                    for f in fields {
                        Self::collect_ty_ids(
                            &f.ty,
                            &mut reachable_types,
                            &mut type_queue,
                            &mut used_trait_ids,
                        );
                    }
                }
                if let Some(variants) = program.enum_defs.get(&tid) {
                    for (_, vfields) in variants {
                        if let Some(fs) = vfields {
                            for (_, fty) in fs {
                                Self::collect_ty_ids(
                                    fty,
                                    &mut reachable_types,
                                    &mut type_queue,
                                    &mut used_trait_ids,
                                );
                            }
                        }
                    }
                }
                if let Some(vt) = program.class_vtables.get(&tid) {
                    for (slot, entry) in vt.iter().enumerate() {
                        if used_vtable_slots.contains(&slot)
                            || entry.mangled_name.ends_with("_deinit")
                        {
                            Self::collect_ty_ids(
                                &entry.ty,
                                &mut reachable_types,
                                &mut type_queue,
                                &mut used_trait_ids,
                            );
                            enqueue_fn(&entry.mangled_name, &mut reachable_fns, &mut fn_queue);
                        }
                    }
                }
                for (cty, trait_id, impl_names) in &program.trait_impls {
                    if !used_trait_ids.contains(trait_id) {
                        continue;
                    }
                    let cid = match cty {
                        Ty::Struct(id) | Ty::Class(id) | Ty::Enum(id) | Ty::Actor(id) => Some(*id),
                        _ => None,
                    };
                    if cid == Some(tid) || (cid.is_none() && *trait_id == tid) {
                        for mname in impl_names {
                            enqueue_fn(mname, &mut reachable_fns, &mut fn_queue);
                        }
                    }
                }
            }
            if used_vtable_slots.len() > processed_vtable_slots.len() {
                let new_slots: Vec<usize> = used_vtable_slots
                    .difference(&processed_vtable_slots)
                    .copied()
                    .collect();
                let snapshot_types: Vec<HirId> = reachable_types.iter().copied().collect();
                for slot in new_slots {
                    processed_vtable_slots.insert(slot);
                    for tid in &snapshot_types {
                        if let Some(entry) =
                            program.class_vtables.get(tid).and_then(|v| v.get(slot))
                        {
                            Self::collect_ty_ids(
                                &entry.ty,
                                &mut reachable_types,
                                &mut type_queue,
                                &mut used_trait_ids,
                            );
                            enqueue_fn(&entry.mangled_name, &mut reachable_fns, &mut fn_queue);
                        }
                    }
                }
            }
        }

        for (gname, ty) in &program.global_vars {
            if reachable_globals.contains(gname) {
                Self::collect_ty_ids(
                    ty,
                    &mut reachable_types,
                    &mut type_queue,
                    &mut used_trait_ids,
                );
            }
        }
        while let Some(tid) = type_queue.pop_front() {
            if let Some(fields) = program.struct_defs.get(&tid) {
                for f in fields {
                    Self::collect_ty_ids(
                        &f.ty,
                        &mut reachable_types,
                        &mut type_queue,
                        &mut used_trait_ids,
                    );
                }
            }
            if let Some(fields) = program.class_defs.get(&tid) {
                for f in fields {
                    Self::collect_ty_ids(
                        &f.ty,
                        &mut reachable_types,
                        &mut type_queue,
                        &mut used_trait_ids,
                    );
                }
            }
            if let Some(variants) = program.enum_defs.get(&tid) {
                for (_, vfields) in variants {
                    if let Some(fs) = vfields {
                        for (_, fty) in fs {
                            Self::collect_ty_ids(
                                fty,
                                &mut reachable_types,
                                &mut type_queue,
                                &mut used_trait_ids,
                            );
                        }
                    }
                }
            }
        }

        let before = (
            program.functions.len(),
            program.extern_functions.len(),
            program.extern_consts.len(),
            program.class_vtables.len(),
            program.class_defs.len(),
            program.actor_defs.len(),
            program.struct_defs.len(),
            program.enum_defs.len(),
            program.global_vars.len(),
        );
        program
            .functions
            .retain(|f| reachable_fns.contains(&f.name));
        program.extern_functions.retain(|ext| {
            reachable_externs.contains(&ext.mangled_name) || reachable_externs.contains(&ext.c_name)
        });
        program.extern_consts.retain(|ec| {
            reachable_globals.contains(&ec.mangled_name) || reachable_globals.contains(&ec.c_name)
        });
        for ext in &program.extern_functions {
            for param_ty in &ext.params {
                Self::collect_ty_ids(
                    param_ty,
                    &mut reachable_types,
                    &mut type_queue,
                    &mut used_trait_ids,
                );
            }
            Self::collect_ty_ids(
                &ext.return_type,
                &mut reachable_types,
                &mut type_queue,
                &mut used_trait_ids,
            );
        }
        while let Some(tid) = type_queue.pop_front() {
            if let Some(fields) = program.struct_defs.get(&tid) {
                for f in fields {
                    Self::collect_ty_ids(
                        &f.ty,
                        &mut reachable_types,
                        &mut type_queue,
                        &mut used_trait_ids,
                    );
                }
            }
            if let Some(fields) = program.class_defs.get(&tid) {
                for f in fields {
                    Self::collect_ty_ids(
                        &f.ty,
                        &mut reachable_types,
                        &mut type_queue,
                        &mut used_trait_ids,
                    );
                }
            }
            if let Some(variants) = program.enum_defs.get(&tid) {
                for (_, vfields) in variants {
                    if let Some(fs) = vfields {
                        for (_, fty) in fs {
                            Self::collect_ty_ids(
                                fty,
                                &mut reachable_types,
                                &mut type_queue,
                                &mut used_trait_ids,
                            );
                        }
                    }
                }
            }
        }
        program
            .class_vtables
            .retain(|id, _| reachable_types.contains(id));
        for entries in program.class_vtables.values_mut() {
            for entry in entries {
                if !entry.mangled_name.is_empty() && !reachable_fns.contains(&entry.mangled_name) {
                    entry.mangled_name.clear();
                }
            }
        }
        program
            .class_defs
            .retain(|id, _| reachable_types.contains(id));
        program.actor_defs.retain(|id| reachable_types.contains(id));
        program
            .struct_defs
            .retain(|id, _| reachable_types.contains(id));
        program
            .enum_defs
            .retain(|id, _| reachable_types.contains(id));
        program
            .global_vars
            .retain(|(name, _)| reachable_globals.contains(name));
        program.trait_impls.retain(|(_, _, impl_names)| {
            impl_names.iter().all(|name| reachable_fns.contains(name))
        });
        let after = (
            program.functions.len(),
            program.extern_functions.len(),
            program.extern_consts.len(),
            program.class_vtables.len(),
            program.class_defs.len(),
            program.actor_defs.len(),
            program.struct_defs.len(),
            program.enum_defs.len(),
            program.global_vars.len(),
        );
        before != after
    }

    #[allow(clippy::too_many_arguments)]
    fn scan_body(
        body: &MirBody,
        reachable_fns: &mut HashSet<String>,
        fn_queue: &mut VecDeque<String>,
        fn_map: &HashMap<&str, &MirFunction>,
        reachable_types: &mut HashSet<HirId>,
        type_queue: &mut VecDeque<HirId>,
        reachable_globals: &mut HashSet<String>,
        reachable_externs: &mut HashSet<String>,
        used_vtable_slots: &mut HashSet<usize>,
        used_trait_ids: &mut HashSet<HirId>,
    ) {
        for ty in &body.locals {
            Self::collect_ty_ids(ty, reachable_types, type_queue, used_trait_ids);
        }
        for block in &body.blocks {
            for stmt in &block.statements {
                match stmt {
                    Statement::GlobalWrite(name, _) => {
                        reachable_globals.insert(name.clone());
                    }
                    Statement::Assign(_, rval) => match rval {
                        Rvalue::VirtualCall(slot, _, _) => {
                            used_vtable_slots.insert(*slot);
                        }
                        Rvalue::MakeDynTrait(_, ty, trait_id) => {
                            used_trait_ids.insert(*trait_id);
                            Self::collect_ty_ids(ty, reachable_types, type_queue, used_trait_ids);
                        }
                        Rvalue::GlobalCall(name, _)
                        | Rvalue::MakeClosure(name, _)
                        | Rvalue::StackMakeClosure(name, _) => {
                            reachable_externs.insert(name.clone());
                            if fn_map.contains_key(name.as_str())
                                && reachable_fns.insert(name.clone())
                            {
                                fn_queue.push_back(name.clone());
                            }
                        }
                        Rvalue::GlobalRead(name) => {
                            reachable_globals.insert(name.clone());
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
                        | Rvalue::BoxGet(_, ty)
                        | Rvalue::SizeOf(ty)
                        | Rvalue::AlignOf(ty) => {
                            Self::collect_ty_ids(ty, reachable_types, type_queue, used_trait_ids);
                        }
                        Rvalue::MapNew(k, v) | Rvalue::MapNewWithCap(k, v, _) => {
                            Self::collect_ty_ids(k, reachable_types, type_queue, used_trait_ids);
                            Self::collect_ty_ids(v, reachable_types, type_queue, used_trait_ids);
                        }
                        Rvalue::InstantiateEnum(id, _, _) if reachable_types.insert(*id) => {
                            type_queue.push_back(*id);
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
        }
    }

    fn collect_ty_ids(
        ty: &Ty,
        out: &mut HashSet<HirId>,
        queue: &mut VecDeque<HirId>,
        used_trait_ids: &mut HashSet<HirId>,
    ) {
        match ty {
            Ty::DynTrait(id) => {
                used_trait_ids.insert(*id);
                if out.insert(*id) {
                    queue.push_back(*id);
                }
            }
            Ty::Struct(id) | Ty::Class(id) | Ty::Actor(id) | Ty::Enum(id) => {
                if out.insert(*id) {
                    queue.push_back(*id);
                }
            }
            Ty::Optional(inner)
            | Ty::List(inner)
            | Ty::Set(inner)
            | Ty::Future(inner)
            | Ty::Weak(inner) => {
                Self::collect_ty_ids(inner, out, queue, used_trait_ids);
            }
            Ty::Map(k, v) | Ty::Result(k, v) => {
                Self::collect_ty_ids(k, out, queue, used_trait_ids);
                Self::collect_ty_ids(v, out, queue, used_trait_ids);
            }
            Ty::Function(params, ret) | Ty::Closure(params, ret) => {
                for p in params {
                    Self::collect_ty_ids(p, out, queue, used_trait_ids);
                }
                Self::collect_ty_ids(ret, out, queue, used_trait_ids);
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
            is_actor_method: false,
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
            extern_functions: vec![],
            link_libs: vec![],
            extern_consts: vec![],
            functions: vec![main_fn, mk_fn("used_helper"), mk_fn("unused_helper")],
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

        TreeShaker::new().optimize_program(&mut prog);
        let names: Vec<_> = prog.functions.iter().map(|f| f.name.as_str()).collect();
        assert!(names.contains(&"main"));
        assert!(names.contains(&"used_helper"));
        assert!(!names.contains(&"unused_helper"));
    }

    #[test]
    fn test_tree_shaker_prunes_unused_structs_enums_and_globals() {
        let used_struct = HirId(1);
        let unused_struct = HirId(2);
        let used_enum = HirId(3);
        let unused_enum = HirId(4);

        let mut struct_defs = HashMap::new();
        struct_defs.insert(used_struct, vec![]);
        struct_defs.insert(unused_struct, vec![]);

        let mut enum_defs = HashMap::new();
        enum_defs.insert(used_enum, vec![]);
        enum_defs.insert(unused_enum, vec![]);

        let main_fn = MirFunction {
            name: "main".to_string(),
            params: vec![],
            return_type: Ty::Struct(used_struct),
            is_async: false,
            is_actor_method: false,
            is_inline: false,
            env_layout: None,
            body: MirBody {
                locals: vec![Ty::Struct(used_struct), Ty::Int],
                blocks: vec![BasicBlock {
                    statements: vec![
                        Statement::Assign(
                            Lvalue::Local(Local(1)),
                            Rvalue::GlobalRead("used_global".to_string()),
                        ),
                        Statement::Assign(
                            Lvalue::Local(Local(0)),
                            Rvalue::InstantiateEnum(used_enum, "A".to_string(), vec![]),
                        ),
                    ],
                    terminator: Some(Terminator::Return(Local(0))),
                }],
            },
        };

        let mut prog = MirProgram {
            extern_functions: vec![],
            link_libs: vec![],
            extern_consts: vec![],
            functions: vec![main_fn],
            main_body: MirBody {
                blocks: vec![],
                locals: vec![],
            },
            struct_defs,
            class_defs: HashMap::new(),
            actor_defs: Default::default(),
            class_parents: Default::default(),
            class_vtables: HashMap::new(),
            trait_vtables: HashMap::new(),
            trait_impls: Vec::new(),
            enum_defs,
            type_layouts: Default::default(),
            global_vars: vec![
                ("used_global".to_string(), Ty::Int),
                ("unused_global".to_string(), Ty::Struct(unused_struct)),
            ],
            function_modules: HashMap::new(),
            function_spans: HashMap::new(),
            thread_local_locals: std::collections::HashMap::new(),
        };

        assert!(TreeShaker::new().optimize_program(&mut prog));
        assert!(prog.struct_defs.contains_key(&used_struct));
        assert!(!prog.struct_defs.contains_key(&unused_struct));
        assert!(prog.enum_defs.contains_key(&used_enum));
        assert!(!prog.enum_defs.contains_key(&unused_enum));
        assert_eq!(prog.global_vars, vec![("used_global".to_string(), Ty::Int)]);
    }

    #[test]
    fn test_tree_shaker_preserves_structs_referenced_by_extern_functions() {
        let ext_struct = HirId(10);
        let unused_struct = HirId(11);
        let mut struct_defs = HashMap::new();
        struct_defs.insert(ext_struct, vec![]);
        struct_defs.insert(unused_struct, vec![]);

        let mut prog = MirProgram {
            extern_functions: vec![
                crate::mir::MirExternFunction {
                    c_name: "c_take".to_string(),
                    mangled_name: "c_take".to_string(),
                    params: vec![Ty::Struct(ext_struct)],
                    return_type: Ty::Void,
                    header: None,
                },
                crate::mir::MirExternFunction {
                    c_name: "c_unused".to_string(),
                    mangled_name: "c_unused".to_string(),
                    params: vec![Ty::Struct(unused_struct)],
                    return_type: Ty::Void,
                    header: None,
                },
            ],
            link_libs: vec![],
            extern_consts: vec![],
            functions: vec![MirFunction {
                name: "main".to_string(),
                params: vec![],
                return_type: Ty::Int,
                is_async: false,
                is_actor_method: false,
                is_inline: false,
                env_layout: None,
                body: MirBody {
                    blocks: vec![BasicBlock {
                        statements: vec![Statement::Assign(
                            Lvalue::Local(Local(1)),
                            Rvalue::GlobalCall("c_take".to_string(), vec![Local(0)]),
                        )],
                        terminator: None,
                    }],
                    locals: vec![Ty::Struct(ext_struct), Ty::Void],
                },
            }],
            main_body: MirBody {
                blocks: vec![],
                locals: vec![],
            },
            struct_defs,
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

        assert!(TreeShaker::new().optimize_program(&mut prog));
        assert!(prog.struct_defs.contains_key(&ext_struct));
        assert!(!prog.struct_defs.contains_key(&unused_struct));
        assert_eq!(prog.extern_functions.len(), 1);
        assert_eq!(prog.extern_functions[0].c_name, "c_take");
    }

    #[test]
    fn test_tree_shaker_prunes_unused_trait_impls() {
        let mk_empty_fn = |name: &str| MirFunction {
            name: name.to_string(),
            params: vec![],
            return_type: Ty::Void,
            is_async: false,
            is_actor_method: false,
            is_inline: false,
            env_layout: None,
            body: MirBody {
                blocks: vec![BasicBlock {
                    statements: vec![],
                    terminator: None,
                }],
                locals: vec![],
            },
        };

        let mut prog = MirProgram {
            extern_functions: vec![],
            link_libs: vec![],
            extern_consts: vec![],
            functions: vec![mk_empty_fn("main"), mk_empty_fn("unused_into_bytes")],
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
            trait_impls: vec![(
                Ty::Bytes,
                HirId(3111),
                vec!["unused_into_bytes".to_string()],
            )],
            enum_defs: HashMap::new(),
            type_layouts: Default::default(),
            global_vars: vec![],
            function_modules: std::collections::HashMap::new(),
            function_spans: std::collections::HashMap::new(),
            thread_local_locals: std::collections::HashMap::new(),
        };

        assert!(TreeShaker::new().optimize_program(&mut prog));
        assert!(prog.functions.iter().all(|f| f.name != "unused_into_bytes"));
        assert!(prog.trait_impls.is_empty());
    }
}
