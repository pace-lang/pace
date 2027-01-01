use std::collections::{HashMap, HashSet, VecDeque};

use crate::mir::{
    BasicBlock, Local, Lvalue, MirBody, MirFunction, MirProgram, Rvalue, Statement, Terminator,
};

/// ARC Retain/Release Peephole Pass:
/// 1. Eliminates redundant `Retain(x)` ... `Release(x)` pairs within a basic block
///    when no intervening statement can drop an external reference or escape `x`.
/// 2. Elides `Retain(x)` ... `Release(x)` borrows of read-only function parameters
///    (and their single-definition `Use` aliases) both within a block and across
///    the whole function CFG (when retain/release balance is proven 0 at every return),
///    since the caller holds a live reference for the duration of the call.
pub struct ArcPeephole;

impl Default for ArcPeephole {
    fn default() -> Self {
        Self::new()
    }
}

impl ArcPeephole {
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
        if Self::optimize_body(&mut program.main_body, &[]) {
            changed = true;
        }
        changed
    }

    pub fn optimize_function(func: &mut MirFunction) -> bool {
        Self::optimize_body(&mut func.body, &func.params)
    }

    fn is_readonly_builtin(name: &str) -> bool {
        matches!(
            name,
            "pace_list_len"
                | "pace_list_is_empty"
                | "pace_list_get"
                | "pace_list_get_opt"
                | "pace_list_contains_int"
                | "pace_list_contains_float"
                | "pace_list_contains_str"
                | "pace_list_contains_ptr"
                | "pace_list_contains_opt_int"
                | "pace_list_contains_opt_float"
                | "pace_list_index_of_int"
                | "pace_list_index_of_float"
                | "pace_list_index_of_str"
                | "pace_list_index_of_ptr"
                | "pace_list_index_of_opt_int"
                | "pace_list_index_of_opt_float"
                | "pace_list_last_index_of_int"
                | "pace_list_last_index_of_float"
                | "pace_list_last_index_of_str"
                | "pace_list_sum_int"
                | "pace_list_sum_float"
                | "pace_list_min_int"
                | "pace_list_max_int"
                | "pace_list_min_float"
                | "pace_list_max_float"
                | "pace_list_min_str"
                | "pace_list_max_str"
                | "pace_list_join"
                | "pace_list_slice"
                | "pace_list_reversed"
                | "pace_list_clone"
                | "pace_string_len"
                | "pace_string_byte_len"
                | "pace_string_byte_at"
                | "pace_string_index_of"
                | "pace_string_index_of_from"
                | "pace_string_last_index_of"
                | "pace_string_contains"
                | "pace_string_starts_with"
                | "pace_string_starts_with_at"
                | "pace_string_ends_with"
                | "pace_string_equals"
                | "pace_string_trim"
                | "pace_string_trim_start"
                | "pace_string_trim_end"
                | "pace_string_slice"
                | "pace_string_slice_bytes"
                | "pace_string_to_lower"
                | "pace_string_to_upper"
                | "pace_string_replace"
                | "pace_string_repeat"
                | "pace_string_split"
                | "pace_string_lines"
                | "pace_string_to_int"
                | "pace_string_to_float"
                | "pace_string_char_at"
                | "pace_string_chars"
                | "pace_string_bytes"
                | "pace_map_len"
                | "pace_map_capacity"
                | "pace_map_get_int"
                | "pace_map_get_int_opt"
                | "pace_map_get_float"
                | "pace_map_get_float_opt"
                | "pace_map_get_str"
                | "pace_map_get_str_opt"
                | "pace_map_has_int"
                | "pace_map_has_float"
                | "pace_map_has_str"
                | "pace_map_keys"
                | "pace_map_values"
                | "pace_map_bucket_occupied"
                | "pace_map_bucket_key"
                | "pace_map_bucket_val"
                | "pace_map_bucket_val_opt"
                | "pace_map_clone"
                | "pace_set_len"
                | "pace_set_has_int"
                | "pace_set_has_float"
                | "pace_set_has_str"
                | "pace_set_to_list"
                | "pace_set_is_subset"
                | "pace_set_is_superset"
                | "pace_set_is_disjoint"
                | "pace_set_clone"
                | "pace_bytes_len"
                | "pace_bytes_get"
                | "pace_bytes_slice"
                | "pace_bytes_eq"
                | "pace_bytes_to_string"
                | "pace_bytes_to_list"
                | "pace_sb_len"
                | "pace_sb_append"
                | "pace_sb_append_line"
                | "pace_sb_to_string"
                | "pace_any_is"
                | "pace_any_try_int"
                | "pace_any_try_float"
                | "pace_any_try_bool"
                | "pace_any_unbox_int"
                | "pace_any_unbox_float"
                | "pace_any_unbox_bool"
                | "pace_any_eq"
                | "pace_any_to_string"
                | "pace_http_parse_head"
                | "pace_http_scan_meta"
                | "pace_ws_accept_key"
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

    fn rvalue_uses_local(rval: &Rvalue, target: Local) -> bool {
        match rval {
            Rvalue::Use(l)
            | Rvalue::UnaryOp(_, l)
            | Rvalue::FieldAccess(l, _)
            | Rvalue::OptionalFieldAccess(l, _)
            | Rvalue::EnumFieldAccess(l, _, _)
            | Rvalue::EnumTag(l)
            | Rvalue::ResultIsOk(l)
            | Rvalue::ResultOk(l)
            | Rvalue::ResultErr(l)
            | Rvalue::ResultPropagateErr(l)
            | Rvalue::BoxAny(l)
            | Rvalue::UnboxAny(l, _)
            | Rvalue::AnyIs(l, _)
            | Rvalue::AnyAsOpt(l, _)
            | Rvalue::MakeDynTrait(l, _, _)
            | Rvalue::OptionIsSome(l)
            | Rvalue::BoxNew(l)
            | Rvalue::StackBoxNew(l)
            | Rvalue::BoxGet(l, _)
            | Rvalue::ListNew(_, l)
            | Rvalue::MapNewWithCap(_, _, l)
            | Rvalue::PtrAlloc(_, l)
            | Rvalue::PtrRead(l, _)
            | Rvalue::PtrCast(l, _)
            | Rvalue::PtrFree(l)
            | Rvalue::AddrOf(l) => *l == target,
            Rvalue::BinaryOp(_, a, b)
            | Rvalue::ListGet(a, b)
            | Rvalue::ArrayGet(a, b, _)
            | Rvalue::MapGet(a, b)
            | Rvalue::PtrWrite(a, b, _)
            | Rvalue::PtrOffset(a, b, _) => *a == target || *b == target,
            Rvalue::ListSet(a, b, c) | Rvalue::ArraySet(a, b, c, _) | Rvalue::MapSet(a, b, c) => {
                *a == target || *b == target || *c == target
            }
            Rvalue::Call(c, args)
            | Rvalue::VirtualCall(_, c, args)
            | Rvalue::DynCall(_, _, c, args) => *c == target || args.contains(&target),
            Rvalue::BuiltinCall(_, args)
            | Rvalue::GlobalCall(_, args)
            | Rvalue::Instantiate(_, args)
            | Rvalue::StackInstantiate(_, args)
            | Rvalue::ArrayNew(_, _, args)
            | Rvalue::InstantiateEnum(_, _, args)
            | Rvalue::MakeClosure(_, args)
            | Rvalue::StackMakeClosure(_, args) => args.contains(&target),
            Rvalue::Constant(_)
            | Rvalue::GlobalRead(_)
            | Rvalue::MapNew(_, _)
            | Rvalue::SetNew(_)
            | Rvalue::SizeOf(_)
            | Rvalue::AlignOf(_) => false,
        }
    }

    fn stmt_uses_local(stmt: &Statement, target: Local) -> bool {
        match stmt {
            Statement::Assign(lval, rval) => {
                let lh = match lval {
                    Lvalue::Local(l)
                    | Lvalue::FieldAccess(l, _)
                    | Lvalue::EnumFieldAccess(l, _, _) => *l == target,
                };
                lh || Self::rvalue_uses_local(rval, target)
            }
            Statement::Retain(lval) | Statement::Release(lval) => match lval {
                Lvalue::Local(l) | Lvalue::FieldAccess(l, _) | Lvalue::EnumFieldAccess(l, _, _) => {
                    *l == target
                }
            },
            Statement::GlobalWrite(_, l) => *l == target,
            Statement::BoxSet(c, v) => *c == target || *v == target,
            Statement::Line(_) => false,
        }
    }

    fn block_uses_local_after(block: &BasicBlock, start_idx: usize, target: Local) -> bool {
        if block.statements[start_idx..]
            .iter()
            .any(|s| Self::stmt_uses_local(s, target))
        {
            return true;
        }
        match &block.terminator {
            Some(Terminator::Return(l)) => *l == target,
            Some(Terminator::Branch { cond, .. }) => *cond == target,
            _ => false,
        }
    }

    /// Returns `true` if `stmt` is safe inside a general `Retain(x) ... Release(x)` window
    /// (cannot drop an external ref, cannot reassign `x`, and cannot escape `x`).
    fn is_safe_general_window_stmt(stmt: &Statement, x: Local) -> bool {
        match stmt {
            Statement::Assign(Lvalue::Local(dst), rval) if *dst != x => {
                if !Self::rvalue_uses_local(rval, x) {
                    return !matches!(
                        rval,
                        Rvalue::Call(_, _)
                            | Rvalue::VirtualCall(_, _, _)
                            | Rvalue::GlobalCall(_, _)
                            | Rvalue::BuiltinCall(_, _)
                    );
                }
                matches!(
                    rval,
                    Rvalue::FieldAccess(o, _)
                        | Rvalue::OptionalFieldAccess(o, _)
                        | Rvalue::OptionIsSome(o)
                        | Rvalue::ResultIsOk(o)
                        | Rvalue::EnumTag(o)
                        if *o == x
                ) || matches!(
                    rval,
                    Rvalue::BinaryOp(pace_ast::BinaryOp::EqEq | pace_ast::BinaryOp::NotEq, _, _)
                )
            }
            _ => false,
        }
    }

    /// Returns `true` if `stmt` is safe inside a read-only parameter borrow window
    /// (does not reassign `x` and does not escape/store `x`).
    /// Note: Pace's function/method call convention is non-owning (borrowed):
    /// callees retain arguments themselves when storing or returning them, so
    /// passing a read-only parameter to a call does not require a caller-side borrow.
    fn is_safe_param_borrow_stmt(stmt: &Statement, x: Local) -> bool {
        match stmt {
            Statement::Assign(Lvalue::Local(dst), rval) if *dst != x => {
                if !Self::rvalue_uses_local(rval, x) {
                    return true;
                }
                match rval {
                    Rvalue::FieldAccess(o, _)
                    | Rvalue::OptionalFieldAccess(o, _)
                    | Rvalue::EnumFieldAccess(o, _, _)
                    | Rvalue::OptionIsSome(o)
                    | Rvalue::ResultIsOk(o)
                    | Rvalue::EnumTag(o)
                    | Rvalue::AnyIs(o, _)
                    | Rvalue::AnyAsOpt(o, _)
                    | Rvalue::UnboxAny(o, _)
                    | Rvalue::UnaryOp(_, o)
                        if *o == x =>
                    {
                        true
                    }
                    Rvalue::ListGet(list, _) | Rvalue::MapGet(list, _) if *list == x => true,
                    Rvalue::ListGet(_, idx) | Rvalue::MapGet(_, idx) if *idx == x => true,
                    Rvalue::BinaryOp(
                        pace_ast::BinaryOp::EqEq | pace_ast::BinaryOp::NotEq,
                        _,
                        _,
                    ) => true,
                    Rvalue::BuiltinCall(name, _) if Self::is_readonly_builtin(name) => true,
                    Rvalue::GlobalCall(_, _)
                    | Rvalue::VirtualCall(_, _, _)
                    | Rvalue::DynCall(_, _, _, _)
                    | Rvalue::Call(_, _) => true,
                    _ => false,
                }
            }
            Statement::Assign(
                Lvalue::FieldAccess(obj, _) | Lvalue::EnumFieldAccess(obj, _, _),
                rval,
            ) => *obj != x && !Self::rvalue_uses_local(rval, x),
            Statement::GlobalWrite(_, l) => *l != x,
            Statement::BoxSet(c, v) => *c != x && *v != x,
            Statement::Retain(lval) | Statement::Release(lval) => match lval {
                Lvalue::Local(l) | Lvalue::FieldAccess(l, _) | Lvalue::EnumFieldAccess(l, _, _) => {
                    *l != x
                }
            },
            _ => false,
        }
    }

    /// Proves via forward CFG balance analysis that every `Retain(p)` and `Release(p)`
    /// on a read-only parameter `p` is strictly matched with net balance 0 at every return
    /// (and never drops below 0), while no statement in the function escapes or mutates `p`.
    fn can_elide_whole_fn_param_borrow(body: &MirBody, p: Local) -> bool {
        if body.blocks.is_empty() {
            return false;
        }
        let mut saw_any = false;
        for block in &body.blocks {
            for stmt in &block.statements {
                match stmt {
                    Statement::Retain(Lvalue::Local(l)) | Statement::Release(Lvalue::Local(l))
                        if *l == p =>
                    {
                        saw_any = true;
                    }
                    Statement::Line(_) => {}
                    _ => {
                        if !Self::is_safe_param_borrow_stmt(stmt, p) {
                            return false;
                        }
                    }
                }
            }
            if matches!(&block.terminator, Some(Terminator::Return(l)) if *l == p) {
                return false;
            }
        }
        if !saw_any {
            return false;
        }

        let n = body.blocks.len();
        let mut entry_bal: Vec<Option<i64>> = vec![None; n];
        entry_bal[0] = Some(0);
        let mut worklist = VecDeque::new();
        worklist.push_back(0usize);

        while let Some(bi) = worklist.pop_front() {
            let mut bal = match entry_bal[bi] {
                Some(b) => b,
                None => continue,
            };
            let mut is_noreturn_block = false;
            for stmt in &body.blocks[bi].statements {
                match stmt {
                    Statement::Retain(Lvalue::Local(l)) if *l == p => {
                        bal += 1;
                    }
                    Statement::Release(Lvalue::Local(l)) if *l == p => {
                        bal -= 1;
                        if bal < 0 {
                            return false;
                        }
                    }
                    Statement::Assign(_, Rvalue::BuiltinCall(name, _))
                        if name == "pace_panic" || name == "pace_panic_str" =>
                    {
                        is_noreturn_block = true;
                        break;
                    }
                    _ => {}
                }
            }
            if is_noreturn_block {
                continue;
            }
            match &body.blocks[bi].terminator {
                Some(Terminator::Return(_)) => {
                    if bal != 0 {
                        return false;
                    }
                }
                Some(Terminator::Goto(target)) => {
                    let ti = target.0 as usize;
                    if ti < n {
                        match entry_bal[ti] {
                            None => {
                                entry_bal[ti] = Some(bal);
                                worklist.push_back(ti);
                            }
                            Some(prev) if prev != bal => return false,
                            Some(_) => {}
                        }
                    }
                }
                Some(Terminator::Branch {
                    then_block,
                    else_block,
                    ..
                }) => {
                    for target in [*then_block, *else_block] {
                        let ti = target.0 as usize;
                        if ti < n {
                            match entry_bal[ti] {
                                None => {
                                    entry_bal[ti] = Some(bal);
                                    worklist.push_back(ti);
                                }
                                Some(prev) if prev != bal => return false,
                                Some(_) => {}
                            }
                        }
                    }
                }
                None => {}
            }
        }

        // Reject if any block with Retain/Release(p) was unreachable (unmatched)
        for (bi, block) in body.blocks.iter().enumerate() {
            if entry_bal[bi].is_none()
                && block.statements.iter().any(|s| {
                    matches!(
                        s,
                        Statement::Retain(Lvalue::Local(l))
                            | Statement::Release(Lvalue::Local(l))
                            if *l == p
                    )
                })
            {
                return false;
            }
        }
        true
    }

    pub fn optimize_body(body: &mut MirBody, params: &[Local]) -> bool {
        let mut def_counts: HashMap<Local, usize> = HashMap::new();
        let mut released_locals: HashSet<Local> = HashSet::new();
        let mut returned_locals: HashSet<Local> = HashSet::new();
        for block in &body.blocks {
            for stmt in &block.statements {
                if let Statement::Assign(Lvalue::Local(dst), _) = stmt {
                    *def_counts.entry(*dst).or_insert(0) += 1;
                }
                if let Statement::Release(Lvalue::Local(l)) = stmt {
                    released_locals.insert(*l);
                }
            }
            if let Some(Terminator::Return(l)) = &block.terminator {
                returned_locals.insert(*l);
            }
        }

        let mut changed = false;

        // Pass A: Whole-function cross-block balanced borrow elision for read-only parameters.
        for &p in params {
            if def_counts.get(&p).copied().unwrap_or(0) == 0
                && !returned_locals.contains(&p)
                && Self::can_elide_whole_fn_param_borrow(body, p)
            {
                for block in &mut body.blocks {
                    let before = block.statements.len();
                    block.statements.retain(|s| {
                        !matches!(
                            s,
                            Statement::Retain(Lvalue::Local(l))
                                | Statement::Release(Lvalue::Local(l))
                                if *l == p
                        )
                    });
                    if block.statements.len() != before {
                        changed = true;
                        released_locals.remove(&p);
                    }
                }
            }
        }

        // Read-only parameters: never reassigned, never released, never returned.
        let ro_params: HashSet<Local> = params
            .iter()
            .copied()
            .filter(|p| {
                def_counts.get(p).copied().unwrap_or(0) == 0
                    && !released_locals.contains(p)
                    && !returned_locals.contains(p)
            })
            .collect();

        // Single-def `Use(src)` aliases of read-only parameters (if not returned), fixed-point.
        let mut ro_param_aliases: HashSet<Local> = ro_params.clone();
        loop {
            let mut added = false;
            for block in &body.blocks {
                for stmt in &block.statements {
                    if let Statement::Assign(Lvalue::Local(dst), Rvalue::Use(src)) = stmt
                        && ro_param_aliases.contains(src)
                        && def_counts.get(dst).copied().unwrap_or(0) == 1
                        && !returned_locals.contains(dst)
                        && ro_param_aliases.insert(*dst)
                    {
                        added = true;
                    }
                }
            }
            if !added {
                break;
            }
        }

        // Pass B: Single-block Retain/Release peephole for general locals and param aliases.
        for block in &mut body.blocks {
            let mut to_remove: HashSet<usize> = HashSet::new();
            let stmts = &block.statements;
            for i in 0..stmts.len() {
                if to_remove.contains(&i) {
                    continue;
                }
                let Statement::Retain(Lvalue::Local(x)) = stmts[i] else {
                    continue;
                };
                let is_ro_borrow = ro_param_aliases.contains(&x);
                let is_param_self = ro_params.contains(&x);

                let mut matched_rel = None;
                for (j, s) in stmts.iter().enumerate().skip(i + 1) {
                    if to_remove.contains(&j) {
                        continue;
                    }
                    if matches!(s, Statement::Release(Lvalue::Local(l)) if *l == x) {
                        matched_rel = Some(j);
                        break;
                    }
                    let ok = if is_ro_borrow {
                        Self::is_safe_param_borrow_stmt(s, x)
                    } else {
                        Self::is_safe_general_window_stmt(s, x)
                    };
                    if !ok {
                        break;
                    }
                }

                if let Some(rel_j) = matched_rel {
                    let safe_after =
                        is_param_self || !Self::block_uses_local_after(block, rel_j + 1, x);
                    if safe_after {
                        to_remove.insert(i);
                        to_remove.insert(rel_j);
                    }
                }
            }

            if !to_remove.is_empty() {
                let mut idx = 0usize;
                block.statements.retain(|_| {
                    let keep = !to_remove.contains(&idx);
                    idx += 1;
                    keep
                });
                changed = true;
            }
        }

        // Pass C: Fresh-object field release elision.
        // `pace_alloc` zero-initializes class fields, so `Release(obj.field)` on a
        // freshly instantiated object before `obj.field` has been assigned (and before
        // `obj` escapes to any call) is guaranteed to be `Release(NULL)`.
        for block in &mut body.blocks {
            let mut fresh_objs: HashSet<Local> = HashSet::new();
            let mut written_fields: HashMap<Local, HashSet<String>> = HashMap::new();
            let mut alias_to_root: HashMap<Local, Local> = HashMap::new();
            let mut to_remove: HashSet<usize> = HashSet::new();

            for (i, stmt) in block.statements.iter().enumerate() {
                match stmt {
                    Statement::Assign(Lvalue::Local(dst), rval) => {
                        alias_to_root.remove(dst);
                        fresh_objs.remove(dst);
                        written_fields.remove(dst);
                        match rval {
                            Rvalue::Instantiate(_, _) | Rvalue::StackInstantiate(_, _) => {
                                fresh_objs.insert(*dst);
                            }
                            Rvalue::Use(src) => {
                                let root = alias_to_root.get(src).copied().unwrap_or(*src);
                                if fresh_objs.contains(&root) {
                                    alias_to_root.insert(*dst, root);
                                }
                            }
                            Rvalue::Call(_, _)
                            | Rvalue::VirtualCall(_, _, _)
                            | Rvalue::DynCall(_, _, _, _)
                            | Rvalue::GlobalCall(_, _)
                            | Rvalue::BuiltinCall(_, _) => {
                                for root in fresh_objs.clone() {
                                    if Self::rvalue_uses_local(rval, root)
                                        || alias_to_root.iter().any(|(a, r)| {
                                            *r == root && Self::rvalue_uses_local(rval, *a)
                                        })
                                    {
                                        fresh_objs.remove(&root);
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    Statement::Assign(Lvalue::FieldAccess(obj, field), rval) => {
                        if let Some(root) = fresh_objs.contains(obj).then_some(*obj).or_else(|| {
                            alias_to_root
                                .get(obj)
                                .copied()
                                .filter(|r| fresh_objs.contains(r))
                        }) {
                            written_fields
                                .entry(root)
                                .or_default()
                                .insert(field.clone());
                        }
                        // If a fresh object is stored as a field value, it escapes.
                        if let Rvalue::Use(val) = rval {
                            let val_root = alias_to_root.get(val).copied().unwrap_or(*val);
                            fresh_objs.remove(&val_root);
                        }
                    }
                    Statement::Release(Lvalue::FieldAccess(obj, field)) => {
                        let root_opt = if fresh_objs.contains(obj) {
                            Some(*obj)
                        } else {
                            alias_to_root
                                .get(obj)
                                .copied()
                                .filter(|r| fresh_objs.contains(r))
                        };
                        if let Some(root) = root_opt
                            && !written_fields
                                .get(&root)
                                .is_some_and(|s| s.contains(field.as_str()))
                        {
                            to_remove.insert(i);
                        }
                    }
                    Statement::GlobalWrite(_, l) => {
                        let root = alias_to_root.get(l).copied().unwrap_or(*l);
                        fresh_objs.remove(&root);
                    }
                    Statement::BoxSet(c, v) => {
                        for l in [c, v] {
                            let root = alias_to_root.get(l).copied().unwrap_or(*l);
                            fresh_objs.remove(&root);
                        }
                    }
                    _ => {}
                }
            }

            if !to_remove.is_empty() {
                let mut idx = 0usize;
                block.statements.retain(|_| {
                    let keep = !to_remove.contains(&idx);
                    idx += 1;
                    keep
                });
                changed = true;
            }
        }

        // Pass D: Move-on-last-use into an object field.
        // Converts:
        //   Retain(x);
        //   ... (safe ops that do not drop obj or reuse/reassign x) ...
        //   obj.field = x;
        //   ... (safe ops that do not drop obj or reuse/reassign x) ...
        //   Release(x);   // x not used afterwards
        // into direct ownership transfer:
        //   obj.field = x;
        for block in &mut body.blocks {
            let mut to_remove: HashSet<usize> = HashSet::new();
            let stmts = &block.statements;
            for i in 0..stmts.len() {
                if to_remove.contains(&i) {
                    continue;
                }
                let Statement::Retain(Lvalue::Local(x)) = stmts[i] else {
                    continue;
                };
                if ro_params.contains(&x) || returned_locals.contains(&x) {
                    continue;
                }

                let mut stored_at: Option<(usize, Local, &str)> = None;
                let mut rel_at: Option<usize> = None;
                for (j, s) in stmts.iter().enumerate().skip(i + 1) {
                    if to_remove.contains(&j) {
                        continue;
                    }
                    if matches!(s, Statement::Release(Lvalue::Local(l)) if *l == x) {
                        if stored_at.is_some() {
                            rel_at = Some(j);
                        }
                        break;
                    }
                    match s {
                        Statement::Assign(Lvalue::FieldAccess(obj, field), Rvalue::Use(val))
                            if *val == x && *obj != x && stored_at.is_none() =>
                        {
                            stored_at = Some((j, *obj, field.as_str()));
                        }
                        Statement::Assign(Lvalue::FieldAccess(obj, field), Rvalue::Use(val))
                            if *val != x
                                && stored_at.as_ref().is_none_or(|(_, s_obj, s_field)| {
                                    *obj != *s_obj || field.as_str() != *s_field
                                }) => {}
                        Statement::Retain(Lvalue::Local(l)) if *l != x => {}
                        Statement::Release(Lvalue::Local(l)) if *l != x => {
                            // Only safe if we haven't stored into `obj` or `l` isn't `obj`.
                            if stored_at.is_some_and(|(_, s_obj, _)| *l == s_obj) {
                                break;
                            }
                        }
                        Statement::Line(_) => {}
                        _ => break,
                    }
                }

                if let (Some((_store_j, _obj, _field)), Some(rel_j)) = (stored_at, rel_at)
                    && !Self::block_uses_local_after(block, rel_j + 1, x)
                {
                    to_remove.insert(i);
                    to_remove.insert(rel_j);
                }
            }

            if !to_remove.is_empty() {
                let mut idx = 0usize;
                block.statements.retain(|_| {
                    let keep = !to_remove.contains(&idx);
                    idx += 1;
                    keep
                });
                changed = true;
            }
        }

        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mir::BasicBlockId;
    use pace_hir::HirId;
    use pace_ty::Ty;

    #[test]
    fn test_elides_back_to_back_and_readonly_window_retain_release() {
        let mut body = MirBody {
            locals: vec![Ty::Class(HirId(1)), Ty::Int],
            blocks: vec![BasicBlock {
                statements: vec![
                    Statement::Retain(Lvalue::Local(Local(0))),
                    Statement::Assign(
                        Lvalue::Local(Local(1)),
                        Rvalue::FieldAccess(Local(0), "x".to_string()),
                    ),
                    Statement::Release(Lvalue::Local(Local(0))),
                ],
                terminator: Some(Terminator::Return(Local(1))),
            }],
        };

        assert!(ArcPeephole::optimize_body(&mut body, &[]));
        assert_eq!(body.blocks[0].statements.len(), 1);
        assert!(matches!(
            body.blocks[0].statements[0],
            Statement::Assign(Lvalue::Local(Local(1)), Rvalue::FieldAccess(Local(0), _))
        ));
    }

    #[test]
    fn test_does_not_elide_retain_release_across_call_for_non_param() {
        let mut body = MirBody {
            locals: vec![Ty::String, Ty::Int],
            blocks: vec![BasicBlock {
                statements: vec![
                    Statement::Retain(Lvalue::Local(Local(0))),
                    Statement::Assign(
                        Lvalue::Local(Local(1)),
                        Rvalue::GlobalCall("maybe_drop".to_string(), vec![]),
                    ),
                    Statement::Release(Lvalue::Local(Local(0))),
                ],
                terminator: Some(Terminator::Return(Local(1))),
            }],
        };

        assert!(!ArcPeephole::optimize_body(&mut body, &[]));
        assert_eq!(body.blocks[0].statements.len(), 3);
    }

    #[test]
    fn test_elides_readonly_param_borrow_across_calls() {
        let mut func = MirFunction {
            name: "read_param".to_string(),
            params: vec![Local(0)],
            return_type: Ty::Int,
            is_async: false,
            is_actor_method: false,
            is_inline: false,
            env_layout: None,
            body: MirBody {
                locals: vec![Ty::String, Ty::String, Ty::Int, Ty::Int],
                blocks: vec![BasicBlock {
                    statements: vec![
                        Statement::Assign(Lvalue::Local(Local(1)), Rvalue::Use(Local(0))),
                        Statement::Retain(Lvalue::Local(Local(1))),
                        Statement::Assign(
                            Lvalue::Local(Local(2)),
                            Rvalue::BuiltinCall("pace_string_len".to_string(), vec![Local(1)]),
                        ),
                        Statement::Assign(
                            Lvalue::Local(Local(3)),
                            Rvalue::GlobalCall("side_effect".to_string(), vec![]),
                        ),
                        Statement::Release(Lvalue::Local(Local(1))),
                    ],
                    terminator: Some(Terminator::Return(Local(2))),
                }],
            },
        };

        assert!(ArcPeephole::optimize_function(&mut func));
        assert!(
            !func.body.blocks[0]
                .statements
                .iter()
                .any(|s| matches!(s, Statement::Retain(_) | Statement::Release(_)))
        );
    }

    #[test]
    fn test_does_not_elide_param_borrow_when_escaped() {
        let mut func = MirFunction {
            name: "escape_param".to_string(),
            params: vec![Local(0)],
            return_type: Ty::Int,
            is_async: false,
            is_actor_method: false,
            is_inline: false,
            env_layout: None,
            body: MirBody {
                locals: vec![Ty::String, Ty::Int],
                blocks: vec![BasicBlock {
                    statements: vec![
                        Statement::Retain(Lvalue::Local(Local(0))),
                        Statement::GlobalWrite("G".to_string(), Local(0)),
                        Statement::Release(Lvalue::Local(Local(0))),
                    ],
                    terminator: Some(Terminator::Goto(BasicBlockId(0))),
                }],
            },
        };

        assert!(!ArcPeephole::optimize_function(&mut func));
        assert_eq!(func.body.blocks[0].statements.len(), 3);
    }

    #[test]
    fn test_elides_cross_block_balanced_param_borrow() {
        let mut func = MirFunction {
            name: "read_len_branch".to_string(),
            params: vec![Local(0)],
            return_type: Ty::Int,
            is_async: false,
            is_actor_method: false,
            is_inline: false,
            env_layout: None,
            body: MirBody {
                locals: vec![Ty::String, Ty::Int, Ty::Bool, Ty::Int],
                blocks: vec![
                    BasicBlock {
                        statements: vec![
                            Statement::Retain(Lvalue::Local(Local(0))),
                            Statement::Assign(
                                Lvalue::Local(Local(1)),
                                Rvalue::BuiltinCall(
                                    "pace_string_contains".to_string(),
                                    vec![Local(0), Local(0)],
                                ),
                            ),
                        ],
                        terminator: Some(Terminator::Branch {
                            cond: Local(1),
                            then_block: BasicBlockId(1),
                            else_block: BasicBlockId(2),
                        }),
                    },
                    BasicBlock {
                        statements: vec![
                            Statement::Assign(
                                Lvalue::Local(Local(3)),
                                Rvalue::BuiltinCall("pace_string_len".to_string(), vec![Local(0)]),
                            ),
                            Statement::Release(Lvalue::Local(Local(0))),
                        ],
                        terminator: Some(Terminator::Return(Local(3))),
                    },
                    BasicBlock {
                        statements: vec![Statement::Release(Lvalue::Local(Local(0)))],
                        terminator: Some(Terminator::Return(Local(3))),
                    },
                ],
            },
        };

        assert!(ArcPeephole::optimize_function(&mut func));
        for block in &func.body.blocks {
            assert!(
                !block
                    .statements
                    .iter()
                    .any(|s| matches!(s, Statement::Retain(_) | Statement::Release(_)))
            );
        }
    }

    #[test]
    fn test_does_not_elide_unbalanced_cross_block_param_borrow() {
        let mut func = MirFunction {
            name: "unbalanced".to_string(),
            params: vec![Local(0)],
            return_type: Ty::Int,
            is_async: false,
            is_actor_method: false,
            is_inline: false,
            env_layout: None,
            body: MirBody {
                locals: vec![Ty::String, Ty::Bool, Ty::Int],
                blocks: vec![
                    BasicBlock {
                        statements: vec![Statement::Retain(Lvalue::Local(Local(0)))],
                        terminator: Some(Terminator::Branch {
                            cond: Local(1),
                            then_block: BasicBlockId(1),
                            else_block: BasicBlockId(2),
                        }),
                    },
                    BasicBlock {
                        statements: vec![Statement::Release(Lvalue::Local(Local(0)))],
                        terminator: Some(Terminator::Return(Local(2))),
                    },
                    BasicBlock {
                        // Missing Release on else branch -> must NOT elide!
                        statements: vec![],
                        terminator: Some(Terminator::Return(Local(2))),
                    },
                ],
            },
        };

        assert!(!ArcPeephole::optimize_function(&mut func));
    }
}
