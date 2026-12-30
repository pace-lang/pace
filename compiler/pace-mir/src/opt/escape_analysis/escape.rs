use super::*;

impl EscapeAnalyzer {
    pub(super) fn local_escapes_in_body<'a>(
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

    pub(super) fn rvalue_uses_any(rval: &Rvalue, set: &HashSet<Local>) -> bool {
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

    pub(super) fn optimize_body<'a>(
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

    pub(super) fn is_arc_release_ty(ty: &Ty) -> bool {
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

    pub(super) fn collect_strict_use_aliases(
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

    pub(super) fn aliases_used_outside_block(
        body: &MirBody,
        bi: usize,
        aliases: &HashSet<Local>,
    ) -> bool {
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
}
