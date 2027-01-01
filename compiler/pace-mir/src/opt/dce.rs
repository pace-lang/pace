use std::collections::{HashMap, HashSet};

use pace_hir::HirId;
use pace_ty::Ty;

use crate::mir::{Local, Lvalue, MirBody, MirProgram, Rvalue, Statement, Terminator};

pub struct Devirtualizer;

impl Default for Devirtualizer {
    fn default() -> Self {
        Self::new()
    }
}

impl Devirtualizer {
    pub fn new() -> Self {
        Self
    }

    pub fn optimize_program(&self, program: &mut MirProgram) -> bool {
        // Count distinct mangled implementations per method name across all vtables.
        // If a method name has only 1 implementation across the entire program, any VirtualCall
        // to that method name can be safely devirtualized to a direct GlobalCall.
        let mut impls_by_method: HashMap<String, HashSet<String>> = HashMap::new();
        for vt in program.class_vtables.values() {
            for entry in vt {
                impls_by_method
                    .entry(entry.name.clone())
                    .or_default()
                    .insert(entry.mangled_name.clone());
            }
        }

        let mut changed = false;
        let vtables = &program.class_vtables;
        for func in &mut program.functions {
            if Self::devirt_body(&mut func.body, vtables, &impls_by_method) {
                changed = true;
            }
        }
        if Self::devirt_body(&mut program.main_body, vtables, &impls_by_method) {
            changed = true;
        }
        if Self::devirt_zero_capture_closures(program) {
            changed = true;
        }
        changed
    }

    fn is_slot_monomorphic_in_hierarchy(
        cid: HirId,
        vidx: usize,
        vtables: &HashMap<HirId, Vec<pace_ty::VTableEntry>>,
    ) -> bool {
        let Some(base_vt) = vtables.get(&cid) else {
            return false;
        };
        let Some(base_entry) = base_vt.get(vidx) else {
            return false;
        };
        for other_vt in vtables.values() {
            if other_vt.len() >= base_vt.len()
                && other_vt
                    .iter()
                    .take(base_vt.len())
                    .zip(base_vt.iter())
                    .all(|(a, b)| a.name == b.name)
                && other_vt[vidx].mangled_name != base_entry.mangled_name
            {
                return false;
            }
        }
        true
    }

    fn devirt_body(
        body: &mut MirBody,
        vtables: &HashMap<HirId, Vec<pace_ty::VTableEntry>>,
        impls_by_method: &HashMap<String, HashSet<String>>,
    ) -> bool {
        // Also track locals whose exact runtime class is statically known from Instantiate/StackInstantiate
        let mut exact_class: HashMap<Local, HirId> = HashMap::new();
        let mut def_counts: HashMap<Local, usize> = HashMap::new();
        for block in &body.blocks {
            for stmt in &block.statements {
                if let Statement::Assign(Lvalue::Local(dst), rval) = stmt {
                    *def_counts.entry(*dst).or_insert(0) += 1;
                    if let Rvalue::Instantiate(Ty::Class(cid), _)
                    | Rvalue::StackInstantiate(Ty::Class(cid), _) = rval
                    {
                        exact_class.insert(*dst, *cid);
                    }
                }
            }
        }
        // Propagate exact_class through single-def Use and *_init calls
        loop {
            let mut changed = false;
            for block in &body.blocks {
                for stmt in &block.statements {
                    match stmt {
                        Statement::Assign(Lvalue::Local(dst), Rvalue::Use(src))
                            if def_counts.get(dst).copied().unwrap_or(0) == 1 =>
                        {
                            if let Some(&cid) = exact_class.get(src)
                                && !exact_class.contains_key(dst)
                            {
                                exact_class.insert(*dst, cid);
                                changed = true;
                            }
                        }
                        Statement::Assign(Lvalue::Local(dst), Rvalue::GlobalCall(name, args))
                            if name.ends_with("_init")
                                && def_counts.get(dst).copied().unwrap_or(0) == 1 =>
                        {
                            if let Some(first) = args.first()
                                && let Some(&cid) = exact_class.get(first)
                                && !exact_class.contains_key(dst)
                            {
                                exact_class.insert(*dst, cid);
                                changed = true;
                            }
                        }
                        _ => {}
                    }
                }
            }
            if !changed {
                break;
            }
        }

        let mut changed = false;
        for block in &mut body.blocks {
            for stmt in &mut block.statements {
                if let Statement::Assign(_, rval) = stmt
                    && let Rvalue::VirtualCall(vidx, obj, args) = rval
                {
                    let target_cid = exact_class.get(obj).copied().or_else(|| {
                        if let Ty::Class(cid) = body.locals.get(obj.0 as usize)? {
                            Some(*cid)
                        } else {
                            None
                        }
                    });
                    let Some(cid) = target_cid else { continue };
                    let Some(vt) = vtables.get(&cid) else {
                        continue;
                    };
                    let Some(entry) = vt.get(*vidx) else { continue };

                    let is_exact = exact_class.contains_key(obj);
                    let is_monomorphic = impls_by_method
                        .get(&entry.name)
                        .is_some_and(|s| s.len() == 1);
                    let is_hierarchy_mono =
                        Self::is_slot_monomorphic_in_hierarchy(cid, *vidx, vtables);

                    if is_exact || is_monomorphic || is_hierarchy_mono {
                        let mut call_args = Vec::with_capacity(args.len() + 1);
                        call_args.push(*obj);
                        call_args.extend(args.iter().copied());
                        *rval = Rvalue::GlobalCall(entry.mangled_name.clone(), call_args);
                        changed = true;
                    }
                }
            }
        }
        changed
    }

    /// Devirtualizes zero-capture `MakeClosure` locals when all uses of the closure
    /// local and its target function are direct `Rvalue::Call` sites.
    fn devirt_zero_capture_closures(program: &mut MirProgram) -> bool {
        let zero_env_fns: HashSet<String> = program
            .functions
            .iter()
            .filter(|f| f.env_layout.as_ref().is_some_and(|e| e.is_empty()))
            .map(|f| f.name.clone())
            .collect();
        if zero_env_fns.is_empty() {
            return false;
        }

        // A closure function is eligible only if every MakeClosure targeting it has empty captures
        // and the resulting local only flows into Rvalue::Call(callee, _) (and optionally Retain/Release).
        let mut eligible_fns = zero_env_fns;

        let check_body = |body: &MirBody, eligible: &mut HashSet<String>| {
            let mut def_counts: HashMap<Local, usize> = HashMap::new();
            let mut local_to_fn: HashMap<Local, String> = HashMap::new();
            for block in &body.blocks {
                for stmt in &block.statements {
                    if let Statement::Assign(Lvalue::Local(dst), rval) = stmt {
                        *def_counts.entry(*dst).or_insert(0) += 1;
                        if let Rvalue::MakeClosure(name, captures)
                        | Rvalue::StackMakeClosure(name, captures) = rval
                        {
                            if captures.is_empty() && eligible.contains(name) {
                                local_to_fn.insert(*dst, name.clone());
                            } else {
                                eligible.remove(name);
                            }
                        }
                    }
                }
            }
            if local_to_fn.is_empty() {
                return;
            }
            // Disqualify any closure local that has >1 def or is used anywhere other than Call(callee, _) / Retain / Release.
            let mut bad_locals: HashSet<Local> = HashSet::new();
            for (&l, name) in &local_to_fn {
                if def_counts.get(&l).copied().unwrap_or(0) != 1 {
                    bad_locals.insert(l);
                    eligible.remove(name);
                }
            }
            let mark_bad =
                |l: Local, local_to_fn: &HashMap<Local, String>, eligible: &mut HashSet<String>| {
                    if let Some(name) = local_to_fn.get(&l) {
                        eligible.remove(name);
                    }
                };
            for block in &body.blocks {
                for stmt in &block.statements {
                    match stmt {
                        Statement::Assign(lval, rval) => {
                            match lval {
                                Lvalue::Local(_) => {}
                                Lvalue::FieldAccess(l, _) | Lvalue::EnumFieldAccess(l, _, _) => {
                                    mark_bad(*l, &local_to_fn, eligible);
                                }
                            }
                            match rval {
                                Rvalue::Call(_, args) => {
                                    for a in args {
                                        mark_bad(*a, &local_to_fn, eligible);
                                    }
                                }
                                Rvalue::MakeClosure(_, args)
                                | Rvalue::StackMakeClosure(_, args) => {
                                    for a in args {
                                        mark_bad(*a, &local_to_fn, eligible);
                                    }
                                }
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
                                | Rvalue::BoxGet(l, _) => mark_bad(*l, &local_to_fn, eligible),
                                Rvalue::BinaryOp(_, a, b)
                                | Rvalue::ListGet(a, b)
                                | Rvalue::ArrayGet(a, b, _)
                                | Rvalue::MapGet(a, b) => {
                                    mark_bad(*a, &local_to_fn, eligible);
                                    mark_bad(*b, &local_to_fn, eligible);
                                }
                                Rvalue::ListSet(a, b, c)
                                | Rvalue::ArraySet(a, b, c, _)
                                | Rvalue::MapSet(a, b, c) => {
                                    mark_bad(*a, &local_to_fn, eligible);
                                    mark_bad(*b, &local_to_fn, eligible);
                                    mark_bad(*c, &local_to_fn, eligible);
                                }
                                Rvalue::VirtualCall(_, f, args)
                                | Rvalue::DynCall(_, _, f, args) => {
                                    mark_bad(*f, &local_to_fn, eligible);
                                    for a in args {
                                        mark_bad(*a, &local_to_fn, eligible);
                                    }
                                }
                                Rvalue::BuiltinCall(_, args)
                                | Rvalue::GlobalCall(_, args)
                                | Rvalue::Instantiate(_, args)
                                | Rvalue::StackInstantiate(_, args)
                                | Rvalue::ArrayNew(_, _, args)
                                | Rvalue::InstantiateEnum(_, _, args) => {
                                    for a in args {
                                        mark_bad(*a, &local_to_fn, eligible);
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
                                | Rvalue::AddrOf(l) => mark_bad(*l, &local_to_fn, eligible),
                                Rvalue::PtrWrite(a, b, _) | Rvalue::PtrOffset(a, b, _) => {
                                    mark_bad(*a, &local_to_fn, eligible);
                                    mark_bad(*b, &local_to_fn, eligible);
                                }
                            }
                        }
                        Statement::GlobalWrite(_, l) => mark_bad(*l, &local_to_fn, eligible),
                        Statement::BoxSet(c, v) => {
                            mark_bad(*c, &local_to_fn, eligible);
                            mark_bad(*v, &local_to_fn, eligible);
                        }
                        Statement::Retain(_) | Statement::Release(_) | Statement::Line(_) => {}
                    }
                }
                if let Some(term) = &block.terminator {
                    match term {
                        Terminator::Return(l) => mark_bad(*l, &local_to_fn, eligible),
                        Terminator::Branch { cond, .. } => mark_bad(*cond, &local_to_fn, eligible),
                        Terminator::Goto(_) => {}
                    }
                }
            }
        };

        for func in &program.functions {
            check_body(&func.body, &mut eligible_fns);
        }
        check_body(&program.main_body, &mut eligible_fns);

        if eligible_fns.is_empty() {
            return false;
        }

        let rewrite_body = |body: &mut MirBody| -> bool {
            let mut local_to_fn: HashMap<Local, String> = HashMap::new();
            for block in &body.blocks {
                for stmt in &block.statements {
                    if let Statement::Assign(
                        Lvalue::Local(dst),
                        Rvalue::MakeClosure(name, _) | Rvalue::StackMakeClosure(name, _),
                    ) = stmt
                        && eligible_fns.contains(name)
                    {
                        local_to_fn.insert(*dst, name.clone());
                    }
                }
            }
            if local_to_fn.is_empty() {
                return false;
            }
            let mut changed = false;
            for block in &mut body.blocks {
                for stmt in &mut block.statements {
                    if let Statement::Assign(_, rval) = stmt
                        && let Rvalue::Call(callee, args) = rval
                        && let Some(fn_name) = local_to_fn.get(callee)
                    {
                        let call_args = args.clone();
                        *rval = Rvalue::GlobalCall(fn_name.clone(), call_args);
                        changed = true;
                    }
                }
            }
            changed
        };

        let mut changed = false;
        for func in &mut program.functions {
            if rewrite_body(&mut func.body) {
                changed = true;
            }
        }
        if rewrite_body(&mut program.main_body) {
            changed = true;
        }
        if changed {
            for func in &mut program.functions {
                if eligible_fns.contains(&func.name) {
                    func.env_layout = None;
                }
            }
        }
        changed
    }
}

impl Default for DceOptimizer {
    fn default() -> Self {
        Self::new()
    }
}

pub struct DceOptimizer;

impl DceOptimizer {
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

    fn optimize_body(body: &mut MirBody) -> bool {
        let mut any_removed = false;
        // Iterate DCE until convergence
        loop {
            let used = Self::collect_used_locals(body);
            let mut removed = false;
            for block in &mut body.blocks {
                let before = block.statements.len();
                block.statements.retain(|stmt| {
                    if let Statement::Assign(Lvalue::Local(dst), rval) = stmt
                        && !used.contains(dst)
                        && Self::is_pure_rvalue(rval)
                    {
                        return false;
                    }
                    true
                });
                if block.statements.len() != before {
                    removed = true;
                    any_removed = true;
                }
            }
            if !removed {
                break;
            }
        }
        any_removed
    }

    pub(crate) fn is_pure_rvalue(rval: &Rvalue) -> bool {
        matches!(
            rval,
            Rvalue::Use(_)
                | Rvalue::Constant(_)
                | Rvalue::BinaryOp(_, _, _)
                | Rvalue::UnaryOp(_, _)
                | Rvalue::FieldAccess(_, _)
                | Rvalue::OptionalFieldAccess(_, _)
                | Rvalue::EnumFieldAccess(_, _, _)
                | Rvalue::EnumTag(_)
                | Rvalue::ResultIsOk(_)
                | Rvalue::ResultOk(_)
                | Rvalue::ResultErr(_)
                | Rvalue::OptionIsSome(_)
                | Rvalue::GlobalRead(_)
                | Rvalue::Instantiate(_, _)
                | Rvalue::StackInstantiate(_, _)
                | Rvalue::InstantiateEnum(_, _, _)
                | Rvalue::MakeClosure(_, _)
                | Rvalue::StackMakeClosure(_, _)
        )
    }

    fn collect_used_locals(body: &MirBody) -> HashSet<Local> {
        let mut used = HashSet::new();
        for block in &body.blocks {
            for stmt in &block.statements {
                match stmt {
                    Statement::Assign(lval, rval) => {
                        match lval {
                            Lvalue::Local(_) => {}
                            Lvalue::FieldAccess(l, _) | Lvalue::EnumFieldAccess(l, _, _) => {
                                used.insert(*l);
                            }
                        }
                        Self::collect_rvalue_uses(rval, &mut used);
                    }
                    Statement::Retain(lval) | Statement::Release(lval) => match lval {
                        Lvalue::Local(l)
                        | Lvalue::FieldAccess(l, _)
                        | Lvalue::EnumFieldAccess(l, _, _) => {
                            used.insert(*l);
                        }
                    },
                    Statement::GlobalWrite(_, l) => {
                        used.insert(*l);
                    }
                    Statement::BoxSet(cell, val) => {
                        used.insert(*cell);
                        used.insert(*val);
                    }
                    Statement::Line(_) => {}
                }
            }
            if let Some(term) = &block.terminator {
                match term {
                    Terminator::Return(l) => {
                        used.insert(*l);
                    }
                    Terminator::Branch { cond, .. } => {
                        used.insert(*cond);
                    }
                    Terminator::Goto(_) => {}
                }
            }
        }
        used
    }

    pub(crate) fn collect_rvalue_uses(rval: &Rvalue, used: &mut HashSet<Local>) {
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
            | Rvalue::BoxGet(l, _) => {
                used.insert(*l);
            }
            Rvalue::BinaryOp(_, a, b)
            | Rvalue::ListGet(a, b)
            | Rvalue::ArrayGet(a, b, _)
            | Rvalue::MapGet(a, b)
            | Rvalue::PtrWrite(a, b, _)
            | Rvalue::PtrOffset(a, b, _) => {
                used.insert(*a);
                used.insert(*b);
            }
            Rvalue::PtrAlloc(_, l)
            | Rvalue::PtrRead(l, _)
            | Rvalue::PtrCast(l, _)
            | Rvalue::PtrFree(l)
            | Rvalue::AddrOf(l) => {
                used.insert(*l);
            }
            Rvalue::ListSet(a, b, c) | Rvalue::ArraySet(a, b, c, _) | Rvalue::MapSet(a, b, c) => {
                used.insert(*a);
                used.insert(*b);
                used.insert(*c);
            }
            Rvalue::Call(f, args)
            | Rvalue::VirtualCall(_, f, args)
            | Rvalue::DynCall(_, _, f, args) => {
                used.insert(*f);
                used.extend(args.iter().copied());
            }
            Rvalue::BuiltinCall(_, args)
            | Rvalue::GlobalCall(_, args)
            | Rvalue::Instantiate(_, args)
            | Rvalue::StackInstantiate(_, args)
            | Rvalue::ArrayNew(_, _, args)
            | Rvalue::InstantiateEnum(_, _, args)
            | Rvalue::MakeClosure(_, args)
            | Rvalue::StackMakeClosure(_, args) => {
                used.extend(args.iter().copied());
            }
            Rvalue::Constant(_)
            | Rvalue::GlobalRead(_)
            | Rvalue::MapNew(_, _)
            | Rvalue::SetNew(_)
            | Rvalue::SizeOf(_)
            | Rvalue::AlignOf(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mir::{BasicBlock, Constant, MirFunction};

    #[test]
    fn test_devirtualizer_hierarchy_leaf_and_zero_capture_closure() {
        let c1 = HirId(10);
        let c2 = HirId(11);
        let mut class_vtables = HashMap::new();
        // Both classes share method name "speak", so global impl count is 2,
        // yet c1's hierarchy has no override of c1's vtable slot 0.
        class_vtables.insert(
            c1,
            vec![pace_ty::VTableEntry {
                name: "speak".to_string(),
                mangled_name: "Dog_speak".to_string(),
                ty: Ty::Function(vec![Ty::Class(c1)], Box::new(Ty::Int)),
            }],
        );
        class_vtables.insert(
            c2,
            vec![
                pace_ty::VTableEntry {
                    name: "drive".to_string(),
                    mangled_name: "Car_drive".to_string(),
                    ty: Ty::Function(vec![Ty::Class(c2)], Box::new(Ty::Int)),
                },
                pace_ty::VTableEntry {
                    name: "speak".to_string(),
                    mangled_name: "Car_speak".to_string(),
                    ty: Ty::Function(vec![Ty::Class(c2)], Box::new(Ty::Int)),
                },
            ],
        );

        let closure_fn = MirFunction {
            name: "__closure_0".to_string(),
            params: vec![Local(0)],
            return_type: Ty::Int,
            is_async: false,
            is_actor_method: false,
            is_inline: false,
            env_layout: Some(vec![]),
            body: MirBody {
                locals: vec![Ty::Int],
                blocks: vec![BasicBlock {
                    statements: vec![],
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
                locals: vec![
                    Ty::Class(c1),
                    Ty::Int,
                    Ty::Closure(vec![Ty::Int], Box::new(Ty::Int)),
                    Ty::Int,
                    Ty::Int,
                ],
                blocks: vec![BasicBlock {
                    statements: vec![
                        Statement::Assign(
                            Lvalue::Local(Local(1)),
                            Rvalue::VirtualCall(0, Local(0), vec![]),
                        ),
                        Statement::Assign(
                            Lvalue::Local(Local(2)),
                            Rvalue::MakeClosure("__closure_0".to_string(), vec![]),
                        ),
                        Statement::Assign(
                            Lvalue::Local(Local(3)),
                            Rvalue::Constant(Constant::Int("9".to_string())),
                        ),
                        Statement::Assign(
                            Lvalue::Local(Local(4)),
                            Rvalue::Call(Local(2), vec![Local(3)]),
                        ),
                    ],
                    terminator: Some(Terminator::Return(Local(4))),
                }],
            },
        };

        let mut prog = MirProgram {
            extern_functions: vec![],
            link_libs: vec![],
            extern_consts: vec![],
            functions: vec![closure_fn, main_fn],
            main_body: MirBody {
                blocks: vec![],
                locals: vec![],
            },
            struct_defs: HashMap::new(),
            class_defs: HashMap::new(),
            actor_defs: Default::default(),
            class_parents: Default::default(),
            class_vtables,
            trait_vtables: HashMap::new(),
            trait_impls: Vec::new(),
            enum_defs: HashMap::new(),
            type_layouts: Default::default(),
            global_vars: vec![],
            function_modules: std::collections::HashMap::new(),
            function_spans: std::collections::HashMap::new(),
            thread_local_locals: std::collections::HashMap::new(),
        };

        assert!(Devirtualizer::new().optimize_program(&mut prog));
        let main_after = prog.functions.iter().find(|f| f.name == "main").unwrap();
        assert!(matches!(
            &main_after.body.blocks[0].statements[0],
            Statement::Assign(_, Rvalue::GlobalCall(n, _)) if n == "Dog_speak"
        ));
        assert!(matches!(
            &main_after.body.blocks[0].statements[3],
            Statement::Assign(_, Rvalue::GlobalCall(n, _)) if n == "__closure_0"
        ));
        let cl_after = prog
            .functions
            .iter()
            .find(|f| f.name == "__closure_0")
            .unwrap();
        assert!(cl_after.env_layout.is_none());
    }
}
