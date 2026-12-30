use super::*;

impl EscapeAnalyzer {
    /// Promotes non-escaping `MakeClosure` allocations to `StackMakeClosure`,
    /// eliminating both `PaceClosure` and `__Env_*` heap allocations.
    pub(super) fn promote_closures_in_body<'a>(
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
    pub(super) fn promote_boxes_in_body(body: &mut MirBody) -> bool {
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

    pub(super) fn block_in_cycle(body: &MirBody, start: usize) -> bool {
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

    pub(super) fn collect_use_aliases(
        blocks: &[crate::mir::BasicBlock],
        root: Local,
    ) -> HashSet<Local> {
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

    pub(super) fn is_readonly_list_builtin(name: &str) -> bool {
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

    pub(super) fn is_readonly_elem_builtin(name: &str) -> bool {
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
    pub(super) fn elide_borrowed_list_reads(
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
