mod collections;

use crate::mir::*;
use pace_hir::{Expr, HirCallArg};
use pace_ty::Ty;

use super::super::MirBuilder;

impl<'a> MirBuilder<'a> {
    pub(super) fn build_call_expr(&mut self, callee: &Expr, args: &[HirCallArg]) -> Local {
        let mut is_instantiation = false;
        let mut inst_ty = None;
        let mut struct_name = String::new();
        let mut is_global = false;
        let mut global_name = String::new();

        if let Expr::Ident(id, name, _, callee_span) = callee {
            if name == "Weak" {
                let arg_local = self.build_expr(&args[0].expr);
                let arg_ty = self.locals[arg_local.0 as usize].clone();
                let inner_ty = match arg_ty {
                    Ty::Optional(inner) if *inner == Ty::Void => {
                        if let Some(Ty::Weak(exp_inner)) = &self.current_expected_ty {
                            *exp_inner.clone()
                        } else {
                            Ty::Any
                        }
                    }
                    Ty::Optional(inner) => *inner,
                    other => other,
                };
                let weak_ty = Ty::Weak(Box::new(inner_ty));
                let temp = self.new_local(weak_ty);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::BuiltinCall("pace_weak_downgrade".to_string(), vec![arg_local]),
                ));
                return temp;
            } else if name == "sizeOf" || name == "alignOf" {
                let target_ty = self.local_types.get(id).cloned().unwrap_or(Ty::Int);
                let temp = self.new_local(Ty::Int);
                let rval = if name == "sizeOf" {
                    Rvalue::SizeOf(target_ty)
                } else {
                    Rvalue::AlignOf(target_ty)
                };
                self.push_stmt(Statement::Assign(Lvalue::Local(temp), rval));
                return temp;
            } else if name == "packageVersion" {
                return self.emit_package_version_const();
            } else if name == "List" {
                let elem_ty = if let Some(ty) = self.local_types.get(id) {
                    if let Ty::List(inner) = ty {
                        *inner.clone()
                    } else {
                        Ty::Int
                    }
                } else if let Some(Ty::List(inner)) = &self.current_expected_ty {
                    *inner.clone()
                } else {
                    Ty::Int
                };
                let cap_local = if !args.is_empty() {
                    self.build_expr(&args[0].expr)
                } else {
                    let cap = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(cap),
                        Rvalue::Constant(Constant::Int("8".to_string())),
                    ));
                    cap
                };
                let list_ty = Ty::List(Box::new(elem_ty.clone()));
                let temp = self.new_local(list_ty);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::ListNew(elem_ty, cap_local),
                ));
                return temp;
            } else if name == "Map" {
                let (k_ty, v_ty) = if let Some(ty) = self.local_types.get(id) {
                    if let Ty::Map(k, v) = ty {
                        (*k.clone(), *v.clone())
                    } else {
                        (Ty::String, Ty::Int)
                    }
                } else if let Some(Ty::Map(k, v)) = &self.current_expected_ty {
                    (*k.clone(), *v.clone())
                } else {
                    (Ty::String, Ty::Int)
                };
                let map_ty = Ty::Map(Box::new(k_ty.clone()), Box::new(v_ty.clone()));
                let temp = self.new_local(map_ty);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::MapNew(k_ty, v_ty),
                ));
                return temp;
            } else if name == "Set" {
                let elem_ty = if let Some(ty) = self.local_types.get(id) {
                    if let Ty::Set(inner) = ty {
                        *inner.clone()
                    } else {
                        Ty::Int
                    }
                } else if let Some(Ty::Set(inner)) = &self.current_expected_ty {
                    *inner.clone()
                } else {
                    Ty::Int
                };
                let set_ty = Ty::Set(Box::new(elem_ty.clone()));
                let temp = self.new_local(set_ty);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::SetNew(elem_ty),
                ));
                return temp;
            } else if name == "StringBuilder" {
                let temp = self.new_local(Ty::StringBuilder);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::BuiltinCall("pace_sb_new".to_string(), vec![]),
                ));
                return temp;
            } else if name == "Bytes" {
                let temp = self.new_local(Ty::Bytes);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::BuiltinCall("pace_bytes_new".to_string(), vec![]),
                ));
                return temp;
            }

            if let Some(mangled) = self
                .resolved_member_methods
                .get(callee_span)
                .or_else(|| self.resolved_global_names.get(id))
            {
                if let Some(&(nid, kind)) = self.named_types.get(mangled) {
                    if kind == 0 || kind == 1 || kind == 3 {
                        is_instantiation = true;
                        inst_ty = Some(if kind == 0 {
                            Ty::Struct(nid)
                        } else if kind == 1 {
                            Ty::Class(nid)
                        } else {
                            Ty::Actor(nid)
                        });
                        struct_name = mangled.clone();
                    } else {
                        is_global = true;
                        global_name = mangled.clone();
                    }
                } else if let Some(ty) = self.local_types.get(id) {
                    if let Ty::Struct(nid) | Ty::Class(nid) | Ty::Actor(nid) = ty {
                        is_instantiation = true;
                        inst_ty = Some(ty.clone());
                        for (n, &(tid, _)) in self.named_types {
                            if *nid == tid {
                                struct_name = n.clone();
                                break;
                            }
                        }
                    } else if !matches!(ty, Ty::Closure(_, _)) {
                        is_global = true;
                        global_name = mangled.clone();
                    }
                } else if !matches!(
                    self.global_vars_env
                        .get(mangled)
                        .or_else(|| self.global_env.get(id)),
                    Some(Ty::Closure(_, _))
                ) {
                    is_global = true;
                    global_name = mangled.clone();
                }
            } else if let Some(name) = self.global_fns.get(&name.to_string()) {
                is_global = true;
                global_name = name.clone();
            } else if let Some(ty) = self.global_env.get(id) {
                if let Ty::Struct(i) | Ty::Class(i) | Ty::Actor(i) = ty {
                    is_instantiation = true;
                    inst_ty = Some(ty.clone());
                    for (name, &(tid, _)) in self.named_types {
                        if *i == tid {
                            struct_name = name.clone();
                            break;
                        }
                    }
                } else if let Ty::Function(_, ret) = ty
                    && let Ty::Enum(eid) = **ret
                {
                    is_global = true;
                    if let Some(variants) = self.enum_defs.get(&eid) {
                        for v in variants {
                            if v.id == *id {
                                global_name = v.name.to_string();
                            }
                        }
                    }
                }
            } else if let Some(&(nid, kind)) = self.named_types.get(&name.to_string()) {
                if kind == 0 || kind == 1 || kind == 3 {
                    is_instantiation = true;
                    inst_ty = Some(if kind == 0 {
                        Ty::Struct(nid)
                    } else if kind == 1 {
                        Ty::Class(nid)
                    } else {
                        Ty::Actor(nid)
                    });
                    struct_name = name.to_string();
                }
            } else if !self.hir_to_local.contains_key(id)
                && let Some(expected) = &self.current_expected_ty
                && let Ty::Struct(nid) | Ty::Class(nid) = expected
            {
                is_instantiation = true;
                inst_ty = Some(expected.clone());
                for (t_name, &(tid, _)) in self.named_types {
                    if *nid == tid {
                        struct_name = t_name.clone();
                        break;
                    }
                }
            }
        } else if let Expr::OptionalMemberAccess {
            object,
            member,
            span,
        } = callee
        {
            let obj_local = self.build_expr(object);
            let obj_ty = self.locals[obj_local.0 as usize].clone();
            if let Ty::Optional(inner_ty) = obj_ty {
                return self.build_optional_method_call(obj_local, *inner_ty, member, span, args);
            }
        } else if let Expr::MemberAccess { object, member, .. } = callee
            && matches!(member.as_str(), "zero" | "null" | "alloc" | "cast")
            && let Expr::Ident(obj_id, obj_name, generic_args, _) = &**object
            && obj_name == "Ptr"
        {
            let ptr_ty = self
                .local_types
                .get(obj_id)
                .cloned()
                .or_else(|| {
                    generic_args.as_ref().and_then(|g| {
                        g.first()
                            .and_then(|a| super::super::resolve_ast_type(self.named_types, a))
                            .map(|inner| Ty::Ptr(Box::new(inner)))
                    })
                })
                .unwrap_or_else(|| Ty::Ptr(Box::new(Ty::Void)));
            let elem_ty = match &ptr_ty {
                Ty::Ptr(inner) => (**inner).clone(),
                _ => Ty::Void,
            };
            match member.as_str() {
                "zero" | "null" => {
                    let temp = self.new_local(ptr_ty);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall("pace_ptr_null".to_string(), vec![]),
                    ));
                    return temp;
                }
                "alloc" => {
                    let count_local = self.build_expr(&args[0].expr);
                    let temp = self.new_local(ptr_ty);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::PtrAlloc(elem_ty, count_local),
                    ));
                    return temp;
                }
                "cast" => {
                    let src_local = self.build_expr(&args[0].expr);
                    let temp = self.new_local(ptr_ty.clone());
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::PtrCast(src_local, ptr_ty),
                    ));
                    return temp;
                }
                other => {
                    eprintln!("ICE: unexpected Ptr static method '{}'", other);
                    return self.new_local(Ty::Void);
                }
            }
        } else if let Expr::MemberAccess { object, member, .. } = callee
            && matches!(
                member.as_str(),
                "ofSize" | "fromString" | "fromList" | "fromPtr"
            )
            && let Expr::Ident(_, obj_name, _, _) = &**object
            && obj_name == "Bytes"
        {
            if member == "fromPtr" {
                let ptr_local = self.build_expr(&args[0].expr);
                let len_local = self.build_expr(&args[1].expr);
                let temp = self.new_local(Ty::Bytes);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::BuiltinCall(
                        "pace_bytes_from_raw".to_string(),
                        vec![ptr_local, len_local],
                    ),
                ));
                return temp;
            }
            let arg_local = self.build_expr(&args[0].expr);
            let fn_name = match member.as_str() {
                "ofSize" => "pace_bytes_with_len",
                "fromString" => "pace_bytes_from_string",
                "fromList" => "pace_bytes_from_list",
                other => {
                    eprintln!("ICE: unexpected Bytes static method '{}'", other);
                    return self.new_local(Ty::Bytes);
                }
            };
            let temp = self.new_local(Ty::Bytes);
            self.push_stmt(Statement::Assign(
                Lvalue::Local(temp),
                Rvalue::BuiltinCall(fn_name.to_string(), vec![arg_local]),
            ));
            return temp;
        } else if let Expr::MemberAccess { object, member, .. } = callee
            && member == "addr"
            && args.is_empty()
            && let Expr::Ident(var_id, ..) = object.as_ref()
        {
            let target_local = self
                .hir_to_local
                .get(var_id)
                .copied()
                .unwrap_or_else(|| self.build_expr(object));
            let target_ty = self.locals[target_local.0 as usize].clone();
            let temp = self.new_local(Ty::Ptr(Box::new(target_ty)));
            self.push_stmt(Statement::Assign(
                Lvalue::Local(temp),
                Rvalue::AddrOf(target_local),
            ));
            return temp;
        } else if let Expr::MemberAccess { object, member, .. } = callee
            && member == "withCapacity"
            && let Expr::Ident(obj_id, obj_name, generic_args, _) = &**object
            && (obj_name == "List" || obj_name == "Map" || obj_name == "StringBuilder")
        {
            let cap_local = self.build_expr(&args[0].expr);
            if obj_name == "StringBuilder" {
                let temp = self.new_local(Ty::StringBuilder);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::BuiltinCall("pace_sb_with_capacity".to_string(), vec![cap_local]),
                ));
                return temp;
            } else if obj_name == "List" {
                let elem_ty = if let Some(gargs) = generic_args
                    && gargs.len() == 1
                    && let Some(resolved) =
                        super::super::resolve_ast_type(self.named_types, &gargs[0])
                {
                    resolved
                } else {
                    match &self.current_expected_ty {
                        Some(Ty::List(inner)) => *inner.clone(),
                        _ => match self.local_types.get(obj_id) {
                            Some(Ty::List(inner)) => *inner.clone(),
                            _ => Ty::Int,
                        },
                    }
                };
                let temp = self.new_local(Ty::List(Box::new(elem_ty.clone())));
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::ListNew(elem_ty, cap_local),
                ));
                return temp;
            } else {
                let (k_ty, v_ty) = if let Some(gargs) = generic_args
                    && gargs.len() == 2
                    && let (Some(k), Some(v)) = (
                        super::super::resolve_ast_type(self.named_types, &gargs[0]),
                        super::super::resolve_ast_type(self.named_types, &gargs[1]),
                    ) {
                    (k, v)
                } else {
                    match &self.current_expected_ty {
                        Some(Ty::Map(k, v)) => (*k.clone(), *v.clone()),
                        _ => match self.local_types.get(obj_id) {
                            Some(Ty::Map(k, v)) => (*k.clone(), *v.clone()),
                            _ => (Ty::String, Ty::Int),
                        },
                    }
                };
                let temp = self.new_local(Ty::Map(Box::new(k_ty.clone()), Box::new(v_ty.clone())));
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::MapNewWithCap(k_ty, v_ty, cap_local),
                ));
                return temp;
            }
        } else if let Expr::MemberAccess {
            object,
            member,
            span,
        } = callee
        {
            let mut is_static_method = false;
            if let Expr::Ident(id, name, generic_args, _) = &**object {
                let is_type_name = self
                    .resolved_global_names
                    .get(id)
                    .is_some_and(|m| self.named_types.contains_key(m))
                    || generic_args.is_some();
                if is_type_name {
                    is_static_method = true;
                    is_global = true;
                    if let Some(mangled) = self.resolved_global_names.get(id) {
                        global_name = format!("{}_{}", mangled, member);
                    } else {
                        global_name = format!("{}_{}", name, member);
                    }
                } else if let Some(mangled) = self.resolved_global_names.get(id) {
                    // Check if it's a module alias mapping to a global function or method
                    let possible_global = self
                        .resolved_member_methods
                        .get(span)
                        .cloned()
                        .unwrap_or_else(|| format!("{}_{}", mangled, member));
                    if self.global_functions_env.contains_key(&possible_global)
                        || self.methods_env.contains_key(&possible_global)
                    {
                        is_static_method = true;
                        is_global = true;
                        global_name = possible_global;
                    } else if let Some(&(nid, kind)) = self.named_types.get(&possible_global)
                        && (kind == 0 || kind == 1 || kind == 3)
                    {
                        is_instantiation = true;
                        inst_ty = Some(if kind == 0 {
                            Ty::Struct(nid)
                        } else if kind == 1 {
                            Ty::Class(nid)
                        } else {
                            Ty::Actor(nid)
                        });
                        struct_name = possible_global;
                    }
                }
                let mut ty_opt = self.global_env.get(id).cloned();
                if ty_opt.is_none() {
                    ty_opt = self.local_types.get(id).cloned();
                }
                if let Some(ty) = ty_opt
                    .as_ref()
                    .filter(|t| is_type_name || matches!(t, Ty::Enum(_)))
                {
                    if let Ty::Struct(nid) | Ty::Class(nid) = ty {
                        let mut type_name = "";
                        for (name, &(tid, _)) in self.named_types {
                            if *nid == tid {
                                type_name = name;
                                break;
                            }
                        }
                        let static_name = format!("{}_{}", type_name, member);
                        if self.methods_env.contains_key(&static_name) {
                            is_global = true;
                            global_name = static_name;
                            is_static_method = true;
                        }
                    } else if let Ty::Enum(eid) = ty {
                        let is_variant = is_type_name
                            || self
                                .enum_defs
                                .get(eid)
                                .is_some_and(|variants| variants.iter().any(|v| v.name == *member));
                        if is_variant {
                            is_global = true;
                            global_name = member.to_string();
                            is_static_method = true;
                        }
                    }
                } else if ty_opt.is_none() {
                    if let Some(&(nid, kind)) = self.named_types.get(&name.to_string()) {
                        if kind == 0 || kind == 1 || kind == 3 {
                            let mut type_name = "";
                            for (name, &(tid, _)) in self.named_types {
                                if nid == tid {
                                    type_name = name;
                                    break;
                                }
                            }
                            let static_name = format!("{}_{}", type_name, member);
                            if self.methods_env.contains_key(&static_name) {
                                is_global = true;
                                global_name = static_name;
                                is_static_method = true;
                            }
                        } else if kind == 2 {
                            is_global = true;
                            global_name = member.to_string();
                            is_static_method = true;
                        }
                    } else if let Some(expected) = &self.current_expected_ty {
                        if let Ty::Enum(_eid) = expected {
                            is_global = true;
                            global_name = member.to_string();
                            is_static_method = true;
                        } else if let Ty::Struct(nid) | Ty::Class(nid) = expected {
                            let mut type_name = "";
                            for (name, &(tid, _)) in self.named_types {
                                if *nid == tid {
                                    type_name = name;
                                    break;
                                }
                            }
                            let static_name = format!("{}_{}", type_name, member);
                            if self.methods_env.contains_key(&static_name) {
                                is_global = true;
                                global_name = static_name;
                                is_static_method = true;
                            }
                        }
                    } else if let Some(ext_mangled) =
                        self.resolved_member_methods.get(span).cloned()
                        && ext_mangled.contains("___ext_")
                        && self.methods_env.contains_key(&ext_mangled)
                    {
                        is_global = true;
                        global_name = ext_mangled;
                        is_static_method = true;
                    }
                }
            } else if let Expr::MemberAccess {
                object: mod_obj,
                member: type_member,
                ..
            } = &**object
                && let Expr::Ident(mod_id, _, _, _) = &**mod_obj
                && let Some(mod_mangled) = self.resolved_global_names.get(mod_id)
            {
                let possible_type = format!("{}_{}", mod_mangled, type_member);
                let possible_global = format!("{}_{}", possible_type, member);
                if self.named_types.contains_key(&possible_type)
                    && (self.methods_env.contains_key(&possible_global)
                        || self.global_functions_env.contains_key(&possible_global))
                {
                    is_static_method = true;
                    is_global = true;
                    global_name = possible_global;
                }
            }

            if !is_static_method && !is_instantiation {
                // It's an instance method
                let prev_expected = self.current_expected_ty.take();
                let obj_local = if let Expr::Call {
                    args: wrap_args,
                    span: wrap_span,
                    ..
                } = &**object
                    && wrap_args.len() == 1
                    && self.resolved_extension_wrappers.contains(wrap_span)
                {
                    self.build_expr(&wrap_args[0].expr)
                } else {
                    self.build_expr(object)
                };
                self.current_expected_ty = prev_expected;
                let obj_ty = self.locals[obj_local.0 as usize].clone();
                if let Some(ext_res) = self.try_build_extension_method_call(
                    obj_local,
                    &obj_ty,
                    member,
                    Some(span),
                    args,
                ) {
                    return ext_res;
                }
                if let Some(mono_name) = self.resolved_member_methods.get(span).cloned()
                    && !mono_name.contains("___ext_")
                    && let Some(Ty::Function(ptys, ret)) = self.methods_env.get(&mono_name).cloned()
                    && ptys.first() == Some(&obj_ty)
                    && let Ty::Class(cid) | Ty::Struct(cid) | Ty::Actor(cid) = obj_ty
                {
                    let in_vtable = self
                        .class_vtables
                        .get(&cid)
                        .is_some_and(|vt| vt.iter().any(|e| e.mangled_name == mono_name));
                    if !in_vtable {
                        let (param_names, param_defaults) =
                            self.lookup_fn_param_info(&mono_name, true);
                        let mut all_args = vec![obj_local];
                        all_args.extend(self.build_ordered_call_args(
                            args,
                            param_names.as_deref(),
                            param_defaults.as_deref(),
                            ptys.get(1..).unwrap_or(&[]),
                        ));
                        self.coerce_optional_args(&ptys, &mut all_args);
                        let temp = self.new_local((*ret).clone());
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(temp),
                            Rvalue::GlobalCall(mono_name, all_args),
                        ));
                        return temp;
                    }
                }
                if let Ty::Optional(inner_ty) = obj_ty {
                    return self
                        .build_optional_method_call(obj_local, *inner_ty, member, span, args);
                }
                if args.is_empty() && (member == "isEmpty" || member == "isNotEmpty") {
                    let len_fn = match &obj_ty {
                        Ty::List(_) => Some("pace_list_len"),
                        Ty::String => Some("pace_string_len"),
                        Ty::StringBuilder => Some("pace_sb_len"),
                        Ty::Bytes => Some("pace_bytes_len"),
                        Ty::Map(_, _) => Some("pace_map_len"),
                        Ty::Set(_) => Some("pace_set_len"),
                        _ => None,
                    };
                    if let Some(fn_name) = len_fn {
                        return self.build_is_empty(fn_name, obj_local, member == "isEmpty");
                    }
                }
                if let Some(res) =
                    self.build_collection_method_call(obj_local, &obj_ty, member.as_str(), args)
                {
                    return res;
                }
                if let Ty::String = &obj_ty {
                    let (fn_name, ret_ty) = match member.as_str() {
                        "len" => ("pace_string_len", Ty::Int),
                        "byteLen" => ("pace_string_byte_len", Ty::Int),
                        "byteAt" => ("pace_string_byte_at", Ty::Int),
                        "bytes" => ("pace_string_bytes", Ty::List(Box::new(Ty::Int))),
                        "contains" => ("pace_string_contains", Ty::Bool),
                        "startsWith" => ("pace_string_starts_with", Ty::Bool),
                        "startsWithAt" => ("pace_string_starts_with_at", Ty::Bool),
                        "endsWith" => ("pace_string_ends_with", Ty::Bool),
                        "indexOf" => ("pace_string_index_of", Ty::Int),
                        "indexOfFrom" => ("pace_string_index_of_from", Ty::Int),
                        "lastIndexOf" => ("pace_string_last_index_of", Ty::Int),
                        "trim" => ("pace_string_trim", Ty::String),
                        "trimStart" => ("pace_string_trim_start", Ty::String),
                        "trimEnd" => ("pace_string_trim_end", Ty::String),
                        "slice" => ("pace_string_slice", Ty::String),
                        "sliceBytes" => ("pace_string_slice_bytes", Ty::String),
                        "replace" => ("pace_string_replace", Ty::String),
                        "repeat" => ("pace_string_repeat", Ty::String),
                        "padStart" => ("pace_string_pad_start", Ty::String),
                        "padEnd" => ("pace_string_pad_end", Ty::String),
                        "toLower" => ("pace_string_to_lower", Ty::String),
                        "toUpper" => ("pace_string_to_upper", Ty::String),
                        "asCStr" => ("pace_ffi_pace_to_cstr", Ty::CStr),
                        "split" => ("pace_string_split", Ty::List(Box::new(Ty::String))),
                        "lines" => ("pace_string_lines", Ty::List(Box::new(Ty::String))),
                        "toInt" => (
                            "pace_string_to_int",
                            Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
                        ),
                        "toFloat" => (
                            "pace_string_to_float",
                            Ty::Result(Box::new(Ty::Float), Box::new(Ty::String)),
                        ),
                        "charAt" => ("pace_string_char_at", Ty::Optional(Box::new(Ty::String))),
                        "chars" | "__iter" => ("pace_string_chars", Ty::List(Box::new(Ty::String))),
                        _ => ("", Ty::Void),
                    };
                    if member == "toString" {
                        self.retain_if_rc(obj_local);
                        return obj_local;
                    }
                    if !fn_name.is_empty() {
                        let mut call_args = vec![obj_local];
                        for arg in args {
                            call_args.push(self.build_expr(&arg.expr));
                        }
                        let temp = self.new_local(ret_ty);
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(temp),
                            Rvalue::BuiltinCall(fn_name.to_string(), call_args),
                        ));
                        return temp;
                    }
                } else if let Ty::Ptr(inner) = obj_ty.clone() {
                    match member.as_str() {
                        "read" => {
                            let temp = self.new_local(*inner.clone());
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(temp),
                                Rvalue::PtrRead(obj_local, *inner),
                            ));
                            return temp;
                        }
                        "write" => {
                            let val_local = self.build_expr(&args[0].expr);
                            let temp = self.new_local(Ty::Void);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(temp),
                                Rvalue::PtrWrite(obj_local, val_local, *inner),
                            ));
                            return temp;
                        }
                        "offset" => {
                            let n_local = self.build_expr(&args[0].expr);
                            let temp = self.new_local(Ty::Ptr(inner.clone()));
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(temp),
                                Rvalue::PtrOffset(obj_local, n_local, *inner),
                            ));
                            return temp;
                        }
                        "free" => {
                            let temp = self.new_local(Ty::Void);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(temp),
                                Rvalue::PtrFree(obj_local),
                            ));
                            return temp;
                        }
                        "isNull" | "readPtr" | "writePtr" => {
                            let (fn_name, ret_ty) = match member.as_str() {
                                "isNull" => ("pace_ptr_is_null", Ty::Bool),
                                "readPtr" => ("pace_ptr_read_ptr", Ty::Ptr(Box::new(Ty::Void))),
                                "writePtr" => ("pace_ptr_write_ptr", Ty::Void),
                                other => {
                                    eprintln!("ICE: unexpected Ptr method '{}'", other);
                                    return self.new_local(Ty::Void);
                                }
                            };
                            let mut call_args = vec![obj_local];
                            for arg in args {
                                call_args.push(self.build_expr(&arg.expr));
                            }
                            let temp = self.new_local(ret_ty);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(temp),
                                Rvalue::BuiltinCall(fn_name.to_string(), call_args),
                            ));
                            return temp;
                        }
                        _ => {}
                    }
                } else if let Ty::StringBuilder = &obj_ty {
                    let (fn_name, ret_ty) = match member.as_str() {
                        "len" => ("pace_sb_len", Ty::Int),
                        "append" => ("pace_sb_append", Ty::Void),
                        "appendLine" => ("pace_sb_append_line", Ty::Void),
                        "appendInt" => ("pace_sb_append_int", Ty::Void),
                        "appendByte" => ("pace_sb_append_byte", Ty::Void),
                        "appendFloat" => ("pace_sb_append_float", Ty::Void),
                        "appendBool" => ("pace_sb_append_bool", Ty::Void),
                        "toString" => ("pace_sb_to_string", Ty::String),
                        "clear" => ("pace_sb_clear", Ty::Void),
                        _ => ("", Ty::Void),
                    };
                    if !fn_name.is_empty() {
                        let mut call_args = vec![obj_local];
                        for arg in args {
                            call_args.push(self.build_expr(&arg.expr));
                        }
                        let temp = self.new_local(ret_ty);
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(temp),
                            Rvalue::BuiltinCall(fn_name.to_string(), call_args),
                        ));
                        return temp;
                    }
                } else if let Ty::Bytes = &obj_ty {
                    let (fn_name, ret_ty) = match member.as_str() {
                        "len" => ("pace_bytes_len", Ty::Int),
                        "get" => ("pace_bytes_get", Ty::Int),
                        "set" => ("pace_bytes_set", Ty::Void),
                        "push" => ("pace_bytes_push", Ty::Void),
                        "append" => ("pace_bytes_append", Ty::Void),
                        "concat" => ("pace_bytes_concat", Ty::Bytes),
                        "slice" => ("pace_bytes_slice", Ty::Bytes),
                        "toString" => ("pace_bytes_to_string", Ty::String),
                        "toList" => ("pace_bytes_to_list", Ty::List(Box::new(Ty::Int))),
                        "asPtr" => ("pace_ffi_bytes_data", Ty::Ptr(Box::new(Ty::UInt8))),
                        "clear" => ("pace_bytes_clear", Ty::Void),
                        _ => ("", Ty::Void),
                    };
                    if !fn_name.is_empty() {
                        let mut call_args = vec![obj_local];
                        for arg in args {
                            call_args.push(self.build_expr(&arg.expr));
                        }
                        let temp = self.new_local(ret_ty);
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(temp),
                            Rvalue::BuiltinCall(fn_name.to_string(), call_args),
                        ));
                        return temp;
                    }
                } else if let Ty::CStr = &obj_ty {
                    match member.as_str() {
                        "isNull" => {
                            let temp = self.new_local(Ty::Bool);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(temp),
                                Rvalue::BuiltinCall(
                                    "pace_ptr_is_null".to_string(),
                                    vec![obj_local],
                                ),
                            ));
                            return temp;
                        }
                        "byteLen" => {
                            let temp = self.new_local(Ty::Int);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(temp),
                                Rvalue::BuiltinCall(
                                    "pace_ffi_cstr_len".to_string(),
                                    vec![obj_local],
                                ),
                            ));
                            return temp;
                        }
                        "toString" => {
                            let temp = self.new_local(Ty::String);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(temp),
                                Rvalue::BuiltinCall(
                                    "pace_ffi_cstr_to_pace".to_string(),
                                    vec![obj_local],
                                ),
                            ));
                            return temp;
                        }
                        "asPtr" => {
                            let temp = self.new_local(Ty::Ptr(Box::new(Ty::Void)));
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(temp),
                                Rvalue::PtrCast(obj_local, Ty::Ptr(Box::new(Ty::Void))),
                            ));
                            return temp;
                        }
                        _ => {}
                    }
                } else if obj_ty.is_numeric() {
                    let target_conv = match member.as_str() {
                        "toInt" if matches!(obj_ty, Ty::Int) => return obj_local,
                        "toFloat" | "toF64" if matches!(obj_ty, Ty::Float) => return obj_local,
                        "toI8" if matches!(obj_ty, Ty::Int8) => return obj_local,
                        "toI16" if matches!(obj_ty, Ty::Int16) => return obj_local,
                        "toI32" if matches!(obj_ty, Ty::Int32) => return obj_local,
                        "toI64" if matches!(obj_ty, Ty::Int64) => return obj_local,
                        "toU8" if matches!(obj_ty, Ty::UInt8) => return obj_local,
                        "toU16" if matches!(obj_ty, Ty::UInt16) => return obj_local,
                        "toU32" if matches!(obj_ty, Ty::UInt32) => return obj_local,
                        "toU64" if matches!(obj_ty, Ty::UInt64) => return obj_local,
                        "toF32" if matches!(obj_ty, Ty::Float32) => return obj_local,
                        "toInt" => Some(Ty::Int),
                        "toFloat" | "toF64" => Some(Ty::Float),
                        "toF32" => Some(Ty::Float32),
                        "toI8" => Some(Ty::Int8),
                        "toI16" => Some(Ty::Int16),
                        "toI32" => Some(Ty::Int32),
                        "toI64" => Some(Ty::Int64),
                        "toU8" => Some(Ty::UInt8),
                        "toU16" => Some(Ty::UInt16),
                        "toU32" => Some(Ty::UInt32),
                        "toU64" => Some(Ty::UInt64),
                        _ => None,
                    };
                    if let Some(dst_ty) = target_conv {
                        let temp = self.new_local(dst_ty);
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(temp),
                            Rvalue::Use(obj_local),
                        ));
                        return temp;
                    }
                    if matches!(obj_ty, Ty::Int) {
                        match member.as_str() {
                            "toString" => {
                                let temp = self.new_local(Ty::String);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall(
                                        "pace_int_to_string".to_string(),
                                        vec![obj_local],
                                    ),
                                ));
                                return temp;
                            }
                            "abs" => {
                                let temp = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall(
                                        "pace_int_abs".to_string(),
                                        vec![obj_local],
                                    ),
                                ));
                                return temp;
                            }
                            _ => {}
                        }
                    } else if matches!(obj_ty, Ty::Float) {
                        match member.as_str() {
                            "toString" => {
                                let temp = self.new_local(Ty::String);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall(
                                        "pace_float_to_string".to_string(),
                                        vec![obj_local],
                                    ),
                                ));
                                return temp;
                            }
                            "abs" => {
                                let temp = self.new_local(Ty::Float);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall(
                                        "pace_float_abs".to_string(),
                                        vec![obj_local],
                                    ),
                                ));
                                return temp;
                            }
                            _ => {}
                        }
                    }
                } else if let Ty::Bool = &obj_ty {
                    match member.as_str() {
                        "toInt" => return obj_local,
                        "toString" => {
                            let temp = self.new_local(Ty::String);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(temp),
                                Rvalue::BuiltinCall(
                                    "pace_bool_to_string".to_string(),
                                    vec![obj_local],
                                ),
                            ));
                            return temp;
                        }
                        _ => {}
                    }
                } else if let Ty::Result(ok_ty, err_ty) = &obj_ty {
                    match member.as_str() {
                        "isOk" => {
                            let temp = self.new_local(Ty::Bool);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(temp),
                                Rvalue::ResultIsOk(obj_local),
                            ));
                            return temp;
                        }
                        "isError" => {
                            let ok_local = self.new_local(Ty::Bool);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(ok_local),
                                Rvalue::ResultIsOk(obj_local),
                            ));
                            let temp = self.new_local(Ty::Bool);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(temp),
                                Rvalue::UnaryOp(pace_ast::UnaryOp::Not, ok_local),
                            ));
                            return temp;
                        }
                        "toOptional" => {
                            let cond = self.new_local(Ty::Bool);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(cond),
                                Rvalue::ResultIsOk(obj_local),
                            ));
                            let res_ty = Self::wrap_optional(ok_ty.as_ref());
                            let res = self.new_local(res_ty.clone());
                            let ok_bb = self.new_block();
                            let err_bb = self.new_block();
                            let merge_bb = self.new_block();
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Branch {
                                    cond,
                                    then_block: ok_bb,
                                    else_block: err_bb,
                                });

                            self.current_block = ok_bb;
                            let val_local = self.new_local((**ok_ty).clone());
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(val_local),
                                Rvalue::ResultOk(obj_local),
                            ));
                            let wrapped = self.coerce_to_ty(val_local, &res_ty);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(res),
                                Rvalue::Use(wrapped),
                            ));
                            self.retain_if_rc(res);
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(merge_bb));

                            self.current_block = err_bb;
                            let null_local = self.new_local(Ty::Optional(Box::new(Ty::Void)));
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(null_local),
                                Rvalue::Constant(Constant::Int("0".to_string())),
                            ));
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(res),
                                Rvalue::Use(null_local),
                            ));
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(merge_bb));

                            self.current_block = merge_bb;
                            return res;
                        }
                        "unwrapOr" => {
                            let cond = self.new_local(Ty::Bool);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(cond),
                                Rvalue::ResultIsOk(obj_local),
                            ));
                            let res = self.new_local((**ok_ty).clone());
                            let ok_bb = self.new_block();
                            let err_bb = self.new_block();
                            let merge_bb = self.new_block();
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Branch {
                                    cond,
                                    then_block: ok_bb,
                                    else_block: err_bb,
                                });

                            self.current_block = ok_bb;
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(res),
                                Rvalue::ResultOk(obj_local),
                            ));
                            self.retain_if_rc(res);
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(merge_bb));

                            self.current_block = err_bb;
                            let def_local = self.build_expr(&args[0].expr);
                            let def_coerced = self.coerce_to_ty(def_local, ok_ty.as_ref());
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(res),
                                Rvalue::Use(def_coerced),
                            ));
                            self.retain_if_rc(res);
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(merge_bb));

                            self.current_block = merge_bb;
                            return res;
                        }
                        "map" | "mapError" => {
                            let is_map_ok = member == "map";
                            let fn_local = self.build_expr(&args[0].expr);
                            let mapped_ty = match self.locals[fn_local.0 as usize].clone() {
                                Ty::Closure(_, r) | Ty::Function(_, r) => *r,
                                _ => Ty::Void,
                            };
                            let res_ty = if is_map_ok {
                                Ty::Result(Box::new(mapped_ty.clone()), err_ty.clone())
                            } else {
                                Ty::Result(ok_ty.clone(), Box::new(mapped_ty.clone()))
                            };

                            let cond = self.new_local(Ty::Bool);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(cond),
                                Rvalue::ResultIsOk(obj_local),
                            ));
                            let res = self.new_local(res_ty);
                            let ok_bb = self.new_block();
                            let err_bb = self.new_block();
                            let merge_bb = self.new_block();
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Branch {
                                    cond,
                                    then_block: ok_bb,
                                    else_block: err_bb,
                                });

                            self.current_block = ok_bb;
                            if is_map_ok {
                                let val_local = self.new_local((**ok_ty).clone());
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(val_local),
                                    Rvalue::ResultOk(obj_local),
                                ));
                                let mapped = self.new_local(mapped_ty.clone());
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(mapped),
                                    Rvalue::Call(fn_local, vec![val_local]),
                                ));
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(res),
                                    Rvalue::BuiltinCall("ok".to_string(), vec![mapped]),
                                ));
                            } else {
                                let val_local = self.new_local((**ok_ty).clone());
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(val_local),
                                    Rvalue::ResultOk(obj_local),
                                ));
                                self.retain_if_rc(val_local);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(res),
                                    Rvalue::BuiltinCall("ok".to_string(), vec![val_local]),
                                ));
                            }
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(merge_bb));

                            self.current_block = err_bb;
                            if is_map_ok {
                                let err_local = self.new_local((**err_ty).clone());
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(err_local),
                                    Rvalue::ResultErr(obj_local),
                                ));
                                self.retain_if_rc(err_local);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(res),
                                    Rvalue::BuiltinCall("error".to_string(), vec![err_local]),
                                ));
                            } else {
                                let err_local = self.new_local((**err_ty).clone());
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(err_local),
                                    Rvalue::ResultErr(obj_local),
                                ));
                                let mapped = self.new_local(mapped_ty);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(mapped),
                                    Rvalue::Call(fn_local, vec![err_local]),
                                ));
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(res),
                                    Rvalue::BuiltinCall("error".to_string(), vec![mapped]),
                                ));
                            }
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(merge_bb));

                            self.current_block = merge_bb;
                            return res;
                        }
                        _ => {}
                    }
                } else if let Ty::Weak(inner) = obj_ty {
                    if member.as_str() == "upgrade" {
                        let res = self.new_local(Ty::Optional(inner.clone()));
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(res),
                            Rvalue::BuiltinCall("pace_weak_upgrade".to_string(), vec![obj_local]),
                        ));
                        return res;
                    }
                } else if let Ty::Struct(id) | Ty::Class(id) | Ty::Actor(id) = obj_ty {
                    let target_id = id;
                    let mut curr_id = Some(target_id);
                    let mut resolved_method_name = None;
                    while let Some(cid) = curr_id {
                        let mut tname = "";
                        for (name, &(tid, _)) in self.named_types {
                            if cid == tid {
                                tname = name;
                                break;
                            }
                        }
                        let mname = format!("{}_{}", tname, member);
                        if self.methods_env.contains_key(&mname) {
                            resolved_method_name = Some(mname);
                            break;
                        }
                        curr_id = self.class_parents.get(&cid).copied();
                    }

                    if let Some(method_name) = resolved_method_name {
                        global_name = method_name;

                        // Insert the object as the first argument (self)
                        let method_param_tys: Vec<Ty> = match self.methods_env.get(&global_name) {
                            Some(Ty::Function(ptys, _)) if ptys.len() > 1 => ptys[1..].to_vec(),
                            _ => Vec::new(),
                        };
                        let (method_param_names, method_param_defaults) =
                            self.lookup_fn_param_info(&global_name, true);
                        let ordered_args = self.build_ordered_call_args(
                            args,
                            method_param_names.as_deref(),
                            method_param_defaults.as_deref(),
                            &method_param_tys,
                        );
                        let mut new_arg_locals = vec![obj_local];
                        new_arg_locals.extend(ordered_args);

                        let mut ret_ty = Ty::Int;
                        if let Some(Ty::Function(_, ret)) = self.methods_env.get(&global_name) {
                            ret_ty = *ret.clone();
                        }

                        if matches!(obj_ty, Ty::Class(_))
                            && let Some(vtable) = self.class_vtables.get(&id)
                            && let Some(vtable_idx) = vtable.iter().position(|v| &v.name == member)
                        {
                            let temp = self.new_local(ret_ty);
                            // The arguments are [arg1, arg2, ...] where arg1 is NOT `obj_local` in VirtualCall because VirtualCall takes `obj_local` separately.
                            // Wait, `new_arg_locals` has `obj_local` as its first element.
                            // `VirtualCall`'s `args` vector should NOT include `self`? Actually, it's easier to include `self` in `args` just like `GlobalCall`!
                            // Let's pass `new_arg_locals` but skip the first element if we pass `obj_local` separately! Or just pass `new_arg_locals[1..].to_vec()`.
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(temp),
                                Rvalue::VirtualCall(
                                    vtable_idx,
                                    obj_local,
                                    new_arg_locals[1..].to_vec(),
                                ),
                            ));
                            return temp;
                        }

                        let temp = self.new_local(ret_ty);
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(temp),
                            Rvalue::GlobalCall(global_name, new_arg_locals),
                        ));
                        return temp;
                    }
                } else if let Ty::DynTrait(trait_id) = obj_ty
                    && let Some((slot_idx, mty)) =
                        self.trait_methods.get(&trait_id).and_then(|methods| {
                            methods
                                .iter()
                                .enumerate()
                                .find(|(_, (mname, _))| mname == member)
                                .map(|(idx, (_, ty))| (idx, ty.clone()))
                        })
                {
                    let (param_tys, ret_ty) = match mty {
                        Ty::Function(pts, r) => (pts[1..].to_vec(), *r),
                        _ => (Vec::new(), Ty::Void),
                    };
                    let ordered_args = self.build_ordered_call_args(args, None, None, &param_tys);
                    let temp = self.new_local(ret_ty);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::DynCall(trait_id, slot_idx, obj_local, ordered_args),
                    ));
                    return temp;
                }
            }
        }

        if is_instantiation
            && let Some(ty) = inst_ty
        {
            let init_name = format!("{}_init", struct_name);
            let mut has_init = false;
            for fn_name in self.global_fns.values() {
                if *fn_name == init_name {
                    has_init = true;
                    break;
                }
            }
            if !has_init && self.methods_env.contains_key(&init_name) {
                has_init = true;
            }

            let temp = self.new_local(ty.clone());

            if has_init {
                let init_param_tys: Vec<Ty> = match self.methods_env.get(&init_name) {
                    Some(Ty::Function(ptys, _)) if ptys.len() > 1 => ptys[1..].to_vec(),
                    _ => Vec::new(),
                };
                let (init_param_names, init_param_defaults) =
                    self.lookup_fn_param_info(&init_name, true);
                let arg_locals = self.build_ordered_call_args(
                    args,
                    init_param_names.as_deref(),
                    init_param_defaults.as_deref(),
                    &init_param_tys,
                );
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::Instantiate(ty.clone(), vec![]),
                ));

                let mut call_args = vec![temp];
                call_args.extend(arg_locals);

                let ret_dummy = self.new_local(Ty::Void);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(ret_dummy),
                    Rvalue::GlobalCall(init_name, call_args),
                ));
            } else {
                let (expected_field_names, expected_field_tys): (Vec<String>, Vec<Ty>) = match &ty {
                    Ty::Struct(id) => self
                        .struct_defs
                        .get(id)
                        .map(|fs| {
                            (
                                fs.iter().map(|f| f.name.clone()).collect(),
                                fs.iter().map(|f| f.ty.clone()).collect(),
                            )
                        })
                        .unwrap_or_default(),
                    Ty::Class(id) | Ty::Actor(id) => self
                        .class_defs
                        .get(id)
                        .map(|fs| {
                            (
                                fs.iter().map(|f| f.name.clone()).collect(),
                                fs.iter().map(|f| f.ty.clone()).collect(),
                            )
                        })
                        .unwrap_or_default(),
                    _ => (Vec::new(), Vec::new()),
                };
                let arg_locals = self.build_ordered_call_args(
                    args,
                    Some(&expected_field_names),
                    None,
                    &expected_field_tys,
                );
                if matches!(ty, Ty::Class(_) | Ty::Actor(_) | Ty::Struct(_)) {
                    for (i, arg_local) in arg_locals.iter().enumerate() {
                        if expected_field_tys
                            .get(i)
                            .is_some_and(|t| self.is_owned_field_rc_ty(t))
                        {
                            self.push_stmt(Statement::Retain(Lvalue::Local(*arg_local)));
                        }
                    }
                }
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::Instantiate(ty, arg_locals),
                ));
            }
            return temp;
        }

        if is_global {
            let mut ret_ty = Ty::Int;
            let mut is_enum_variant = false;
            let mut enum_id = None;

            let mut param_tys_opt = None;
            if let Some(Ty::Function(ptys, ret)) = self.global_functions_env.get(&global_name) {
                param_tys_opt = Some(ptys.clone());
                ret_ty = *ret.clone();
            } else if let Some(Ty::Function(ptys, ret)) = self.methods_env.get(&global_name) {
                param_tys_opt = Some(ptys.clone());
                ret_ty = *ret.clone();
            }

            if let Expr::MemberAccess { object, .. } = callee
                && let Expr::Ident(id, name, _, _) = &**object
            {
                if let Some(Ty::Enum(eid)) = self.global_env.get(id) {
                    is_enum_variant = true;
                    enum_id = Some(*eid);
                } else if let Some(&(eid, 2)) = self.named_types.get(&name.to_string()) {
                    is_enum_variant = true;
                    enum_id = Some(eid);
                }
            }

            if !self.global_functions_env.contains_key(&global_name)
                && !self.methods_env.contains_key(&global_name)
                && let Some(expected) = &self.current_expected_ty
                && let Ty::Enum(eid) = expected
            {
                is_enum_variant = true;
                enum_id = Some(*eid);
            }

            if is_enum_variant
                && let Some(eid) = enum_id
            {
                let enum_prefix =
                    super::super::module_prefix_for_id(self.resolved_global_names, eid);
                let (v_names, v_tys): (Vec<String>, Vec<Ty>) = self
                    .enum_defs
                    .get(&eid)
                    .and_then(|vs| vs.iter().find(|v| v.name == global_name))
                    .and_then(|v| v.fields.as_ref())
                    .map(|fs| {
                        let mut ns = Vec::with_capacity(fs.len());
                        let mut ts = Vec::with_capacity(fs.len());
                        for (fname, fty) in fs {
                            ns.push(fname.to_string());
                            ts.push(
                                super::super::resolve_ast_type_in_prefix(
                                    self.named_types,
                                    enum_prefix,
                                    fty,
                                )
                                .unwrap_or(Ty::Int),
                            );
                        }
                        (ns, ts)
                    })
                    .unwrap_or_default();
                let arg_locals = self.build_ordered_call_args(
                    args,
                    if v_names.is_empty() {
                        None
                    } else {
                        Some(&v_names)
                    },
                    None,
                    &v_tys,
                );
                for (i, arg_local) in arg_locals.iter().enumerate() {
                    if v_tys.get(i).is_some_and(|t| self.is_owned_field_rc_ty(t)) {
                        self.push_stmt(Statement::Retain(Lvalue::Local(*arg_local)));
                    }
                }
                let temp = self.new_local(Ty::Enum(eid));
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::InstantiateEnum(eid, global_name.clone(), arg_locals),
                ));
                return temp;
            }

            let (param_names, param_defaults) = self.lookup_fn_param_info(&global_name, false);
            let is_extern = self.extern_fn_names.contains(&global_name);
            let arg_locals = self.build_ordered_call_args_inner(
                args,
                param_names.as_deref(),
                param_defaults.as_deref(),
                param_tys_opt.as_deref().unwrap_or(&[]),
                is_extern,
            );
            let temp = self.new_local(ret_ty);
            self.push_stmt(Statement::Assign(
                Lvalue::Local(temp),
                Rvalue::GlobalCall(global_name, arg_locals),
            ));
            return temp;
        }

        let mut arg_locals = Vec::new();
        for pace_hir::HirCallArg { expr: arg, .. } in args {
            arg_locals.push(self.build_expr(arg));
        }

        let callee_local = self.build_expr(callee);
        let (param_tys_opt, ret_ty) = match self.locals[callee_local.0 as usize].clone() {
            Ty::Closure(ptys, ret) | Ty::Function(ptys, ret) => (Some(ptys), *ret),
            _ => (None, Ty::Int),
        };
        if let Some(ptys) = param_tys_opt {
            self.coerce_optional_args(&ptys, &mut arg_locals);
        }
        let temp = self.new_local(ret_ty);
        self.push_stmt(Statement::Assign(
            Lvalue::Local(temp),
            Rvalue::Call(callee_local, arg_locals),
        ));
        temp
    }

    pub(super) fn build_builtin_call_expr(&mut self, name: &str, args: &[Expr]) -> Local {
        let expected_res = if name == "ok" || name == "error" {
            if let Some(Ty::Result(o, e)) = &self.current_expected_ty {
                Some((o.clone(), e.clone()))
            } else {
                None
            }
        } else {
            None
        };
        let mut arg_locals = Vec::with_capacity(args.len());
        for arg in args {
            if let Some((o, e)) = &expected_res {
                let target = if name == "ok" { o.as_ref() } else { e.as_ref() };
                let prev = self.current_expected_ty.take();
                self.current_expected_ty = Some(target.clone());
                let al = self.build_expr(arg);
                self.current_expected_ty = prev;
                arg_locals.push(self.coerce_to_ty(al, target));
            } else {
                arg_locals.push(self.build_expr(arg));
            }
        }
        let ret_ty = if name == "sleep" {
            Ty::Future(Box::new(Ty::Void))
        } else if name == "panic" {
            Ty::Never
        } else if name.starts_with("pace_") {
            pace_ty::builtins::lookup_pace_builtin(name)
                .map(|(_, ret)| ret.to_ty())
                .unwrap_or(Ty::Int)
        } else if name == "ok" {
            if let Some(Ty::Result(o, e)) = &self.current_expected_ty {
                Ty::Result(o.clone(), e.clone())
            } else {
                let ok_ty = arg_locals
                    .first()
                    .map(|l| self.locals[l.0 as usize].clone())
                    .unwrap_or(Ty::Void);
                Ty::Result(Box::new(ok_ty), Box::new(Ty::Void))
            }
        } else if name == "error" {
            if let Some(Ty::Result(o, e)) = &self.current_expected_ty {
                Ty::Result(o.clone(), e.clone())
            } else {
                let err_ty = arg_locals
                    .first()
                    .map(|l| self.locals[l.0 as usize].clone())
                    .unwrap_or(Ty::Void);
                Ty::Result(Box::new(Ty::Void), Box::new(err_ty))
            }
        } else {
            Ty::Int
        };
        let temp = self.new_local(ret_ty);
        self.push_stmt(Statement::Assign(
            Lvalue::Local(temp),
            Rvalue::BuiltinCall(name.to_string(), arg_locals),
        ));
        temp
    }

    pub(super) fn lookup_fn_param_info(
        &self,
        fn_key: &str,
        strip_self: bool,
    ) -> (Option<Vec<String>>, Option<Vec<Option<pace_hir::Expr>>>) {
        let names = self.fn_param_names.get(fn_key).map(|ns| {
            if strip_self && ns.first().map(|s| s.as_str()) == Some("self") {
                ns[1..].to_vec()
            } else {
                ns.clone()
            }
        });
        let defaults = self.fn_param_defaults.get(fn_key).map(|ds| {
            if strip_self && !ds.is_empty() {
                ds[1..].to_vec()
            } else {
                ds.clone()
            }
        });
        (names, defaults)
    }

    pub(super) fn build_ordered_call_args(
        &mut self,
        args: &[pace_hir::HirCallArg],
        expected_names: Option<&[String]>,
        expected_defaults: Option<&[Option<pace_hir::Expr>]>,
        expected_tys: &[Ty],
    ) -> Vec<Local> {
        self.build_ordered_call_args_inner(
            args,
            expected_names,
            expected_defaults,
            expected_tys,
            false,
        )
    }

    fn build_single_call_arg(&mut self, arg: &Expr, exp_ty: Option<&Ty>, is_extern: bool) -> Local {
        let prev = self.current_expected_ty.take();
        self.current_expected_ty = exp_ty.cloned();
        let mut l = self.build_expr(arg);
        self.current_expected_ty = prev;
        if let Some(exp_ty) = exp_ty {
            if is_extern && matches!(exp_ty, Ty::Closure(_, _) | Ty::Function(_, _)) {
                if let Ty::Closure(ps, r) = self.locals[l.0 as usize].clone() {
                    let cur_bb = self.current_block.0 as usize;
                    if let Some(Statement::Assign(Lvalue::Local(dst), rval)) =
                        self.blocks[cur_bb].statements.last_mut()
                        && *dst == l
                        && let Rvalue::MakeClosure(cname, caps) = rval
                        && caps.is_empty()
                    {
                        *rval = Rvalue::GlobalRead(cname.clone());
                        self.locals[l.0 as usize] = Ty::Function(ps, r);
                        if let Some(top) = self.scope_stack.last_mut()
                            && let Some(pos) = top.iter().rposition(|&x| x == l)
                        {
                            top.remove(pos);
                        }
                        self.scope_managed_locals.remove(&l);
                    }
                }
                return l;
            }
            l = self.coerce_to_ty(l, exp_ty);
        }
        l
    }

    fn build_ordered_call_args_inner(
        &mut self,
        args: &[pace_hir::HirCallArg],
        expected_names: Option<&[String]>,
        expected_defaults: Option<&[Option<pace_hir::Expr>]>,
        expected_tys: &[Ty],
        is_extern: bool,
    ) -> Vec<Local> {
        let has_named = args.iter().any(|a| a.label.is_some());
        if !has_named && (expected_names.is_none() || args.len() >= expected_tys.len()) {
            let mut built = Vec::with_capacity(args.len());
            for (i, pace_hir::HirCallArg { expr: arg, .. }) in args.iter().enumerate() {
                built.push(self.build_single_call_arg(arg, expected_tys.get(i), is_extern));
            }
            return built;
        }

        let slot_count = expected_names
            .map_or(0, |ns| ns.len())
            .max(expected_tys.len());
        let mut slots: Vec<Option<Local>> = vec![None; slot_count];
        let mut pos_idx = 0usize;

        for pace_hir::HirCallArg { label, expr: arg } in args {
            let slot = if let Some(lbl) = label {
                expected_names.and_then(|ns| ns.iter().position(|n| n == lbl))
            } else {
                let idx = pos_idx;
                pos_idx += 1;
                (idx < slot_count).then_some(idx)
            };
            if let Some(s) = slot {
                slots[s] = Some(self.build_single_call_arg(arg, expected_tys.get(s), is_extern));
            } else {
                self.build_expr(arg);
            }
        }

        slots
            .into_iter()
            .enumerate()
            .map(|(i, opt_l)| {
                if let Some(l) = opt_l {
                    l
                } else if let Some(Some(def_expr)) = expected_defaults.and_then(|ds| ds.get(i)) {
                    let prev = self.current_expected_ty.take();
                    self.current_expected_ty = expected_tys.get(i).cloned();
                    let mut l = self.build_expr(def_expr);
                    self.current_expected_ty = prev;
                    if let Some(exp_ty) = expected_tys.get(i) {
                        l = self.coerce_to_ty(l, exp_ty);
                    }
                    l
                } else {
                    let null_local = self.build_expr(&Expr::Null(pace_span::Span::DUMMY));
                    if let Some(exp_ty) = expected_tys.get(i) {
                        self.coerce_to_ty(null_local, exp_ty)
                    } else {
                        null_local
                    }
                }
            })
            .collect()
    }
}
