use std::collections::{HashMap, HashSet};

use pace_hir::HirId;
use pace_ty::Ty;

use crate::mir::{Local, Lvalue, MirBody, MirFunction, MirProgram, Rvalue, Statement, Terminator};

pub struct EscapeAnalyzer;

impl EscapeAnalyzer {
    pub fn new() -> Self {
        Self
    }

    pub fn optimize_program(&self, program: &mut MirProgram) -> bool {
        let mut changed = false;
        let trivial_classes = Self::find_trivial_classes(program);
        let summaries = Self::compute_param_summaries(program);

        if !program.class_defs.is_empty() {
            for func in &mut program.functions {
                if Self::optimize_body(
                    &mut func.body,
                    &trivial_classes,
                    &program.class_defs,
                    &program.actor_defs,
                    &summaries,
                    program.class_vtables.values(),
                ) {
                    changed = true;
                }
            }
            if Self::optimize_body(
                &mut program.main_body,
                &trivial_classes,
                &program.class_defs,
                &program.actor_defs,
                &summaries,
                program.class_vtables.values(),
            ) {
                changed = true;
            }
        }

        for func in &mut program.functions {
            if Self::elide_borrowed_list_reads(&mut func.body, &summaries) {
                changed = true;
            }
        }
        if Self::elide_borrowed_list_reads(&mut program.main_body, &summaries) {
            changed = true;
        }

        let closure_env_has_rc: HashSet<String> = program
            .functions
            .iter()
            .filter(|f| {
                f.env_layout
                    .as_ref()
                    .is_some_and(|layout| layout.iter().any(|(_, ty)| Self::is_arc_release_ty(ty)))
            })
            .map(|f| f.name.clone())
            .collect();

        for func in &mut program.functions {
            if Self::promote_closures_in_body(
                &mut func.body,
                &summaries,
                program.class_vtables.values(),
                &closure_env_has_rc,
            ) {
                changed = true;
            }
            if Self::promote_boxes_in_body(&mut func.body) {
                changed = true;
            }
        }
        if Self::promote_closures_in_body(
            &mut program.main_body,
            &summaries,
            program.class_vtables.values(),
            &closure_env_has_rc,
        ) {
            changed = true;
        }
        if Self::promote_boxes_in_body(&mut program.main_body) {
            changed = true;
        }

        // Always use atomic ARC for heap objects; non-atomic thread-local ARC is unsound
        // across indirect aliases, containers, closures, and async/actor boundaries.
        program.thread_local_locals.clear();

        changed
    }

    fn find_trivial_classes(program: &MirProgram) -> HashSet<HirId> {
        let mut custom_deinits: HashSet<String> = HashSet::new();
        for f in &program.functions {
            if f.name.ends_with("_deinit") || f.name == "deinit" {
                custom_deinits.insert(f.name.clone());
            }
        }

        let mut trivial = HashSet::new();
        for (id, fields) in &program.class_defs {
            let has_ref_field = fields
                .iter()
                .any(|f| !matches!(f.ty, Ty::Int | Ty::Float | Ty::Bool));
            if has_ref_field {
                continue;
            }
            let has_custom = program
                .class_vtables
                .get(id)
                .is_some_and(|vt| vt.iter().any(|e| custom_deinits.contains(&e.mangled_name)));
            if !has_custom {
                trivial.insert(*id);
            }
        }
        trivial
    }

    fn compute_param_summaries(program: &MirProgram) -> HashMap<String, Vec<bool>> {
        // true = parameter does NOT escape
        let mut summaries: HashMap<String, Vec<bool>> = HashMap::new();
        let fn_map: HashMap<String, &MirFunction> = program
            .functions
            .iter()
            .map(|f| (f.name.clone(), f))
            .collect();

        for f in &program.functions {
            summaries.insert(f.name.clone(), vec![!f.is_async; f.params.len()]);
        }

        // Fixed-point iteration
        loop {
            let mut changed = false;
            for f in &program.functions {
                if f.is_async {
                    continue;
                }
                let mut new_safe = Vec::with_capacity(f.params.len());
                for &param_local in &f.params {
                    let safe = !Self::local_escapes_in_body(
                        &f.body,
                        param_local,
                        f.name.ends_with("_init") && param_local == f.params[0],
                        &summaries,
                        &fn_map,
                        program.class_vtables.values(),
                    );
                    new_safe.push(safe);
                }
                if summaries.get(&f.name) != Some(&new_safe) {
                    summaries.insert(f.name.clone(), new_safe);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }

        summaries
    }

    fn local_escapes_in_body<'a>(
        body: &MirBody,
        root: Local,
        allow_self_return: bool,
        summaries: &HashMap<String, Vec<bool>>,
        fn_map: &HashMap<String, &MirFunction>,
        vtables: impl Iterator<Item = &'a Vec<pace_ty::VTableEntry>> + Clone,
    ) -> bool {
        let mut aliases = HashSet::new();
        aliases.insert(root);

        // Collect transitive aliases via Use
        loop {
            let mut added = false;
            for block in &body.blocks {
                for stmt in &block.statements {
                    if let Statement::Assign(Lvalue::Local(dst), Rvalue::Use(src)) = stmt
                        && aliases.contains(src)
                        && aliases.insert(*dst)
                    {
                        added = true;
                    }
                }
            }
            if !added {
                break;
            }
        }

        for block in &body.blocks {
            for stmt in &block.statements {
                match stmt {
                    Statement::GlobalWrite(_, l) => {
                        if aliases.contains(l) {
                            return true;
                        }
                    }
                    Statement::BoxSet(cell, val) => {
                        if aliases.contains(cell) || aliases.contains(val) {
                            return true;
                        }
                    }
                    Statement::Assign(lval, rval) => {
                        if matches!(
                            lval,
                            Lvalue::FieldAccess(_, _) | Lvalue::EnumFieldAccess(_, _, _)
                        ) && Self::rvalue_uses_any(rval, &aliases)
                        {
                            return true;
                        }
                        match rval {
                            Rvalue::Use(_)
                            | Rvalue::FieldAccess(_, _)
                            | Rvalue::OptionalFieldAccess(_, _)
                            | Rvalue::OptionIsSome(_)
                            | Rvalue::ResultIsOk(_)
                            | Rvalue::BinaryOp(
                                pace_ast::BinaryOp::EqEq | pace_ast::BinaryOp::NotEq,
                                _,
                                _,
                            ) => {}
                            Rvalue::GlobalCall(name, args) => {
                                if fn_map.get(name).is_none_or(|f| f.is_async) {
                                    if args.iter().any(|a| aliases.contains(a)) {
                                        return true;
                                    }
                                } else if let Some(param_safe) = summaries.get(name) {
                                    for (idx, a) in args.iter().enumerate() {
                                        if aliases.contains(a)
                                            && !param_safe.get(idx).copied().unwrap_or(false)
                                        {
                                            return true;
                                        }
                                    }
                                } else if args.iter().any(|a| aliases.contains(a)) {
                                    return true;
                                }
                            }
                            Rvalue::VirtualCall(vidx, obj, args) => {
                                // Check all vtable entries at vidx across classes
                                let mut obj_safe = true;
                                let mut arg_safe = vec![true; args.len()];
                                let mut found_any = false;
                                for vt in vtables.clone() {
                                    if let Some(entry) = vt.get(*vidx) {
                                        found_any = true;
                                        if fn_map
                                            .get(&entry.mangled_name)
                                            .is_none_or(|f| f.is_async)
                                        {
                                            obj_safe = false;
                                            arg_safe.fill(false);
                                            break;
                                        }
                                        if let Some(ps) = summaries.get(&entry.mangled_name) {
                                            if !ps.first().copied().unwrap_or(false) {
                                                obj_safe = false;
                                            }
                                            for (i, s) in arg_safe.iter_mut().enumerate() {
                                                if !ps.get(i + 1).copied().unwrap_or(false) {
                                                    *s = false;
                                                }
                                            }
                                        } else {
                                            obj_safe = false;
                                            arg_safe.fill(false);
                                        }
                                    }
                                }
                                if !found_any {
                                    obj_safe = false;
                                    arg_safe.fill(false);
                                }
                                if aliases.contains(obj) && !obj_safe {
                                    return true;
                                }
                                for (i, a) in args.iter().enumerate() {
                                    if aliases.contains(a) && !arg_safe[i] {
                                        return true;
                                    }
                                }
                            }
                            other => {
                                if Self::rvalue_uses_any(other, &aliases) {
                                    return true;
                                }
                            }
                        }
                    }
                    Statement::Retain(Lvalue::Local(l)) | Statement::Release(Lvalue::Local(l)) => {
                        // Stack-allocated arguments lack an ArcHeader; any Retain/Release in the
                        // callee would corrupt memory or dereference garbage before the stack object.
                        if aliases.contains(l) {
                            return true;
                        }
                    }
                    Statement::Retain(_) | Statement::Release(_) | Statement::Line(_) => {}
                }
            }
            if !allow_self_return
                && let Some(Terminator::Return(ret_l)) = &block.terminator
                && aliases.contains(ret_l)
            {
                return true;
            }
        }

        false
    }

    fn rvalue_uses_any(rval: &Rvalue, set: &HashSet<Local>) -> bool {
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
            | Rvalue::ListNew(_, l) => set.contains(l),
            Rvalue::BinaryOp(_, a, b)
            | Rvalue::ListGet(a, b)
            | Rvalue::ArrayGet(a, b, _)
            | Rvalue::MapGet(a, b)
            | Rvalue::PtrWrite(a, b, _)
            | Rvalue::PtrOffset(a, b, _) => set.contains(a) || set.contains(b),
            Rvalue::ListSet(a, b, c) | Rvalue::ArraySet(a, b, c, _) | Rvalue::MapSet(a, b, c) => {
                set.contains(a) || set.contains(b) || set.contains(c)
            }
            Rvalue::Call(f, args)
            | Rvalue::VirtualCall(_, f, args)
            | Rvalue::DynCall(_, _, f, args) => {
                set.contains(f) || args.iter().any(|a| set.contains(a))
            }
            Rvalue::BuiltinCall(_, args)
            | Rvalue::GlobalCall(_, args)
            | Rvalue::Instantiate(_, args)
            | Rvalue::StackInstantiate(_, args)
            | Rvalue::ArrayNew(_, _, args)
            | Rvalue::InstantiateEnum(_, _, args)
            | Rvalue::MakeClosure(_, args)
            | Rvalue::StackMakeClosure(_, args) => args.iter().any(|a| set.contains(a)),
            Rvalue::BoxNew(l)
            | Rvalue::StackBoxNew(l)
            | Rvalue::MapNewWithCap(_, _, l)
            | Rvalue::BoxGet(l, _)
            | Rvalue::BoxAny(l)
            | Rvalue::UnboxAny(l, _)
            | Rvalue::AnyIs(l, _)
            | Rvalue::AnyAsOpt(l, _)
            | Rvalue::MakeDynTrait(l, _, _)
            | Rvalue::PtrAlloc(_, l)
            | Rvalue::PtrRead(l, _)
            | Rvalue::PtrCast(l, _)
            | Rvalue::PtrFree(l)
            | Rvalue::AddrOf(l) => set.contains(l),
            Rvalue::Constant(_)
            | Rvalue::GlobalRead(_)
            | Rvalue::MapNew(_, _)
            | Rvalue::SetNew(_)
            | Rvalue::SizeOf(_)
            | Rvalue::AlignOf(_) => false,
        }
    }

    fn optimize_body<'a>(
        body: &mut MirBody,
        trivial_classes: &HashSet<HirId>,
        class_defs: &HashMap<HirId, Vec<pace_ty::ResolvedField>>,
        actor_defs: &HashSet<HirId>,
        summaries: &HashMap<String, Vec<bool>>,
        vtables: impl Iterator<Item = &'a Vec<pace_ty::VTableEntry>> + Clone,
    ) -> bool {
        let mut def_counts: HashMap<Local, usize> = HashMap::new();
        let mut candidates: Vec<(usize, usize, Local, HirId)> = Vec::new();

        for (bi, block) in body.blocks.iter().enumerate() {
            for (si, stmt) in block.statements.iter().enumerate() {
                if let Statement::Assign(Lvalue::Local(dst), rval) = stmt {
                    *def_counts.entry(*dst).or_insert(0) += 1;
                    if let Rvalue::Instantiate(Ty::Class(cid), _) = rval
                        && class_defs.contains_key(cid)
                        && !actor_defs.contains(cid)
                    {
                        candidates.push((bi, si, *dst, *cid));
                    }
                }
            }
        }

        let mut stack_locals: HashSet<Local> = HashSet::new();
        let mut stack_deinit_locals: HashMap<Local, HirId> = HashMap::new();
        let mut stack_inst_sites: HashSet<(usize, usize)> = HashSet::new();
        let fn_map: HashMap<String, &MirFunction> = HashMap::new();

        for (bi, si, cand, cid) in candidates {
            if def_counts.get(&cand).copied().unwrap_or(0) != 1 {
                continue;
            }
            let mut aliases = HashSet::new();
            aliases.insert(cand);
            let mut alias_reassigned = false;
            // Collect transitive aliases across all blocks so reassignments (def_counts > 1)
            // and cross-block flows cannot hide an escaping alias.
            loop {
                let mut added = false;
                for block in &body.blocks {
                    for stmt in &block.statements {
                        let maybe_dst = match stmt {
                            Statement::Assign(Lvalue::Local(dst), Rvalue::Use(src))
                                if aliases.contains(src) =>
                            {
                                Some(*dst)
                            }
                            Statement::Assign(
                                Lvalue::Local(dst),
                                Rvalue::GlobalCall(name, args),
                            ) if name.ends_with("_init")
                                && args.first().is_some_and(|a| aliases.contains(a)) =>
                            {
                                Some(*dst)
                            }
                            _ => None,
                        };
                        if let Some(dst) = maybe_dst {
                            if def_counts.get(&dst).copied().unwrap_or(0) != 1 {
                                alias_reassigned = true;
                                break;
                            }
                            if aliases.insert(dst) {
                                added = true;
                            }
                        }
                    }
                    if alias_reassigned {
                        break;
                    }
                }
                if alias_reassigned || !added {
                    break;
                }
            }
            if alias_reassigned {
                continue;
            }

            // Allow multi-block StackInstantiate as long as block `bi` is not in a CFG cycle
            // (so the C99 compound literal is only entered once and outlives all subsequent blocks).
            if Self::block_in_cycle(body, bi) {
                let mut used_outside = false;
                for (obi, block) in body.blocks.iter().enumerate() {
                    if obi == bi {
                        continue;
                    }
                    for stmt in &block.statements {
                        let hits = match stmt {
                            Statement::Assign(lval, rval) => {
                                let lhits = match lval {
                                    Lvalue::Local(l)
                                    | Lvalue::FieldAccess(l, _)
                                    | Lvalue::EnumFieldAccess(l, _, _) => aliases.contains(l),
                                };
                                lhits || Self::rvalue_uses_any(rval, &aliases)
                            }
                            Statement::GlobalWrite(_, l) => aliases.contains(l),
                            Statement::BoxSet(cell, val) => {
                                aliases.contains(cell) || aliases.contains(val)
                            }
                            Statement::Retain(_) | Statement::Release(_) | Statement::Line(_) => {
                                false
                            }
                        };
                        if hits {
                            used_outside = true;
                            break;
                        }
                    }
                    if let Some(term) = &block.terminator {
                        let thits = match term {
                            Terminator::Return(l) => aliases.contains(l),
                            Terminator::Branch { cond, .. } => aliases.contains(cond),
                            Terminator::Goto(_) => false,
                        };
                        if thits {
                            used_outside = true;
                        }
                    }
                    if used_outside {
                        break;
                    }
                }
                if used_outside {
                    continue;
                }
            }

            // Check escape across all blocks in the body using summaries.
            let mut escapes = false;
            'escape_scan: for block in &body.blocks {
                for stmt in &block.statements {
                    match stmt {
                        Statement::GlobalWrite(_, l) if aliases.contains(l) => {
                            escapes = true;
                            break 'escape_scan;
                        }
                        Statement::BoxSet(cell, val)
                            if aliases.contains(cell) || aliases.contains(val) =>
                        {
                            escapes = true;
                            break 'escape_scan;
                        }
                        Statement::Assign(lval, rval) => {
                            if matches!(
                                lval,
                                Lvalue::FieldAccess(_, _) | Lvalue::EnumFieldAccess(_, _, _)
                            ) && Self::rvalue_uses_any(rval, &aliases)
                            {
                                escapes = true;
                                break 'escape_scan;
                            }
                            match rval {
                                Rvalue::Use(_)
                                | Rvalue::FieldAccess(_, _)
                                | Rvalue::OptionalFieldAccess(_, _)
                                | Rvalue::OptionIsSome(_)
                                | Rvalue::ResultIsOk(_)
                                | Rvalue::BinaryOp(
                                    pace_ast::BinaryOp::EqEq | pace_ast::BinaryOp::NotEq,
                                    _,
                                    _,
                                ) => {}
                                Rvalue::GlobalCall(name, args) => {
                                    if let Some(ps) = summaries.get(name) {
                                        for (idx, a) in args.iter().enumerate() {
                                            if aliases.contains(a)
                                                && !ps.get(idx).copied().unwrap_or(false)
                                            {
                                                escapes = true;
                                                break 'escape_scan;
                                            }
                                        }
                                    } else if args.iter().any(|a| aliases.contains(a)) {
                                        escapes = true;
                                        break 'escape_scan;
                                    }
                                }
                                Rvalue::VirtualCall(vidx, obj, args) => {
                                    let mut obj_safe = true;
                                    let mut arg_safe = vec![true; args.len()];
                                    let mut found_any = false;
                                    for vt in vtables.clone() {
                                        if let Some(entry) = vt.get(*vidx) {
                                            found_any = true;
                                            if let Some(ps) = summaries.get(&entry.mangled_name) {
                                                if !ps.first().copied().unwrap_or(false) {
                                                    obj_safe = false;
                                                }
                                                for (i, s) in arg_safe.iter_mut().enumerate() {
                                                    if !ps.get(i + 1).copied().unwrap_or(false) {
                                                        *s = false;
                                                    }
                                                }
                                            } else {
                                                obj_safe = false;
                                                arg_safe.fill(false);
                                            }
                                        }
                                    }
                                    if !found_any {
                                        obj_safe = false;
                                        arg_safe.fill(false);
                                    }
                                    if aliases.contains(obj) && !obj_safe {
                                        escapes = true;
                                        break 'escape_scan;
                                    }
                                    for (i, a) in args.iter().enumerate() {
                                        if aliases.contains(a) && !arg_safe[i] {
                                            escapes = true;
                                            break 'escape_scan;
                                        }
                                    }
                                }
                                other => {
                                    if Self::rvalue_uses_any(other, &aliases) {
                                        escapes = true;
                                        break 'escape_scan;
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
                if let Some(Terminator::Return(l)) = &block.terminator
                    && aliases.contains(l)
                {
                    escapes = true;
                    break 'escape_scan;
                }
            }
            let _ = &fn_map;

            if !escapes {
                if trivial_classes.contains(&cid) {
                    stack_inst_sites.insert((bi, si));
                    stack_locals.extend(aliases);
                } else {
                    // Non-trivial class (RC/struct fields or custom deinit):
                    // safe when no Retain exists on aliases and at most one alias owns Release.
                    let mut has_retain = false;
                    let mut released_aliases: HashSet<Local> = HashSet::new();
                    for block in &body.blocks {
                        for stmt in &block.statements {
                            match stmt {
                                Statement::Retain(Lvalue::Local(l)) if aliases.contains(l) => {
                                    has_retain = true;
                                }
                                Statement::Release(Lvalue::Local(l)) if aliases.contains(l) => {
                                    released_aliases.insert(*l);
                                }
                                _ => {}
                            }
                        }
                    }
                    if !has_retain && released_aliases.len() <= 1 {
                        stack_inst_sites.insert((bi, si));
                        for l in released_aliases {
                            stack_deinit_locals.insert(l, cid);
                        }
                    }
                }
            }
        }

        let changed = !stack_inst_sites.is_empty();
        // Apply StackInstantiate and elide Retain/Release on stack_locals
        for (bi, si) in stack_inst_sites {
            if let Statement::Assign(_, rval) = &mut body.blocks[bi].statements[si]
                && let Rvalue::Instantiate(ty, fields) = std::mem::replace(
                    rval,
                    Rvalue::Constant(crate::mir::Constant::Int("0".to_string())),
                )
            {
                *rval = Rvalue::StackInstantiate(ty, fields);
            }
        }

        if !stack_deinit_locals.is_empty() {
            let void_local = Local(body.locals.len() as u32);
            body.locals.push(Ty::Void);
            for block in &mut body.blocks {
                for stmt in &mut block.statements {
                    if let Statement::Release(Lvalue::Local(l)) = stmt
                        && let Some(cid) = stack_deinit_locals.get(l)
                    {
                        *stmt = Statement::Assign(
                            Lvalue::Local(void_local),
                            Rvalue::GlobalCall(format!("pace_{}_deinit", cid.0), vec![*l]),
                        );
                    }
                }
            }
        }

        if !stack_locals.is_empty() {
            for block in &mut body.blocks {
                block.statements.retain(|stmt| match stmt {
                    Statement::Retain(Lvalue::Local(l)) | Statement::Release(Lvalue::Local(l)) => {
                        !stack_locals.contains(l)
                    }
                    _ => true,
                });
            }
        }
        changed
    }

    fn is_arc_release_ty(ty: &Ty) -> bool {
        match ty {
            Ty::Class(_)
            | Ty::Actor(_)
            | Ty::DynTrait(_)
            | Ty::String
            | Ty::List(_)
            | Ty::Map(_, _)
            | Ty::Set(_)
            | Ty::StringBuilder
            | Ty::Bytes
            | Ty::Any
            | Ty::Closure(_, _)
            | Ty::Future(_)
            | Ty::Weak(_) => true,
            Ty::Optional(inner) => matches!(
                inner.as_ref(),
                Ty::Void
                    | Ty::Class(_)
                    | Ty::Actor(_)
                    | Ty::DynTrait(_)
                    | Ty::String
                    | Ty::List(_)
                    | Ty::Map(_, _)
                    | Ty::Set(_)
                    | Ty::StringBuilder
                    | Ty::Bytes
                    | Ty::Any
                    | Ty::Closure(_, _)
                    | Ty::Future(_)
                    | Ty::Weak(_)
            ),
            _ => false,
        }
    }

    fn collect_strict_use_aliases(
        body: &MirBody,
        root: Local,
        def_counts: &HashMap<Local, usize>,
    ) -> Option<HashSet<Local>> {
        if def_counts.get(&root).copied().unwrap_or(0) != 1 {
            return None;
        }
        let mut aliases = HashSet::from([root]);
        loop {
            let mut added = false;
            for block in &body.blocks {
                for stmt in &block.statements {
                    if let Statement::Assign(Lvalue::Local(dst), Rvalue::Use(src)) = stmt
                        && aliases.contains(src)
                    {
                        if def_counts.get(dst).copied().unwrap_or(0) != 1 {
                            return None;
                        }
                        if aliases.insert(*dst) {
                            added = true;
                        }
                    }
                }
            }
            if !added {
                break;
            }
        }
        Some(aliases)
    }

    fn aliases_used_outside_block(body: &MirBody, bi: usize, aliases: &HashSet<Local>) -> bool {
        for (obi, block) in body.blocks.iter().enumerate() {
            if obi == bi {
                continue;
            }
            for stmt in &block.statements {
                let hits = match stmt {
                    Statement::Assign(lval, rval) => {
                        let lhits = match lval {
                            Lvalue::Local(l)
                            | Lvalue::FieldAccess(l, _)
                            | Lvalue::EnumFieldAccess(l, _, _) => aliases.contains(l),
                        };
                        lhits || Self::rvalue_uses_any(rval, aliases)
                    }
                    Statement::GlobalWrite(_, l) => aliases.contains(l),
                    Statement::BoxSet(cell, val) => aliases.contains(cell) || aliases.contains(val),
                    Statement::Retain(_) | Statement::Release(_) | Statement::Line(_) => false,
                };
                if hits {
                    return true;
                }
            }
            if let Some(term) = &block.terminator {
                let thits = match term {
                    Terminator::Return(l) => aliases.contains(l),
                    Terminator::Branch { cond, .. } => aliases.contains(cond),
                    Terminator::Goto(_) => false,
                };
                if thits {
                    return true;
                }
            }
        }
        false
    }

    /// Promotes non-escaping `MakeClosure` allocations to `StackMakeClosure`,
    /// eliminating both `PaceClosure` and `__Env_*` heap allocations.
    fn promote_closures_in_body<'a>(
        body: &mut MirBody,
        summaries: &HashMap<String, Vec<bool>>,
        vtables: impl Iterator<Item = &'a Vec<pace_ty::VTableEntry>> + Clone,
        closure_env_has_rc: &HashSet<String>,
    ) -> bool {
        let mut def_counts: HashMap<Local, usize> = HashMap::new();
        let mut candidates: Vec<(usize, usize, Local, String)> = Vec::new();
        for (bi, block) in body.blocks.iter().enumerate() {
            for (si, stmt) in block.statements.iter().enumerate() {
                if let Statement::Assign(Lvalue::Local(dst), rval) = stmt {
                    *def_counts.entry(*dst).or_insert(0) += 1;
                    if let Rvalue::MakeClosure(name, _) = rval {
                        candidates.push((bi, si, *dst, name.clone()));
                    }
                }
            }
        }

        let mut stack_sites: HashSet<(usize, usize)> = HashSet::new();
        let mut elide_rc_locals: HashSet<Local> = HashSet::new();
        let mut deinit_closure_locals: HashMap<Local, String> = HashMap::new();

        for (bi, si, cand, func_name) in candidates {
            let Some(aliases) = Self::collect_strict_use_aliases(body, cand, &def_counts) else {
                continue;
            };
            if Self::block_in_cycle(body, bi)
                && Self::aliases_used_outside_block(body, bi, &aliases)
            {
                continue;
            }

            let mut escapes = false;
            'escape_scan: for block in &body.blocks {
                for stmt in &block.statements {
                    match stmt {
                        Statement::GlobalWrite(_, l) if aliases.contains(l) => {
                            escapes = true;
                            break 'escape_scan;
                        }
                        Statement::BoxSet(cell, val)
                            if aliases.contains(cell) || aliases.contains(val) =>
                        {
                            escapes = true;
                            break 'escape_scan;
                        }
                        Statement::Assign(lval, rval) => {
                            if matches!(
                                lval,
                                Lvalue::FieldAccess(_, _) | Lvalue::EnumFieldAccess(_, _, _)
                            ) && Self::rvalue_uses_any(rval, &aliases)
                            {
                                escapes = true;
                                break 'escape_scan;
                            }
                            match rval {
                                Rvalue::Use(_)
                                | Rvalue::OptionIsSome(_)
                                | Rvalue::BinaryOp(
                                    pace_ast::BinaryOp::EqEq | pace_ast::BinaryOp::NotEq,
                                    _,
                                    _,
                                ) => {}
                                Rvalue::Call(_callee, args) => {
                                    // Direct invocation of the closure as callee does not escape it;
                                    // passing the closure as an argument to another closure may escape it.
                                    if args.iter().any(|a| aliases.contains(a)) {
                                        escapes = true;
                                        break 'escape_scan;
                                    }
                                }
                                Rvalue::GlobalCall(name, args) => {
                                    if let Some(ps) = summaries.get(name) {
                                        for (idx, a) in args.iter().enumerate() {
                                            if aliases.contains(a)
                                                && !ps.get(idx).copied().unwrap_or(false)
                                            {
                                                escapes = true;
                                                break 'escape_scan;
                                            }
                                        }
                                    } else if args.iter().any(|a| aliases.contains(a)) {
                                        escapes = true;
                                        break 'escape_scan;
                                    }
                                }
                                Rvalue::VirtualCall(vidx, obj, args) => {
                                    let mut obj_safe = true;
                                    let mut arg_safe = vec![true; args.len()];
                                    let mut found_any = false;
                                    for vt in vtables.clone() {
                                        if let Some(entry) = vt.get(*vidx) {
                                            found_any = true;
                                            if let Some(ps) = summaries.get(&entry.mangled_name) {
                                                if !ps.first().copied().unwrap_or(false) {
                                                    obj_safe = false;
                                                }
                                                for (i, s) in arg_safe.iter_mut().enumerate() {
                                                    if !ps.get(i + 1).copied().unwrap_or(false) {
                                                        *s = false;
                                                    }
                                                }
                                            } else {
                                                obj_safe = false;
                                                arg_safe.fill(false);
                                            }
                                        }
                                    }
                                    if !found_any {
                                        obj_safe = false;
                                        arg_safe.fill(false);
                                    }
                                    if aliases.contains(obj) && !obj_safe {
                                        escapes = true;
                                        break 'escape_scan;
                                    }
                                    for (i, a) in args.iter().enumerate() {
                                        if aliases.contains(a) && !arg_safe[i] {
                                            escapes = true;
                                            break 'escape_scan;
                                        }
                                    }
                                }
                                other => {
                                    if Self::rvalue_uses_any(other, &aliases) {
                                        escapes = true;
                                        break 'escape_scan;
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
                if let Some(Terminator::Return(l)) = &block.terminator
                    && aliases.contains(l)
                {
                    escapes = true;
                    break 'escape_scan;
                }
            }

            if !escapes {
                let mut has_retain = false;
                let mut released_aliases: HashSet<Local> = HashSet::new();
                for block in &body.blocks {
                    for stmt in &block.statements {
                        match stmt {
                            Statement::Retain(Lvalue::Local(l)) if aliases.contains(l) => {
                                has_retain = true;
                            }
                            Statement::Release(Lvalue::Local(l)) if aliases.contains(l) => {
                                released_aliases.insert(*l);
                            }
                            _ => {}
                        }
                    }
                }
                if !has_retain && released_aliases.len() <= 1 {
                    stack_sites.insert((bi, si));
                    if closure_env_has_rc.contains(&func_name) {
                        for l in released_aliases {
                            deinit_closure_locals.insert(l, func_name.clone());
                        }
                    } else {
                        elide_rc_locals.extend(aliases);
                    }
                }
            }
        }

        if stack_sites.is_empty() {
            return false;
        }
        for (bi, si) in stack_sites {
            if let Statement::Assign(_, rval) = &mut body.blocks[bi].statements[si]
                && let Rvalue::MakeClosure(name, caps) = std::mem::replace(
                    rval,
                    Rvalue::Constant(crate::mir::Constant::Int("0".to_string())),
                )
            {
                *rval = Rvalue::StackMakeClosure(name, caps);
            }
        }
        if !deinit_closure_locals.is_empty() {
            let void_local = Local(body.locals.len() as u32);
            body.locals.push(Ty::Void);
            for block in &mut body.blocks {
                for stmt in &mut block.statements {
                    if let Statement::Release(Lvalue::Local(l)) = stmt
                        && let Some(func_name) = deinit_closure_locals.get(l)
                    {
                        *stmt = Statement::Assign(
                            Lvalue::Local(void_local),
                            Rvalue::GlobalCall(
                                format!("__Env_{}_deinit_closure", func_name),
                                vec![*l],
                            ),
                        );
                    }
                }
            }
        }
        if !elide_rc_locals.is_empty() {
            for block in &mut body.blocks {
                block.statements.retain(|stmt| match stmt {
                    Statement::Retain(Lvalue::Local(l)) | Statement::Release(Lvalue::Local(l)) => {
                        !elide_rc_locals.contains(l)
                    }
                    _ => true,
                });
            }
        }
        true
    }

    /// Promotes non-escaping `BoxNew` cells to `StackBoxNew` when all uses are local
    /// `BoxGet` / `BoxSet` (or `Use` aliases).
    fn promote_boxes_in_body(body: &mut MirBody) -> bool {
        let mut def_counts: HashMap<Local, usize> = HashMap::new();
        let mut candidates: Vec<(usize, usize, Local, Local)> = Vec::new();
        for (bi, block) in body.blocks.iter().enumerate() {
            for (si, stmt) in block.statements.iter().enumerate() {
                if let Statement::Assign(Lvalue::Local(dst), rval) = stmt {
                    *def_counts.entry(*dst).or_insert(0) += 1;
                    if let Rvalue::BoxNew(src) = rval {
                        candidates.push((bi, si, *dst, *src));
                    }
                }
            }
        }

        let mut stack_sites: HashSet<(usize, usize)> = HashSet::new();
        let mut elide_rc_locals: HashSet<Local> = HashSet::new();
        let mut deinit_box_locals: HashSet<Local> = HashSet::new();

        for (bi, si, cand, src) in candidates {
            let Some(aliases) = Self::collect_strict_use_aliases(body, cand, &def_counts) else {
                continue;
            };
            if Self::block_in_cycle(body, bi)
                && Self::aliases_used_outside_block(body, bi, &aliases)
            {
                continue;
            }

            let mut escapes = false;
            'escape_scan: for block in &body.blocks {
                for stmt in &block.statements {
                    match stmt {
                        Statement::GlobalWrite(_, l) if aliases.contains(l) => {
                            escapes = true;
                            break 'escape_scan;
                        }
                        Statement::BoxSet(_cell, val) if aliases.contains(val) => {
                            escapes = true;
                            break 'escape_scan;
                        }
                        Statement::Assign(lval, rval) => {
                            if matches!(
                                lval,
                                Lvalue::FieldAccess(_, _) | Lvalue::EnumFieldAccess(_, _, _)
                            ) && Self::rvalue_uses_any(rval, &aliases)
                            {
                                escapes = true;
                                break 'escape_scan;
                            }
                            match rval {
                                Rvalue::Use(_) | Rvalue::BoxGet(_, _) => {}
                                other => {
                                    if Self::rvalue_uses_any(other, &aliases) {
                                        escapes = true;
                                        break 'escape_scan;
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
                if let Some(Terminator::Return(l)) = &block.terminator
                    && aliases.contains(l)
                {
                    escapes = true;
                    break 'escape_scan;
                }
            }

            if !escapes {
                let mut has_retain = false;
                let mut released_aliases: HashSet<Local> = HashSet::new();
                for block in &body.blocks {
                    for stmt in &block.statements {
                        match stmt {
                            Statement::Retain(Lvalue::Local(l)) if aliases.contains(l) => {
                                has_retain = true;
                            }
                            Statement::Release(Lvalue::Local(l)) if aliases.contains(l) => {
                                released_aliases.insert(*l);
                            }
                            _ => {}
                        }
                    }
                }
                if !has_retain && released_aliases.len() <= 1 {
                    stack_sites.insert((bi, si));
                    let src_is_rc = body
                        .locals
                        .get(src.0 as usize)
                        .is_some_and(Self::is_arc_release_ty);
                    if src_is_rc {
                        deinit_box_locals.extend(released_aliases);
                    } else {
                        elide_rc_locals.extend(aliases);
                    }
                }
            }
        }

        if stack_sites.is_empty() {
            return false;
        }
        for (bi, si) in stack_sites {
            if let Statement::Assign(_, rval) = &mut body.blocks[bi].statements[si]
                && let Rvalue::BoxNew(src) = std::mem::replace(
                    rval,
                    Rvalue::Constant(crate::mir::Constant::Int("0".to_string())),
                )
            {
                *rval = Rvalue::StackBoxNew(src);
            }
        }
        if !deinit_box_locals.is_empty() {
            let void_local = Local(body.locals.len() as u32);
            body.locals.push(Ty::Void);
            for block in &mut body.blocks {
                for stmt in &mut block.statements {
                    if let Statement::Release(Lvalue::Local(l)) = stmt
                        && deinit_box_locals.contains(l)
                    {
                        *stmt = Statement::Assign(
                            Lvalue::Local(void_local),
                            Rvalue::GlobalCall("pace_box_rc_deinit".to_string(), vec![*l]),
                        );
                    }
                }
            }
        }
        if !elide_rc_locals.is_empty() {
            for block in &mut body.blocks {
                block.statements.retain(|stmt| match stmt {
                    Statement::Retain(Lvalue::Local(l)) | Statement::Release(Lvalue::Local(l)) => {
                        !elide_rc_locals.contains(l)
                    }
                    _ => true,
                });
            }
        }
        true
    }

    fn block_in_cycle(body: &MirBody, start: usize) -> bool {
        let mut visited = HashSet::new();
        let mut stack = Vec::new();
        if let Some(term) = &body.blocks[start].terminator {
            match term {
                Terminator::Goto(t) => stack.push(t.0 as usize),
                Terminator::Branch {
                    then_block,
                    else_block,
                    ..
                } => {
                    stack.push(then_block.0 as usize);
                    stack.push(else_block.0 as usize);
                }
                Terminator::Return(_) => {}
            }
        }
        while let Some(bb) = stack.pop() {
            if bb == start {
                return true;
            }
            if bb >= body.blocks.len() || !visited.insert(bb) {
                continue;
            }
            if let Some(term) = &body.blocks[bb].terminator {
                match term {
                    Terminator::Goto(t) => stack.push(t.0 as usize),
                    Terminator::Branch {
                        then_block,
                        else_block,
                        ..
                    } => {
                        stack.push(then_block.0 as usize);
                        stack.push(else_block.0 as usize);
                    }
                    Terminator::Return(_) => {}
                }
            }
        }
        false
    }

    fn collect_use_aliases(blocks: &[crate::mir::BasicBlock], root: Local) -> HashSet<Local> {
        let mut aliases = HashSet::from([root]);
        loop {
            let mut added = false;
            for block in blocks {
                for stmt in &block.statements {
                    if let Statement::Assign(Lvalue::Local(dst), Rvalue::Use(src)) = stmt
                        && ((aliases.contains(src) && aliases.insert(*dst))
                            || (aliases.contains(dst) && aliases.insert(*src)))
                    {
                        added = true;
                    }
                }
            }
            if !added {
                break;
            }
        }
        aliases
    }

    fn is_readonly_list_builtin(name: &str) -> bool {
        matches!(
            name,
            "pace_list_len"
                | "pace_list_get"
                | "pace_list_is_empty"
                | "pace_list_contains"
                | "pace_list_index_of"
                | "pace_list_last_index_of"
        )
    }

    fn is_readonly_elem_builtin(name: &str) -> bool {
        matches!(
            name,
            "pace_list_len"
                | "pace_string_len"
                | "pace_map_len"
                | "pace_set_len"
                | "pace_print_int"
                | "pace_print_float"
                | "pace_print_bool"
                | "pace_print_string"
                | "pace_println_int"
                | "pace_println_float"
                | "pace_println_bool"
                | "pace_println_string"
        )
    }

    /// Elides `Retain` + `Release` pairs on borrowed `ListGet` elements within a basic block
    /// when the element does not escape and the list is not mutated between `Retain` and `Release`.
    fn elide_borrowed_list_reads(
        body: &mut MirBody,
        summaries: &HashMap<String, Vec<bool>>,
    ) -> bool {
        let mut def_counts: HashMap<Local, usize> = HashMap::new();
        for block in &body.blocks {
            for stmt in &block.statements {
                if let Statement::Assign(Lvalue::Local(dst), _) = stmt {
                    *def_counts.entry(*dst).or_insert(0) += 1;
                }
            }
        }

        let mut all_to_remove: Vec<(usize, HashSet<usize>)> = Vec::new();
        for (bi, block) in body.blocks.iter().enumerate() {
            let mut to_remove: HashSet<usize> = HashSet::new();
            let stmts = &block.statements;
            for i in 0..stmts.len() {
                let Statement::Assign(Lvalue::Local(elem), Rvalue::ListGet(list_local, _)) =
                    stmts[i]
                else {
                    continue;
                };
                if def_counts.get(&elem).copied().unwrap_or(0) != 1 || elem == list_local {
                    continue;
                }
                let Some(Statement::Retain(Lvalue::Local(r_local))) = stmts.get(i + 1) else {
                    continue;
                };
                if *r_local != elem {
                    continue;
                }

                let list_aliases = Self::collect_use_aliases(&body.blocks, list_local);
                let elem_set = HashSet::from([elem]);

                // Find matching Release(elem) in the same block.
                let mut rel_idx = None;
                let mut safe = true;
                for (j, s) in stmts.iter().enumerate().skip(i + 2) {
                    if matches!(s, Statement::Release(Lvalue::Local(l)) if *l == elem) {
                        rel_idx = Some(j);
                        break;
                    }
                    // Ensure list_local (and its aliases) is not mutated or released,
                    // and elem does not escape before Release.
                    match s {
                        Statement::Assign(lval, rval) => {
                            if matches!(
                                lval,
                                Lvalue::FieldAccess(_, _) | Lvalue::EnumFieldAccess(_, _, _)
                            ) && Self::rvalue_uses_any(rval, &elem_set)
                            {
                                safe = false;
                                break;
                            }
                            if matches!(rval, Rvalue::ListSet(l, _, _) if list_aliases.contains(l))
                            {
                                safe = false;
                                break;
                            }
                            let uses_elem = Self::rvalue_uses_any(rval, &elem_set);
                            let uses_list = Self::rvalue_uses_any(rval, &list_aliases);
                            match rval {
                                Rvalue::FieldAccess(_, _)
                                | Rvalue::OptionalFieldAccess(_, _)
                                | Rvalue::OptionIsSome(_)
                                | Rvalue::ResultIsOk(_)
                                | Rvalue::UnaryOp(_, _)
                                | Rvalue::BinaryOp(_, _, _) => {}
                                Rvalue::BuiltinCall(name, _) => {
                                    if (uses_list && !Self::is_readonly_list_builtin(name))
                                        || (uses_elem && !Self::is_readonly_elem_builtin(name))
                                    {
                                        safe = false;
                                    }
                                }
                                Rvalue::GlobalCall(name, args) if !uses_list => {
                                    if let Some(ps) = summaries.get(name) {
                                        for (idx, a) in args.iter().enumerate() {
                                            if *a == elem && !ps.get(idx).copied().unwrap_or(false)
                                            {
                                                safe = false;
                                                break;
                                            }
                                        }
                                    } else if uses_elem {
                                        safe = false;
                                    }
                                }
                                _ if uses_elem || uses_list => {
                                    safe = false;
                                }
                                _ => {}
                            }
                            if !safe {
                                break;
                            }
                        }
                        Statement::GlobalWrite(_, l) if *l == elem || list_aliases.contains(l) => {
                            safe = false;
                            break;
                        }
                        Statement::BoxSet(c, v) if *c == elem || *v == elem => {
                            safe = false;
                            break;
                        }
                        Statement::Release(Lvalue::Local(l)) if list_aliases.contains(l) => {
                            safe = false;
                            break;
                        }
                        _ => {}
                    }
                }

                let Some(rel_i) = rel_idx else { continue };
                if !safe {
                    continue;
                }

                // Ensure elem is not used after rel_i in this block or its terminator.
                let used_after = stmts.iter().skip(rel_i + 1).any(|s| match s {
                    Statement::Assign(lval, rval) => {
                        let lh = match lval {
                            Lvalue::Local(l)
                            | Lvalue::FieldAccess(l, _)
                            | Lvalue::EnumFieldAccess(l, _, _) => *l == elem,
                        };
                        lh || Self::rvalue_uses_any(rval, &elem_set)
                    }
                    Statement::GlobalWrite(_, l) => *l == elem,
                    Statement::BoxSet(c, v) => *c == elem || *v == elem,
                    Statement::Retain(lval) | Statement::Release(lval) => match lval {
                        Lvalue::Local(l)
                        | Lvalue::FieldAccess(l, _)
                        | Lvalue::EnumFieldAccess(l, _, _) => *l == elem,
                    },
                    Statement::Line(_) => false,
                }) || match &block.terminator {
                    Some(Terminator::Return(l)) => *l == elem,
                    Some(Terminator::Branch { cond, .. }) => *cond == elem,
                    _ => false,
                };

                if !used_after {
                    to_remove.insert(i + 1);
                    to_remove.insert(rel_i);
                }
            }
            if !to_remove.is_empty() {
                all_to_remove.push((bi, to_remove));
            }
        }

        let mut changed = false;
        for (bi, to_remove) in all_to_remove {
            let mut idx = 0usize;
            body.blocks[bi].statements.retain(|_| {
                let keep = !to_remove.contains(&idx);
                idx += 1;
                keep
            });
            changed = true;
        }
        changed
    }
}

impl Default for EscapeAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mir::{BasicBlock, BasicBlockId, Constant};

    fn make_trivial_program(functions: Vec<MirFunction>, main_body: MirBody) -> MirProgram {
        let cid = HirId(1);
        let mut class_defs = HashMap::new();
        class_defs.insert(
            cid,
            vec![pace_ty::ResolvedField {
                name: "x".to_string(),
                ty: Ty::Int,
                is_mut: true,
                is_private: false,
            }],
        );
        MirProgram {
            extern_functions: vec![],
            link_libs: vec![],
            extern_consts: vec![],
            functions,
            main_body,
            global_vars: vec![],
            function_modules: std::collections::HashMap::new(),
            function_spans: std::collections::HashMap::new(),
            thread_local_locals: std::collections::HashMap::new(),
            struct_defs: HashMap::new(),
            class_defs,
            class_vtables: HashMap::new(),
            trait_vtables: HashMap::new(),
            trait_impls: Vec::new(),
            enum_defs: HashMap::new(),
            type_layouts: Default::default(),
            actor_defs: HashSet::new(),
            class_parents: HashMap::new(),
        }
    }

    #[test]
    fn test_escape_reassigned_alias_not_stack_allocated() {
        let cid = HirId(1);
        // local 0: cond (Bool), local 1: _tmp0, local 2: p (def_count == 2), local 3: _tmp1
        let func = MirFunction {
            name: "make_pt".to_string(),
            params: vec![Local(0)],
            return_type: Ty::Class(cid),
            is_async: false,
            is_inline: false,
            env_layout: None,
            body: MirBody {
                locals: vec![Ty::Bool, Ty::Class(cid), Ty::Class(cid), Ty::Class(cid)],
                blocks: vec![
                    BasicBlock {
                        statements: vec![
                            Statement::Assign(
                                Lvalue::Local(Local(1)),
                                Rvalue::Instantiate(Ty::Class(cid), vec![]),
                            ),
                            Statement::Assign(Lvalue::Local(Local(2)), Rvalue::Use(Local(1))),
                            Statement::Retain(Lvalue::Local(Local(2))),
                        ],
                        terminator: Some(Terminator::Branch {
                            cond: Local(0),
                            then_block: BasicBlockId(1),
                            else_block: BasicBlockId(2),
                        }),
                    },
                    BasicBlock {
                        statements: vec![
                            Statement::Assign(
                                Lvalue::Local(Local(3)),
                                Rvalue::Instantiate(Ty::Class(cid), vec![]),
                            ),
                            Statement::Release(Lvalue::Local(Local(2))),
                            Statement::Assign(Lvalue::Local(Local(2)), Rvalue::Use(Local(3))),
                        ],
                        terminator: Some(Terminator::Goto(BasicBlockId(2))),
                    },
                    BasicBlock {
                        statements: vec![],
                        terminator: Some(Terminator::Return(Local(2))),
                    },
                ],
            },
        };

        let mut prog = make_trivial_program(
            vec![func],
            MirBody {
                blocks: vec![BasicBlock {
                    statements: vec![],
                    terminator: Some(Terminator::Return(Local(0))),
                }],
                locals: vec![Ty::Int],
            },
        );
        EscapeAnalyzer::new().optimize_program(&mut prog);

        assert!(matches!(
            prog.functions[0].body.blocks[0].statements[0],
            Statement::Assign(_, Rvalue::Instantiate(_, _))
        ));
        assert!(matches!(
            prog.functions[0].body.blocks[1].statements[0],
            Statement::Assign(_, Rvalue::Instantiate(_, _))
        ));
    }

    #[test]
    fn test_escape_callee_with_retain_prevents_stack_instantiation() {
        let cid = HirId(1);
        let reader = MirFunction {
            name: "read_pt".to_string(),
            params: vec![Local(0)],
            return_type: Ty::Int,
            is_async: false,
            is_inline: false,
            env_layout: None,
            body: MirBody {
                locals: vec![Ty::Class(cid), Ty::Class(cid), Ty::Int],
                blocks: vec![BasicBlock {
                    statements: vec![
                        Statement::Assign(Lvalue::Local(Local(1)), Rvalue::Use(Local(0))),
                        Statement::Retain(Lvalue::Local(Local(1))),
                        Statement::Assign(
                            Lvalue::Local(Local(2)),
                            Rvalue::FieldAccess(Local(1), "x".to_string()),
                        ),
                        Statement::Release(Lvalue::Local(Local(1))),
                    ],
                    terminator: Some(Terminator::Return(Local(2))),
                }],
            },
        };

        let main_body = MirBody {
            locals: vec![Ty::Class(cid), Ty::Int],
            blocks: vec![BasicBlock {
                statements: vec![
                    Statement::Assign(
                        Lvalue::Local(Local(0)),
                        Rvalue::Instantiate(Ty::Class(cid), vec![]),
                    ),
                    Statement::Assign(
                        Lvalue::Local(Local(1)),
                        Rvalue::GlobalCall("read_pt".to_string(), vec![Local(0)]),
                    ),
                    Statement::Release(Lvalue::Local(Local(0))),
                ],
                terminator: Some(Terminator::Return(Local(1))),
            }],
        };

        let mut prog = make_trivial_program(vec![reader], main_body);
        EscapeAnalyzer::new().optimize_program(&mut prog);

        assert!(matches!(
            prog.main_body.blocks[0].statements[0],
            Statement::Assign(_, Rvalue::Instantiate(_, _))
        ));
    }

    #[test]
    fn test_escape_non_escaping_local_stays_stack_allocated() {
        let cid = HirId(1);
        let getter = MirFunction {
            name: "sum_pt".to_string(),
            params: vec![Local(0)],
            return_type: Ty::Int,
            is_async: false,
            is_inline: false,
            env_layout: None,
            body: MirBody {
                locals: vec![Ty::Class(cid), Ty::Int],
                blocks: vec![BasicBlock {
                    statements: vec![Statement::Assign(
                        Lvalue::Local(Local(1)),
                        Rvalue::FieldAccess(Local(0), "x".to_string()),
                    )],
                    terminator: Some(Terminator::Return(Local(1))),
                }],
            },
        };

        let main_body = MirBody {
            locals: vec![Ty::Class(cid), Ty::Int, Ty::Int],
            blocks: vec![BasicBlock {
                statements: vec![
                    Statement::Assign(
                        Lvalue::Local(Local(2)),
                        Rvalue::Constant(Constant::Int("7".to_string())),
                    ),
                    Statement::Assign(
                        Lvalue::Local(Local(0)),
                        Rvalue::Instantiate(Ty::Class(cid), vec![Local(2)]),
                    ),
                    Statement::Assign(
                        Lvalue::Local(Local(1)),
                        Rvalue::GlobalCall("sum_pt".to_string(), vec![Local(0)]),
                    ),
                    Statement::Release(Lvalue::Local(Local(0))),
                ],
                terminator: Some(Terminator::Return(Local(1))),
            }],
        };

        let mut prog = make_trivial_program(vec![getter], main_body);
        EscapeAnalyzer::new().optimize_program(&mut prog);

        assert!(matches!(
            prog.main_body.blocks[0].statements[1],
            Statement::Assign(_, Rvalue::StackInstantiate(_, _))
        ));
    }

    #[test]
    fn test_escape_multi_block_and_pure_check() {
        let cid = HirId(1);
        let main_body = MirBody {
            locals: vec![Ty::Class(cid), Ty::Bool, Ty::Int],
            blocks: vec![
                BasicBlock {
                    statements: vec![
                        Statement::Assign(
                            Lvalue::Local(Local(2)),
                            Rvalue::Constant(Constant::Int("7".to_string())),
                        ),
                        Statement::Assign(
                            Lvalue::Local(Local(0)),
                            Rvalue::Instantiate(Ty::Class(cid), vec![Local(2)]),
                        ),
                        Statement::Assign(Lvalue::Local(Local(1)), Rvalue::OptionIsSome(Local(0))),
                    ],
                    terminator: Some(Terminator::Branch {
                        cond: Local(1),
                        then_block: BasicBlockId(1),
                        else_block: BasicBlockId(2),
                    }),
                },
                BasicBlock {
                    statements: vec![Statement::Assign(
                        Lvalue::Local(Local(2)),
                        Rvalue::FieldAccess(Local(0), "x".to_string()),
                    )],
                    terminator: Some(Terminator::Goto(BasicBlockId(2))),
                },
                BasicBlock {
                    statements: vec![Statement::Release(Lvalue::Local(Local(0)))],
                    terminator: Some(Terminator::Return(Local(2))),
                },
            ],
        };

        let mut prog = make_trivial_program(vec![], main_body);
        assert!(EscapeAnalyzer::new().optimize_program(&mut prog));
        assert!(matches!(
            prog.main_body.blocks[0].statements[1],
            Statement::Assign(_, Rvalue::StackInstantiate(_, _))
        ));
    }

    #[test]
    fn test_elides_borrowed_list_get_retain_release() {
        let mut prog = MirProgram {
            extern_functions: vec![],
            link_libs: vec![],
            extern_consts: vec![],
            functions: vec![],
            main_body: MirBody {
                locals: vec![Ty::List(Box::new(Ty::String)), Ty::Int, Ty::String, Ty::Int],
                blocks: vec![BasicBlock {
                    statements: vec![
                        Statement::Assign(
                            Lvalue::Local(Local(2)),
                            Rvalue::ListGet(Local(0), Local(1)),
                        ),
                        Statement::Retain(Lvalue::Local(Local(2))),
                        Statement::Assign(
                            Lvalue::Local(Local(3)),
                            Rvalue::FieldAccess(Local(2), "len".to_string()),
                        ),
                        Statement::Release(Lvalue::Local(Local(2))),
                    ],
                    terminator: Some(Terminator::Return(Local(3))),
                }],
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

        assert!(EscapeAnalyzer::new().optimize_program(&mut prog));
        let stmts = &prog.main_body.blocks[0].statements;
        assert!(!stmts.iter().any(|s| matches!(s, Statement::Retain(_))));
        assert!(!stmts.iter().any(|s| matches!(s, Statement::Release(_))));
    }

    #[test]
    fn test_does_not_elide_across_mutating_list_builtin_or_alias() {
        let mut prog = MirProgram {
            extern_functions: vec![],
            link_libs: vec![],
            extern_consts: vec![],
            functions: vec![],
            main_body: MirBody {
                locals: vec![
                    Ty::List(Box::new(Ty::String)),
                    Ty::List(Box::new(Ty::String)),
                    Ty::Int,
                    Ty::String,
                    Ty::Void,
                    Ty::Int,
                ],
                blocks: vec![BasicBlock {
                    statements: vec![
                        Statement::Assign(Lvalue::Local(Local(1)), Rvalue::Use(Local(0))),
                        Statement::Assign(
                            Lvalue::Local(Local(3)),
                            Rvalue::ListGet(Local(0), Local(2)),
                        ),
                        Statement::Retain(Lvalue::Local(Local(3))),
                        Statement::Assign(
                            Lvalue::Local(Local(4)),
                            Rvalue::BuiltinCall("pace_list_clear".to_string(), vec![Local(1)]),
                        ),
                        Statement::Assign(
                            Lvalue::Local(Local(5)),
                            Rvalue::FieldAccess(Local(3), "len".to_string()),
                        ),
                        Statement::Release(Lvalue::Local(Local(3))),
                    ],
                    terminator: Some(Terminator::Return(Local(5))),
                }],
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

        assert!(!EscapeAnalyzer::new().optimize_program(&mut prog));
        let stmts = &prog.main_body.blocks[0].statements;
        assert!(stmts.iter().any(|s| matches!(s, Statement::Retain(_))));
        assert!(stmts.iter().any(|s| matches!(s, Statement::Release(_))));
    }

    #[test]
    fn test_stack_allocates_nontrivial_class_with_deinit_and_rc_field() {
        let cid = HirId(42);
        let mut class_defs = HashMap::new();
        class_defs.insert(
            cid,
            vec![pace_ty::ResolvedField {
                name: "label".to_string(),
                ty: Ty::String,
                is_private: false,
                is_mut: false,
            }],
        );
        let mut prog = make_trivial_program(
            vec![],
            MirBody {
                locals: vec![Ty::String, Ty::Class(cid), Ty::Int],
                blocks: vec![BasicBlock {
                    statements: vec![
                        Statement::Assign(
                            Lvalue::Local(Local(1)),
                            Rvalue::Instantiate(Ty::Class(cid), vec![Local(0)]),
                        ),
                        Statement::Release(Lvalue::Local(Local(1))),
                    ],
                    terminator: Some(Terminator::Return(Local(2))),
                }],
            },
        );
        prog.class_defs = class_defs;

        assert!(EscapeAnalyzer::new().optimize_program(&mut prog));
        let stmts = &prog.main_body.blocks[0].statements;
        assert!(matches!(
            &stmts[0],
            Statement::Assign(Lvalue::Local(Local(1)), Rvalue::StackInstantiate(Ty::Class(id), _)) if *id == cid
        ));
        assert!(matches!(
            &stmts[1],
            Statement::Assign(_, Rvalue::GlobalCall(name, args)) if name == "pace_42_deinit" && args == &vec![Local(1)]
        ));
    }

    #[test]
    fn test_thread_local_locals_excludes_escaping_in_actor_program() {
        let actor_id = HirId(99);
        let class_id = HirId(100);
        let mut class_defs = HashMap::new();
        class_defs.insert(class_id, vec![]);
        let mut actor_defs = HashSet::new();
        actor_defs.insert(actor_id);

        let sync_fn = MirFunction {
            name: "sync_work".to_string(),
            params: vec![],
            return_type: Ty::Class(class_id),
            is_async: false,
            is_inline: false,
            env_layout: None,
            body: MirBody {
                locals: vec![Ty::String, Ty::Class(class_id)],
                blocks: vec![BasicBlock {
                    statements: vec![
                        Statement::Assign(
                            Lvalue::Local(Local(0)),
                            Rvalue::Constant(crate::mir::Constant::String("\"hi\"".to_string())),
                        ),
                        Statement::Assign(
                            Lvalue::Local(Local(1)),
                            Rvalue::Instantiate(Ty::Class(class_id), vec![]),
                        ),
                    ],
                    terminator: Some(Terminator::Return(Local(1))),
                }],
            },
        };
        let mut prog = make_trivial_program(
            vec![sync_fn],
            MirBody {
                locals: vec![Ty::Int],
                blocks: vec![BasicBlock {
                    statements: vec![],
                    terminator: Some(Terminator::Return(Local(0))),
                }],
            },
        );
        prog.class_defs = class_defs;
        prog.actor_defs = actor_defs;

        EscapeAnalyzer::new().optimize_program(&mut prog);
        assert!(
            prog.thread_local_locals.is_empty(),
            "thread_local_locals must remain empty so all heap ARC stays atomic"
        );
    }

    #[test]
    fn test_promotes_non_escaping_closure_and_box_to_stack() {
        let closure_fn = MirFunction {
            name: "__closure_add".to_string(),
            params: vec![Local(0)],
            return_type: Ty::Int,
            is_async: false,
            is_inline: false,
            env_layout: Some(vec![(Local(0), Ty::Int)]),
            body: MirBody {
                locals: vec![Ty::Int],
                blocks: vec![BasicBlock {
                    statements: vec![],
                    terminator: Some(Terminator::Return(Local(0))),
                }],
            },
        };
        let rc_closure_fn = MirFunction {
            name: "__closure_rc".to_string(),
            params: vec![],
            return_type: Ty::Int,
            is_async: false,
            is_inline: false,
            env_layout: Some(vec![(Local(0), Ty::String)]),
            body: MirBody {
                locals: vec![Ty::Int],
                blocks: vec![BasicBlock {
                    statements: vec![],
                    terminator: Some(Terminator::Return(Local(0))),
                }],
            },
        };
        let main_body = MirBody {
            locals: vec![
                Ty::Int,                                       // _0
                Ty::Closure(vec![Ty::Int], Box::new(Ty::Int)), // _1 non-escaping closure
                Ty::Int,                                       // _2 call result
                Ty::String,                                    // _3 RC capture
                Ty::Closure(vec![], Box::new(Ty::Int)),        // _4 non-escaping RC closure
                Ty::Ptr(Box::new(Ty::Int)),                    // _5 non-escaping box
                Ty::Ptr(Box::new(Ty::Int)),                    // _6 escaping box
                Ty::Int,                                       // _7 box get result
            ],
            blocks: vec![BasicBlock {
                statements: vec![
                    Statement::Assign(
                        Lvalue::Local(Local(1)),
                        Rvalue::MakeClosure("__closure_add".to_string(), vec![Local(0)]),
                    ),
                    Statement::Assign(
                        Lvalue::Local(Local(2)),
                        Rvalue::Call(Local(1), vec![Local(0)]),
                    ),
                    Statement::Release(Lvalue::Local(Local(1))),
                    Statement::Assign(
                        Lvalue::Local(Local(4)),
                        Rvalue::MakeClosure("__closure_rc".to_string(), vec![Local(3)]),
                    ),
                    Statement::Assign(Lvalue::Local(Local(2)), Rvalue::Call(Local(4), vec![])),
                    Statement::Release(Lvalue::Local(Local(4))),
                    Statement::Assign(Lvalue::Local(Local(5)), Rvalue::BoxNew(Local(0))),
                    Statement::Assign(Lvalue::Local(Local(7)), Rvalue::BoxGet(Local(5), Ty::Int)),
                    Statement::BoxSet(Local(5), Local(2)),
                    Statement::Release(Lvalue::Local(Local(5))),
                    // Escaping box (returned)
                    Statement::Assign(Lvalue::Local(Local(6)), Rvalue::BoxNew(Local(0))),
                ],
                terminator: Some(Terminator::Return(Local(6))),
            }],
        };

        let mut prog = make_trivial_program(vec![closure_fn, rc_closure_fn], main_body);
        assert!(EscapeAnalyzer::new().optimize_program(&mut prog));

        let stmts = &prog.main_body.blocks[0].statements;
        assert!(stmts.iter().any(|s| matches!(
            s,
            Statement::Assign(Lvalue::Local(Local(1)), Rvalue::StackMakeClosure(n, _)) if n == "__closure_add"
        )));
        assert!(stmts.iter().any(|s| matches!(
            s,
            Statement::Assign(Lvalue::Local(Local(4)), Rvalue::StackMakeClosure(n, _)) if n == "__closure_rc"
        )));
        assert!(stmts.iter().any(|s| matches!(
            s,
            Statement::Assign(_, Rvalue::GlobalCall(n, args))
                if n == "__Env___closure_rc_deinit_closure" && args == &vec![Local(4)]
        )));
        assert!(stmts.iter().any(|s| matches!(
            s,
            Statement::Assign(Lvalue::Local(Local(5)), Rvalue::StackBoxNew(Local(0)))
        )));
        assert!(stmts.iter().any(|s| matches!(
            s,
            Statement::Assign(Lvalue::Local(Local(6)), Rvalue::BoxNew(Local(0)))
        )));
    }
}
