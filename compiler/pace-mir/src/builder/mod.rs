mod expr;
mod program;
mod stmt;

use crate::mir::*;
use pace_hir::HirId;
use pace_ty::{Ty, TypeChecker};
use std::collections::HashMap;

pub(super) fn module_prefix_for_id(
    resolved_global_names: &HashMap<HirId, String>,
    id: HirId,
) -> Option<&str> {
    let mangled = resolved_global_names.get(&id)?;
    let pos = mangled.rfind('_')?;
    Some(&mangled[..=pos])
}

pub(super) fn module_name_for_id(
    resolved_global_names: &HashMap<HirId, String>,
    id: HirId,
) -> Option<&str> {
    let mangled = resolved_global_names.get(&id)?;
    let pos = mangled.rfind('_')?;
    Some(&mangled[..pos])
}

pub(super) fn resolve_ast_type(
    named_types: &HashMap<String, (HirId, u8)>,
    ty: &pace_ast::Type,
) -> Option<Ty> {
    resolve_ast_type_in_prefix(named_types, None, ty)
}

pub(super) fn resolve_ast_type_in_prefix(
    named_types: &HashMap<String, (HirId, u8)>,
    module_prefix: Option<&str>,
    ty: &pace_ast::Type,
) -> Option<Ty> {
    match ty {
        pace_ast::Type::Named(id) => match id.name.as_str() {
            "Int" | "int" => Some(Ty::Int),
            "Float" | "float" | "f64" | "float64" => Some(Ty::Float),
            "f32" | "float32" => Some(Ty::Float32),
            "String" | "string" => Some(Ty::String),
            "StringBuilder" => Some(Ty::StringBuilder),
            "Bytes" => Some(Ty::Bytes),
            "CStr" => Some(Ty::CStr),
            "i8" | "int8" | "c_char" => Some(Ty::Int8),
            "i16" | "int16" | "c_short" => Some(Ty::Int16),
            "i32" | "int32" | "c_int" => Some(Ty::Int32),
            "i64" | "int64" | "c_ssize" => Some(Ty::Int64),
            "uint8" | "u8" => Some(Ty::UInt8),
            "uint16" | "u16" | "c_ushort" => Some(Ty::UInt16),
            "uint32" | "u32" | "c_uint" => Some(Ty::UInt32),
            "uint64" | "u64" | "c_size" => Some(Ty::UInt64),
            "Ptr" => Some(Ty::Ptr(Box::new(Ty::Void))),
            "Bool" | "bool" => Some(Ty::Bool),
            "Unit" | "Void" | "void" => Some(Ty::Void),
            "Never" => Some(Ty::Never),
            "Any" => Some(Ty::Any),
            other => {
                let suffix = format!("_{}", other);
                if let Some(&(hir_id, kind)) = named_types.get(other) {
                    return Some(match kind {
                        1 => Ty::Class(hir_id),
                        0 => Ty::Struct(hir_id),
                        3 => Ty::Actor(hir_id),
                        _ => Ty::Enum(hir_id),
                    });
                }
                if let Some(prefix) = module_prefix {
                    let qualified = format!("{}{}", prefix, other);
                    if let Some(&(hir_id, kind)) = named_types.get(&qualified) {
                        return Some(match kind {
                            1 => Ty::Class(hir_id),
                            0 => Ty::Struct(hir_id),
                            3 => Ty::Actor(hir_id),
                            _ => Ty::Enum(hir_id),
                        });
                    }
                }
                for (mangled, &(hir_id, kind)) in named_types {
                    if mangled.ends_with(&suffix) {
                        return Some(match kind {
                            1 => Ty::Class(hir_id),
                            0 => Ty::Struct(hir_id),
                            3 => Ty::Actor(hir_id),
                            _ => Ty::Enum(hir_id),
                        });
                    }
                }
                None
            }
        },
        pace_ast::Type::Optional(inner, _) => Some(Ty::Optional(Box::new(resolve_ast_type(
            named_types,
            inner,
        )?))),
        pace_ast::Type::Generic(base, args, _) => {
            if let pace_ast::Type::Named(id) = base.as_ref() {
                match (id.name.as_str(), args.as_slice()) {
                    ("Future", [a]) => {
                        Some(Ty::Future(Box::new(resolve_ast_type(named_types, a)?)))
                    }
                    ("Weak", [a]) => Some(Ty::Weak(Box::new(resolve_ast_type(named_types, a)?))),
                    ("Option", [a]) => {
                        Some(Ty::Optional(Box::new(resolve_ast_type(named_types, a)?)))
                    }
                    ("Result", [ok, err]) => Some(Ty::Result(
                        Box::new(resolve_ast_type(named_types, ok)?),
                        Box::new(resolve_ast_type(named_types, err)?),
                    )),
                    ("List", [elem]) => {
                        Some(Ty::List(Box::new(resolve_ast_type(named_types, elem)?)))
                    }
                    ("Map", [k, v]) => Some(Ty::Map(
                        Box::new(resolve_ast_type(named_types, k)?),
                        Box::new(resolve_ast_type(named_types, v)?),
                    )),
                    ("Set", [elem]) => {
                        Some(Ty::Set(Box::new(resolve_ast_type(named_types, elem)?)))
                    }
                    ("Ptr", [elem]) => {
                        Some(Ty::Ptr(Box::new(resolve_ast_type(named_types, elem)?)))
                    }
                    (other, args) => {
                        let mut mono_name = other.to_string();
                        for arg in args {
                            let arg_ty = resolve_ast_type(named_types, arg)?;
                            mono_name.push_str(
                                &format!("_{:?}", arg_ty)
                                    .replace(' ', "")
                                    .replace(['(', ')', ':'], "_"),
                            );
                        }
                        named_types
                            .get(&mono_name)
                            .map(|&(hir_id, kind)| match kind {
                                1 => Ty::Class(hir_id),
                                0 => Ty::Struct(hir_id),
                                3 => Ty::Actor(hir_id),
                                _ => Ty::Enum(hir_id),
                            })
                    }
                }
            } else {
                None
            }
        }
        pace_ast::Type::Closure(params, ret, _) => {
            let p_tys: Option<Vec<Ty>> = params
                .iter()
                .map(|p| resolve_ast_type(named_types, p))
                .collect();
            let r_ty = resolve_ast_type(named_types, ret)?;
            Some(Ty::Closure(p_tys?, Box::new(r_ty)))
        }
        pace_ast::Type::Tuple(elems, _) => {
            let elem_tys: Option<Vec<Ty>> = elems
                .iter()
                .map(|e| resolve_ast_type(named_types, e))
                .collect();
            let sig = pace_ty::TypeChecker::tuple_sig(&elem_tys?);
            named_types.get(&sig).map(|&(id, _)| Ty::Struct(id))
        }
        pace_ast::Type::Array(elem, len, _) => {
            let elem_ty = resolve_ast_type(named_types, elem)?;
            Some(Ty::Array(Box::new(elem_ty), *len))
        }
        pace_ast::Type::DynTrait(_, _) => None,
    }
}

pub(super) fn tc_get_type(tc: &TypeChecker, ty: &pace_ast::Type) -> Option<Ty> {
    if let Ok(t) = tc.get_type(ty) {
        return Some(t);
    }
    resolve_ast_type(&tc.named_types, ty)
}

pub(super) fn tc_get_type_in(tc: &TypeChecker, module: &str, ty: &pace_ast::Type) -> Option<Ty> {
    if let Ok(t) = tc.get_type_in_module(module, ty) {
        return Some(t);
    }
    tc_get_type(tc, ty)
}

pub struct MirBuilder<'a> {
    pub blocks: Vec<BasicBlock>,
    pub current_block: BasicBlockId,
    pub locals: Vec<Ty>,
    pub hir_to_local: HashMap<HirId, Local>,
    pub global_fns: HashMap<String, String>,
    pub struct_defs: &'a HashMap<HirId, Vec<pace_ty::ResolvedField>>,
    pub class_defs: &'a HashMap<HirId, Vec<pace_ty::ResolvedField>>,
    pub class_vtables: &'a HashMap<HirId, Vec<pace_ty::VTableEntry>>,
    pub enum_defs: &'a HashMap<HirId, Vec<pace_hir::EnumVariant>>,
    pub global_env: &'a HashMap<pace_hir::HirId, Ty>,
    pub local_types: &'a HashMap<pace_hir::HirId, Ty>,
    pub named_types: &'a HashMap<String, (pace_hir::HirId, u8)>,
    pub static_fields_env: &'a HashMap<String, Ty>,
    pub methods_env: &'a HashMap<String, Ty>,
    pub fn_param_names: HashMap<String, Vec<String>>,
    pub fn_param_defaults: HashMap<String, Vec<Option<pace_hir::Expr>>>,
    pub current_expected_ty: Option<Ty>,
    pub current_return_ty: Option<Ty>,
    pub current_self_local: Option<Local>,
    pub class_parents: &'a HashMap<HirId, HirId>,
    pub global_functions_env: &'a HashMap<String, Ty>,
    pub global_vars_env: &'a HashMap<String, Ty>,
    pub resolved_global_names: &'a HashMap<pace_hir::HirId, String>,
    pub closure_functions: Vec<MirFunction>,
    pub closure_counter: usize,
    pub loop_stack: Vec<(BasicBlockId, BasicBlockId, usize)>,
    pub scope_stack: Vec<Vec<Local>>,
    pub defer_stack: Vec<Vec<pace_hir::Block>>,
    pub scope_managed_locals: std::collections::HashSet<Local>,
    pub captured_vars_in_scope: std::collections::HashSet<HirId>,
    pub boxed_var_cells: HashMap<HirId, (Local, Ty)>,
    pub boxed_cell_locals: std::collections::HashSet<Local>,
    pub closure_env_locals: std::collections::HashSet<Local>,
    pub narrowed_ident_spans: std::collections::HashSet<pace_span::Span>,
    pub narrowed_ident_types: HashMap<pace_span::Span, Ty>,
    pub resolved_type_casts: HashMap<pace_span::Span, Ty>,
    pub resolved_member_methods: HashMap<pace_span::Span, String>,
    pub resolved_extension_wrappers: std::collections::HashSet<pace_span::Span>,
    pub trait_methods: &'a HashMap<HirId, Vec<(String, Ty)>>,
    pub extern_fn_names: std::collections::HashSet<String>,
    pub package_version: String,
}

pub struct MirTypeEnv<'a> {
    pub struct_defs: &'a HashMap<HirId, Vec<pace_ty::ResolvedField>>,
    pub class_defs: &'a HashMap<pace_hir::HirId, Vec<pace_ty::ResolvedField>>,
    pub class_vtables: &'a HashMap<HirId, Vec<pace_ty::VTableEntry>>,
    pub enum_defs: &'a HashMap<pace_hir::HirId, Vec<pace_hir::EnumVariant>>,
    pub global_env: &'a HashMap<pace_hir::HirId, Ty>,
    pub local_types: &'a HashMap<pace_hir::HirId, Ty>,
    pub named_types: &'a HashMap<String, (pace_hir::HirId, u8)>,
    pub static_fields_env: &'a HashMap<String, Ty>,
    pub methods_env: &'a HashMap<String, Ty>,
    pub class_parents: &'a HashMap<HirId, HirId>,
    pub global_functions_env: &'a HashMap<String, Ty>,
    pub global_vars_env: &'a HashMap<String, Ty>,
    pub resolved_global_names: &'a HashMap<pace_hir::HirId, String>,
    pub trait_methods: &'a HashMap<HirId, Vec<(String, Ty)>>,
}

impl<'a> MirTypeEnv<'a> {
    pub fn from_tc(tc: &'a pace_ty::TypeChecker) -> Self {
        Self {
            struct_defs: &tc.struct_defs,
            class_defs: &tc.class_defs,
            class_vtables: &tc.class_vtables,
            enum_defs: &tc.enum_defs,
            global_env: &tc.env,
            local_types: &tc.local_types,
            named_types: &tc.named_types,
            static_fields_env: &tc.static_fields_env,
            methods_env: &tc.methods_env,
            class_parents: &tc.class_parents,
            global_functions_env: &tc.global_functions,
            global_vars_env: &tc.global_vars,
            resolved_global_names: &tc.resolved_global_names,
            trait_methods: &tc.trait_methods,
        }
    }
}

impl<'a> MirBuilder<'a> {
    pub fn new(global_fns: HashMap<String, String>, env: MirTypeEnv<'a>) -> Self {
        let initial_block = BasicBlock {
            statements: Vec::new(),
            terminator: None,
        };
        MirBuilder {
            blocks: vec![initial_block],
            current_block: BasicBlockId(0),
            locals: Vec::new(),
            hir_to_local: HashMap::new(),
            current_expected_ty: None,
            current_return_ty: None,
            current_self_local: None,
            global_fns,
            struct_defs: env.struct_defs,
            class_defs: env.class_defs,
            class_vtables: env.class_vtables,
            enum_defs: env.enum_defs,
            global_env: env.global_env,
            local_types: env.local_types,
            named_types: env.named_types,
            static_fields_env: env.static_fields_env,
            methods_env: env.methods_env,
            fn_param_names: HashMap::new(),
            fn_param_defaults: HashMap::new(),
            class_parents: env.class_parents,
            global_functions_env: env.global_functions_env,
            global_vars_env: env.global_vars_env,
            resolved_global_names: env.resolved_global_names,
            closure_functions: Vec::new(),
            closure_counter: 0,
            loop_stack: Vec::new(),
            scope_stack: Vec::new(),
            defer_stack: Vec::new(),
            scope_managed_locals: std::collections::HashSet::new(),
            captured_vars_in_scope: std::collections::HashSet::new(),
            boxed_var_cells: HashMap::new(),
            boxed_cell_locals: std::collections::HashSet::new(),
            closure_env_locals: std::collections::HashSet::new(),
            narrowed_ident_spans: std::collections::HashSet::new(),
            narrowed_ident_types: HashMap::new(),
            resolved_type_casts: HashMap::new(),
            resolved_member_methods: HashMap::new(),
            resolved_extension_wrappers: std::collections::HashSet::new(),
            trait_methods: env.trait_methods,
            extern_fn_names: std::collections::HashSet::new(),
            package_version: std::env::var("PACE_PKG_VERSION").unwrap_or_default(),
        }
    }

    pub(crate) fn emit_package_version_const(&mut self) -> Local {
        let escaped = self
            .package_version
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        let temp = self.new_local(Ty::String);
        self.push_stmt(Statement::Assign(
            Lvalue::Local(temp),
            Rvalue::Constant(Constant::String(format!("\"{}\"", escaped))),
        ));
        temp
    }

    pub(super) fn is_rc_ty(ty: &Ty) -> bool {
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
            Ty::Optional(inner) => {
                matches!(
                    inner.as_ref(),
                    Ty::Struct(_) | Ty::Enum(_) | Ty::Result(_, _)
                ) || Self::is_rc_ty(inner)
            }
            _ => false,
        }
    }

    pub(super) fn result_payload_is_arc_ptr(ty: &Ty) -> bool {
        if Self::is_rc_ty(ty) {
            return true;
        }
        match ty {
            Ty::Struct(_) | Ty::Enum(_) | Ty::Float | Ty::Result(_, _) => true,
            Ty::Optional(inner) => {
                matches!(
                    inner.as_ref(),
                    Ty::Struct(_) | Ty::Enum(_) | Ty::Result(_, _) | Ty::Int | Ty::Float | Ty::Bool
                ) || Self::is_rc_ty(inner)
            }
            _ => false,
        }
    }

    pub(super) fn has_rc_ownership(&self, ty: &Ty) -> bool {
        fn inner(
            builder: &MirBuilder<'_>,
            ty: &Ty,
            visited: &mut std::collections::HashSet<pace_hir::HirId>,
        ) -> bool {
            if MirBuilder::is_rc_ty(ty) {
                return true;
            }
            match ty {
                Ty::Struct(id) => {
                    if !visited.insert(*id) {
                        return false;
                    }
                    builder
                        .struct_defs
                        .get(id)
                        .is_some_and(|fs| fs.iter().any(|f| inner(builder, &f.ty, visited)))
                }
                Ty::Enum(id) => {
                    if !visited.insert(*id) {
                        return false;
                    }
                    let prefix = module_prefix_for_id(builder.resolved_global_names, *id);
                    builder.enum_defs.get(id).is_some_and(|vs| {
                        vs.iter().any(|v| {
                            v.fields.as_ref().is_some_and(|fields| {
                                fields.iter().any(|(_, fty)| {
                                    resolve_ast_type_in_prefix(builder.named_types, prefix, fty)
                                        .is_some_and(|t| inner(builder, &t, visited))
                                })
                            })
                        })
                    })
                }
                Ty::Result(ok, err) => {
                    MirBuilder::result_payload_is_arc_ptr(ok)
                        || MirBuilder::result_payload_is_arc_ptr(err)
                        || inner(builder, ok, visited)
                        || inner(builder, err, visited)
                }
                Ty::Optional(opt_inner) => inner(builder, opt_inner, visited),
                _ => false,
            }
        }
        inner(self, ty, &mut std::collections::HashSet::new())
    }

    pub(super) fn is_owned_field_rc_ty(&self, ty: &Ty) -> bool {
        self.has_rc_ownership(ty)
    }

    pub(super) fn is_fresh_boxed_optional(target_ty: &Ty, src_ty: &Ty) -> bool {
        matches!(
            (target_ty, src_ty),
            (Ty::Optional(inner), s)
                if matches!(inner.as_ref(), Ty::Struct(_) | Ty::Enum(_) | Ty::Result(_, _))
                    && s == inner.as_ref()
        )
    }

    pub(super) fn retain_if_rc(&mut self, local: Local) {
        let ty = self.locals[local.0 as usize].clone();
        if self.has_rc_ownership(&ty) {
            self.push_stmt(Statement::Retain(Lvalue::Local(local)));
        }
    }

    /// Transfers ownership of a freshly constructed RC temporary in the current scope
    /// to a `let`/`var` binding without emitting a redundant `Retain` + `Release` pair.
    pub(super) fn try_elide_move_retain(&mut self, rval_local: Local, target_ty: &Ty) -> bool {
        if !self.has_rc_ownership(target_ty) {
            return false;
        }
        if self.locals.get(rval_local.0 as usize) != Some(target_ty) {
            return false;
        }
        if self.closure_env_locals.contains(&rval_local)
            || self.hir_to_local.values().any(|&l| l == rval_local)
        {
            return false;
        }
        let Some(top_scope) = self.scope_stack.last_mut() else {
            return false;
        };
        if let Some(pos) = top_scope.iter().rposition(|&l| l == rval_local) {
            top_scope.remove(pos);
            // Keep `rval_local` in `scope_managed_locals` so `finish()` does not treat
            // the moved temporary as an unmanaged local and emit a duplicate Release.
            true
        } else {
            false
        }
    }

    pub(super) fn release_and_zero_if_rc(&mut self, local: Local) {
        if Self::is_rc_ty(&self.locals[local.0 as usize]) {
            self.push_stmt(Statement::Release(Lvalue::Local(local)));
            self.push_stmt(Statement::Assign(
                Lvalue::Local(local),
                Rvalue::Constant(Constant::Int("0".to_string())),
            ));
        }
    }

    pub fn new_local(&mut self, ty: Ty) -> Local {
        let l = Local(self.locals.len() as u32);
        let is_rc = self.has_rc_ownership(&ty);
        self.locals.push(ty);
        if is_rc {
            self.register_scope_managed_local(l);
        }
        l
    }

    pub(super) fn register_scope_managed_local(&mut self, l: Local) {
        if self.scope_stack.len() > 1
            && self.scope_managed_locals.insert(l)
            && let Some(top) = self.scope_stack.last_mut()
        {
            top.push(l);
        }
    }

    pub(super) fn register_scope_managed_local_at(&mut self, l: Local, scope_idx: usize) {
        if scope_idx > 0
            && scope_idx < self.scope_stack.len()
            && self.scope_managed_locals.insert(l)
        {
            self.scope_stack[scope_idx].push(l);
        }
    }

    pub(super) fn new_box_cell_local(&mut self) -> Local {
        let l = Local(self.locals.len() as u32);
        self.locals.push(Ty::Optional(Box::new(Ty::Void)));
        self.boxed_cell_locals.insert(l);
        if self.scope_stack.len() > 1
            && let Some(top) = self.scope_stack.last_mut()
        {
            top.push(l);
            self.scope_managed_locals.insert(l);
        }
        l
    }

    pub fn new_block(&mut self) -> BasicBlockId {
        let id = BasicBlockId(self.blocks.len() as u32);
        self.blocks.push(BasicBlock {
            statements: Vec::new(),
            terminator: None,
        });
        id
    }

    pub(super) fn push_stmt(&mut self, stmt: Statement) {
        let idx = self.current_block.0 as usize;
        self.blocks[idx].statements.push(stmt);
    }
}

impl<'a> MirBuilder<'a> {
    pub fn finish(mut self, params: &[Local], ret_ty: &Ty) -> MirBody {
        let current_bb = self.current_block.0 as usize;

        if self.blocks[current_bb].terminator.is_none() {
            let temp = self.new_local(ret_ty.clone());
            if matches!(
                ret_ty,
                Ty::Int
                    | Ty::Float
                    | Ty::Bool
                    | Ty::Int8
                    | Ty::Int16
                    | Ty::Int32
                    | Ty::Int64
                    | Ty::UInt8
                    | Ty::UInt16
                    | Ty::UInt32
                    | Ty::UInt64
                    | Ty::Float32
            ) {
                self.blocks[current_bb].statements.push(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::Constant(Constant::Int("0".to_string())),
                ));
            }
            self.blocks[current_bb].terminator = Some(Terminator::Return(temp));
        }

        // ARC: Release all Class, List, and Map locals at return points, except the returned local and params
        let mut extra_releases = Vec::new();
        for (i, ty) in self.locals.iter().enumerate() {
            let local = Local(i as u32);
            if (self.has_rc_ownership(ty) || self.boxed_cell_locals.contains(&local))
                && !params.contains(&local)
                && !self.scope_managed_locals.contains(&local)
            {
                extra_releases.push(local);
            }
        }
        if !extra_releases.is_empty() && !self.blocks.is_empty() {
            let extra_set: std::collections::HashSet<Local> =
                extra_releases.iter().copied().collect();
            let num_blocks = self.blocks.len();
            let mut gen_set: Vec<std::collections::HashSet<Local>> =
                vec![std::collections::HashSet::new(); num_blocks];
            let mut kill_set: Vec<std::collections::HashSet<Local>> =
                vec![std::collections::HashSet::new(); num_blocks];

            for (bi, block) in self.blocks.iter().enumerate() {
                for stmt in &block.statements {
                    match stmt {
                        Statement::Assign(Lvalue::Local(l), _) if extra_set.contains(l) => {
                            kill_set[bi].remove(l);
                            gen_set[bi].insert(*l);
                        }
                        Statement::Release(Lvalue::Local(l)) if extra_set.contains(l) => {
                            gen_set[bi].remove(l);
                            kill_set[bi].insert(*l);
                        }
                        _ => {}
                    }
                }
            }

            let mut live_in: Vec<std::collections::HashSet<Local>> =
                vec![std::collections::HashSet::new(); num_blocks];
            let mut live_out: Vec<std::collections::HashSet<Local>> =
                vec![std::collections::HashSet::new(); num_blocks];
            let mut worklist: std::collections::VecDeque<usize> = (0..num_blocks).collect();

            while let Some(bi) = worklist.pop_front() {
                let mut out = live_in[bi].clone();
                for l in &kill_set[bi] {
                    out.remove(l);
                }
                for l in &gen_set[bi] {
                    out.insert(*l);
                }
                if out != live_out[bi] || live_out[bi].is_empty() && !out.is_empty() {
                    live_out[bi] = out;
                }
                let succs: Vec<usize> = match &self.blocks[bi].terminator {
                    Some(Terminator::Goto(target)) => vec![target.0 as usize],
                    Some(Terminator::Branch {
                        then_block,
                        else_block,
                        ..
                    }) => vec![then_block.0 as usize, else_block.0 as usize],
                    _ => Vec::new(),
                };
                for succ in succs {
                    if succ < num_blocks {
                        let mut changed = false;
                        for &l in &live_out[bi] {
                            if live_in[succ].insert(l) {
                                changed = true;
                            }
                        }
                        if changed {
                            worklist.push_back(succ);
                        }
                    }
                }
            }

            for i in 0..num_blocks {
                if let Some(Terminator::Return(ret_local)) = self.blocks[i].terminator {
                    let ret_has_rc = params.contains(&ret_local)
                        && self.has_rc_ownership(&self.locals[ret_local.0 as usize]);
                    if ret_has_rc {
                        self.blocks[i]
                            .statements
                            .push(Statement::Retain(Lvalue::Local(ret_local)));
                    }
                    for &local in &extra_releases {
                        if local != ret_local && live_out[i].contains(&local) {
                            self.blocks[i]
                                .statements
                                .push(Statement::Release(Lvalue::Local(local)));
                        }
                    }
                }
            }
        } else {
            for i in 0..self.blocks.len() {
                if let Some(Terminator::Return(ret_local)) = self.blocks[i].terminator {
                    let ret_has_rc = params.contains(&ret_local)
                        && self.has_rc_ownership(&self.locals[ret_local.0 as usize]);
                    if ret_has_rc {
                        self.blocks[i]
                            .statements
                            .push(Statement::Retain(Lvalue::Local(ret_local)));
                    }
                }
            }
        }

        MirBody {
            blocks: self.blocks,
            locals: self.locals,
        }
    }
}
