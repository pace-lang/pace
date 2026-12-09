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
                if name == "List" {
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
                    if matches!(ty, Ty::Struct(_) | Ty::Class(_) | Ty::Actor(_)) {
                        is_instantiation = true;
                        inst_ty = Some(ty.clone());
                        let nid = match ty {
                            Ty::Struct(i) => i,
                            Ty::Class(i) => i,
                            Ty::Actor(i) => i,
                            _ => unreachable!(),
                        };
                        for (name, &(tid, _)) in self.named_types {
                            if *nid == tid {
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
            } else if let Expr::OptionalMemberAccess { object, member, .. } = callee {
                let obj_local = self.build_expr(object);
                let obj_ty = self.locals[obj_local.0 as usize].clone();
                if let Ty::Optional(inner_ty) = obj_ty {
                    return self.build_optional_method_call(obj_local, *inner_ty, member, args);
                }
            } else if let Expr::MemberAccess { object, member, .. } = callee
                && member == "zero"
                && let Expr::Ident(_, obj_name, _, _) = &**object
                && obj_name == "Ptr"
            {
                let temp = self.new_local(Ty::Ptr);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::BuiltinCall("pace_ptr_null".to_string(), vec![]),
                ));
                return temp;
            } else if let Expr::MemberAccess { object, member, .. } = callee
                && member == "withCapacity"
                && let Expr::Ident(obj_id, obj_name, _, _) = &**object
                && (obj_name == "List" || obj_name == "Map")
            {
                let cap_local = self.build_expr(&args[0].expr);
                if obj_name == "List" {
                    let elem_ty = match self.local_types.get(obj_id) {
                        Some(Ty::List(inner)) => *inner.clone(),
                        _ => match &self.current_expected_ty {
                            Some(Ty::List(inner)) => *inner.clone(),
                            _ => Ty::Int,
                        },
                    };
                    let temp = self.new_local(Ty::List(Box::new(elem_ty.clone())));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::ListNew(elem_ty, cap_local),
                    ));
                    return temp;
                } else {
                    let (k_ty, v_ty) = match self.local_types.get(obj_id) {
                        Some(Ty::Map(k, v)) => (*k.clone(), *v.clone()),
                        _ => match &self.current_expected_ty {
                            Some(Ty::Map(k, v)) => (*k.clone(), *v.clone()),
                            _ => (Ty::String, Ty::Int),
                        },
                    };
                    let temp = self.new_local(Ty::Map(Box::new(k_ty.clone()), Box::new(v_ty.clone())));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::MapNewWithCap(k_ty, v_ty, cap_local),
                    ));
                    return temp;
                }
            } else if let Expr::MemberAccess { object, member, span } = callee {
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
                            && (kind == 0 || kind == 1 || kind == 3) {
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
                    if let Some(ty) = ty_opt.as_ref().filter(|t| is_type_name || matches!(t, Ty::Enum(_))) {
                        if matches!(ty, Ty::Struct(_) | Ty::Class(_)) {
                            let mut type_name = "";
                            let nid = match ty {
                                Ty::Struct(i) => i,
                                Ty::Class(i) => i,
                                _ => unreachable!(),
                            };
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
                        } else if let Ty::Enum(_) = ty {
                            is_global = true;
                            global_name = member.to_string();
                            is_static_method = true;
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
                    let is_super = matches!(&**object, Expr::Super(_));
                    let prev_expected = self.current_expected_ty.take();
                    let obj_local = self.build_expr(object);
                    self.current_expected_ty = prev_expected;
                    let obj_ty = self.locals[obj_local.0 as usize].clone();
                    if let Ty::Optional(inner_ty) = obj_ty {
                        return self.build_optional_method_call(obj_local, *inner_ty, member, args);
                    }
                    if args.is_empty() && (member == "isEmpty" || member == "isNotEmpty") {
                        let len_fn = match &obj_ty {
                            Ty::List(_) => Some("pace_list_len"),
                            Ty::String => Some("pace_string_len"),
                            Ty::StringBuilder => Some("pace_sb_len"),
                            Ty::Map(_, _) => Some("pace_map_len"),
                            Ty::Set(_) => Some("pace_set_len"),
                            _ => None,
                        };
                        if let Some(fn_name) = len_fn {
                            return self.build_is_empty(fn_name, obj_local, member == "isEmpty");
                        }
                    }
                    if let Ty::List(elem_ty) = &obj_ty {
                        match member.as_str() {
                            "__iter" => {
                                return obj_local;
                            }
                            "len" => {
                                let temp = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall("pace_list_len".to_string(), vec![obj_local]),
                                ));
                                return temp;
                            }
                            "push" | "add" => {
                                let temp = self.new_local(Ty::Void);
                                if let Some(arg0) = args.first() {
                                    let prev = self.current_expected_ty.take();
                                    self.current_expected_ty = Some(*elem_ty.clone());
                                    let arg_local = self.build_expr(&arg0.expr);
                                    self.current_expected_ty = prev;
                                    let arg_local = self.coerce_to_ty(arg_local, elem_ty);
                                    self.push_stmt(Statement::Assign(
                                        Lvalue::Local(temp),
                                        Rvalue::BuiltinCall("pace_list_push".to_string(), vec![obj_local, arg_local]),
                                    ));
                                }
                                return temp;
                            }
                            "insert" => {
                                let temp = self.new_local(Ty::Void);
                                if let (Some(arg0), Some(arg1)) = (args.first(), args.get(1)) {
                                    let idx_local = self.build_expr(&arg0.expr);
                                    let prev = self.current_expected_ty.take();
                                    self.current_expected_ty = Some(*elem_ty.clone());
                                    let val_local = self.build_expr(&arg1.expr);
                                    self.current_expected_ty = prev;
                                    let val_local = self.coerce_to_ty(val_local, elem_ty);
                                    self.push_stmt(Statement::Assign(
                                        Lvalue::Local(temp),
                                        Rvalue::BuiltinCall("pace_list_insert".to_string(), vec![obj_local, idx_local, val_local]),
                                    ));
                                }
                                return temp;
                            }
                            "removeAt" => {
                                let temp = self.new_local(*elem_ty.clone());
                                if let Some(arg0) = args.first() {
                                    let idx_local = self.build_expr(&arg0.expr);
                                    self.push_stmt(Statement::Assign(
                                        Lvalue::Local(temp),
                                        Rvalue::BuiltinCall("pace_list_remove_at".to_string(), vec![obj_local, idx_local]),
                                    ));
                                }
                                return temp;
                            }
                            "contains" | "indexOf" => {
                                let prev = self.current_expected_ty.take();
                                self.current_expected_ty = Some(*elem_ty.clone());
                                let val_local = self.build_expr(&args[0].expr);
                                self.current_expected_ty = prev;
                                let is_prim_opt = matches!(
                                    elem_ty.as_ref(),
                                    Ty::Optional(inner) if matches!(**inner, Ty::Int | Ty::Float | Ty::Bool)
                                );
                                let val_local = if is_prim_opt {
                                    self.coerce_to_ty(val_local, elem_ty)
                                } else {
                                    val_local
                                };
                                let suffix = match elem_ty.as_ref() {
                                    Ty::String => "str",
                                    Ty::Float => "float",
                                    Ty::Optional(inner) if matches!(**inner, Ty::Int | Ty::Bool) => {
                                        "opt_int"
                                    }
                                    Ty::Optional(inner) if matches!(**inner, Ty::Float) => {
                                        "opt_float"
                                    }
                                    Ty::Class(_)
                                    | Ty::List(_)
                                    | Ty::Map(_, _)
                                    | Ty::Set(_)
                                    | Ty::StringBuilder
                                    | Ty::Closure(_, _) => "ptr",
                                    _ => "int",
                                };
                                let prefix = if member == "contains" { "pace_list_contains_" } else { "pace_list_index_of_" };
                                let ret_ty = if member == "contains" { Ty::Bool } else { Ty::Int };
                                let temp = self.new_local(ret_ty);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall(format!("{}{}", prefix, suffix), vec![obj_local, val_local]),
                                ));
                                return temp;
                            }
                            "slice" => {
                                let start_local = self.build_expr(&args[0].expr);
                                let end_local = self.build_expr(&args[1].expr);
                                let temp = self.new_local(Ty::List(elem_ty.clone()));
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall("pace_list_slice".to_string(), vec![obj_local, start_local, end_local]),
                                ));
                                return temp;
                            }
                            "reversed" => {
                                let temp = self.new_local(Ty::List(elem_ty.clone()));
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall("pace_list_reversed".to_string(), vec![obj_local]),
                                ));
                                return temp;
                            }
                            "reverse" => {
                                let temp = self.new_local(Ty::Void);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall("pace_list_reverse".to_string(), vec![obj_local]),
                                ));
                                return temp;
                            }
                            "sort" => {
                                let sort_fn = match elem_ty.as_ref() {
                                    Ty::Float => "pace_list_sort_float",
                                    Ty::String => "pace_list_sort_str",
                                    Ty::Optional(inner) if matches!(**inner, Ty::Int | Ty::Bool) => {
                                        "pace_list_sort_opt_int"
                                    }
                                    Ty::Optional(inner) if matches!(**inner, Ty::Float) => {
                                        "pace_list_sort_opt_float"
                                    }
                                    _ => "pace_list_sort_int",
                                };
                                let temp = self.new_local(Ty::Void);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall(sort_fn.to_string(), vec![obj_local]),
                                ));
                                return temp;
                            }
                            "sorted" => {
                                let cloned = self.new_local(Ty::List(elem_ty.clone()));
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(cloned),
                                    Rvalue::BuiltinCall("pace_list_clone".to_string(), vec![obj_local]),
                                ));
                                let sort_fn = match elem_ty.as_ref() {
                                    Ty::Float => "pace_list_sort_float",
                                    Ty::String => "pace_list_sort_str",
                                    Ty::Optional(inner) if matches!(**inner, Ty::Int | Ty::Bool) => {
                                        "pace_list_sort_opt_int"
                                    }
                                    Ty::Optional(inner) if matches!(**inner, Ty::Float) => {
                                        "pace_list_sort_opt_float"
                                    }
                                    _ => "pace_list_sort_int",
                                };
                                let dummy = self.new_local(Ty::Void);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(dummy),
                                    Rvalue::BuiltinCall(sort_fn.to_string(), vec![cloned]),
                                ));
                                return cloned;
                            }
                            "clone" => {
                                let temp = self.new_local(Ty::List(elem_ty.clone()));
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall("pace_list_clone".to_string(), vec![obj_local]),
                                ));
                                return temp;
                            }
                            "concat" => {
                                let other_local = self.build_expr(&args[0].expr);
                                let temp = self.new_local(Ty::List(elem_ty.clone()));
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall(
                                        "pace_list_concat".to_string(),
                                        vec![obj_local, other_local],
                                    ),
                                ));
                                return temp;
                            }
                            "take" | "skip" => {
                                let n_local = self.build_expr(&args[0].expr);
                                let fn_name = if member == "take" {
                                    "pace_list_take"
                                } else {
                                    "pace_list_skip"
                                };
                                let temp = self.new_local(Ty::List(elem_ty.clone()));
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall(fn_name.to_string(), vec![obj_local, n_local]),
                                ));
                                return temp;
                            }
                            "chunk" => {
                                let size_local = self.build_expr(&args[0].expr);
                                let temp = self.new_local(Ty::List(Box::new(Ty::List(elem_ty.clone()))));
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall(
                                        "pace_list_chunk".to_string(),
                                        vec![obj_local, size_local],
                                    ),
                                ));
                                return temp;
                            }
                            "lastIndexOf" => {
                                let val_local = self.build_expr(&args[0].expr);
                                let fn_name = match elem_ty.as_ref() {
                                    Ty::Float => "pace_list_last_index_of_float",
                                    Ty::String => "pace_list_last_index_of_str",
                                    _ => "pace_list_last_index_of_int",
                                };
                                let temp = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall(
                                        fn_name.to_string(),
                                        vec![obj_local, val_local],
                                    ),
                                ));
                                return temp;
                            }
                            "sum" => {
                                let fn_name = if matches!(elem_ty.as_ref(), Ty::Float) {
                                    "pace_list_sum_float"
                                } else {
                                    "pace_list_sum_int"
                                };
                                let temp = self.new_local((**elem_ty).clone());
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall(fn_name.to_string(), vec![obj_local]),
                                ));
                                return temp;
                            }
                            "min" | "max" => {
                                let is_min = member == "min";
                                let fn_name = match elem_ty.as_ref() {
                                    Ty::Float => {
                                        if is_min { "pace_list_min_float" } else { "pace_list_max_float" }
                                    }
                                    Ty::String => {
                                        if is_min { "pace_list_min_str" } else { "pace_list_max_str" }
                                    }
                                    _ => {
                                        if is_min { "pace_list_min_int" } else { "pace_list_max_int" }
                                    }
                                };
                                let len_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(len_local),
                                    Rvalue::BuiltinCall("pace_list_len".to_string(), vec![obj_local]),
                                ));
                                let zero_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(zero_local),
                                    Rvalue::Constant(Constant::Int("0".to_string())),
                                ));
                                let cond = self.new_local(Ty::Bool);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(cond),
                                    Rvalue::BinaryOp(pace_ast::BinaryOp::Gt, len_local, zero_local),
                                ));
                                let res_ty = Self::wrap_optional(elem_ty.as_ref());
                                let res = self.new_local(res_ty.clone());
                                let some_bb = self.new_block();
                                let none_bb = self.new_block();
                                let merge_bb = self.new_block();
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Branch {
                                        cond,
                                        then_block: some_bb,
                                        else_block: none_bb,
                                    });

                                self.current_block = some_bb;
                                let raw_best = self.new_local((**elem_ty).clone());
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(raw_best),
                                    Rvalue::BuiltinCall(fn_name.to_string(), vec![obj_local]),
                                ));
                                let wrapped = self.coerce_to_ty(raw_best, &res_ty);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(res),
                                    Rvalue::Use(wrapped),
                                ));
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Goto(merge_bb));

                                self.current_block = none_bb;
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
                            "zip" => {
                                let prev_zip_exp = self.current_expected_ty.take();
                                let other_local = self.build_expr(&args[0].expr);
                                self.current_expected_ty = prev_zip_exp;
                                let other_elem = match self.locals[other_local.0 as usize].clone() {
                                    Ty::List(e) => *e,
                                    _ => Ty::Any,
                                };
                                let len_a = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(len_a),
                                    Rvalue::BuiltinCall("pace_list_len".to_string(), vec![obj_local]),
                                ));
                                let len_b = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(len_b),
                                    Rvalue::BuiltinCall("pace_list_len".to_string(), vec![other_local]),
                                ));
                                let a_lt_b = self.new_local(Ty::Bool);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(a_lt_b),
                                    Rvalue::BinaryOp(pace_ast::BinaryOp::Lt, len_a, len_b),
                                ));
                                let min_len = self.new_local(Ty::Int);
                                let ta = self.new_block();
                                let tb = self.new_block();
                                let after_min = self.new_block();
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Branch {
                                        cond: a_lt_b,
                                        then_block: ta,
                                        else_block: tb,
                                    });
                                self.current_block = ta;
                                self.push_stmt(Statement::Assign(Lvalue::Local(min_len), Rvalue::Use(len_a)));
                                self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Goto(after_min));
                                self.current_block = tb;
                                self.push_stmt(Statement::Assign(Lvalue::Local(min_len), Rvalue::Use(len_b)));
                                self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Goto(after_min));
                                self.current_block = after_min;

                                let pair_list_ty = Ty::List(Box::new(Ty::Any));
                                let res_local = self.new_local(Ty::List(Box::new(pair_list_ty.clone())));
                                let res_cap = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(res_cap),
                                    Rvalue::Use(min_len),
                                ));
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(res_local),
                                    Rvalue::ListNew(pair_list_ty, res_cap),
                                ));
                                let idx_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(idx_local),
                                    Rvalue::Constant(Constant::Int("0".to_string())),
                                ));
                                let one_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(one_local),
                                    Rvalue::Constant(Constant::Int("1".to_string())),
                                ));
                                let cond_bb = self.new_block();
                                let body_bb = self.new_block();
                                let done_bb = self.new_block();
                                self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Goto(cond_bb));
                                self.current_block = cond_bb;
                                let cond = self.new_local(Ty::Bool);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(cond),
                                    Rvalue::BinaryOp(pace_ast::BinaryOp::Lt, idx_local, min_len),
                                ));
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Branch {
                                        cond,
                                        then_block: body_bb,
                                        else_block: done_bb,
                                    });
                                self.current_block = body_bb;
                                let ea = self.new_local((**elem_ty).clone());
                                self.push_stmt(Statement::Assign(Lvalue::Local(ea), Rvalue::ListGet(obj_local, idx_local)));
                                let eb = self.new_local(other_elem);
                                self.push_stmt(Statement::Assign(Lvalue::Local(eb), Rvalue::ListGet(other_local, idx_local)));
                                let ea_any = self.coerce_to_ty(ea, &Ty::Any);
                                let eb_any = self.coerce_to_ty(eb, &Ty::Any);
                                let pair = self.new_local(Ty::List(Box::new(Ty::Any)));
                                let pcap = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(Lvalue::Local(pcap), Rvalue::Constant(Constant::Int("2".to_string()))));
                                self.push_stmt(Statement::Assign(Lvalue::Local(pair), Rvalue::ListNew(Ty::Any, pcap)));
                                let d1 = self.new_local(Ty::Void);
                                self.push_stmt(Statement::Assign(Lvalue::Local(d1), Rvalue::BuiltinCall("pace_list_push".to_string(), vec![pair, ea_any])));
                                let d2 = self.new_local(Ty::Void);
                                self.push_stmt(Statement::Assign(Lvalue::Local(d2), Rvalue::BuiltinCall("pace_list_push".to_string(), vec![pair, eb_any])));
                                let d3 = self.new_local(Ty::Void);
                                self.push_stmt(Statement::Assign(Lvalue::Local(d3), Rvalue::BuiltinCall("pace_list_push".to_string(), vec![res_local, pair])));
                                self.release_and_zero_if_rc(pair);
                                self.release_and_zero_if_rc(eb_any);
                                self.release_and_zero_if_rc(ea_any);
                                let next_idx = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(next_idx),
                                    Rvalue::BinaryOp(pace_ast::BinaryOp::Add, idx_local, one_local),
                                ));
                                self.push_stmt(Statement::Assign(Lvalue::Local(idx_local), Rvalue::Use(next_idx)));
                                self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Goto(cond_bb));
                                self.current_block = done_bb;
                                return res_local;
                            }
                            "remove" => {
                                let prev = self.current_expected_ty.take();
                                self.current_expected_ty = Some(*elem_ty.clone());
                                let val_local = self.build_expr(&args[0].expr);
                                self.current_expected_ty = prev;
                                let is_prim_opt = matches!(
                                    elem_ty.as_ref(),
                                    Ty::Optional(inner) if matches!(**inner, Ty::Int | Ty::Float | Ty::Bool)
                                );
                                let val_local = if is_prim_opt {
                                    self.coerce_to_ty(val_local, elem_ty)
                                } else {
                                    val_local
                                };
                                let idx_fn = match elem_ty.as_ref() {
                                    Ty::Int | Ty::Bool => "pace_list_index_of_int",
                                    Ty::Float => "pace_list_index_of_float",
                                    Ty::String => "pace_list_index_of_str",
                                    Ty::Optional(inner) if matches!(**inner, Ty::Int | Ty::Bool) => {
                                        "pace_list_index_of_opt_int"
                                    }
                                    Ty::Optional(inner) if matches!(**inner, Ty::Float) => {
                                        "pace_list_index_of_opt_float"
                                    }
                                    _ => "pace_list_index_of_ptr",
                                };
                                let idx_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(idx_local),
                                    Rvalue::BuiltinCall(idx_fn.to_string(), vec![obj_local, val_local]),
                                ));
                                let zero = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(zero),
                                    Rvalue::Constant(Constant::Int("0".to_string())),
                                ));
                                let found = self.new_local(Ty::Bool);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(found),
                                    Rvalue::BinaryOp(pace_ast::BinaryOp::GtEq, idx_local, zero),
                                ));
                                let then_bb = self.new_block();
                                let else_bb = self.new_block();
                                let merge_bb = self.new_block();
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Branch {
                                        cond: found,
                                        then_block: then_bb,
                                        else_block: else_bb,
                                    });
                                let res = self.new_local(Ty::Bool);
                                self.current_block = then_bb;
                                let removed = self.new_local(*elem_ty.clone());
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(removed),
                                    Rvalue::BuiltinCall("pace_list_remove_at".to_string(), vec![obj_local, idx_local]),
                                ));
                                self.release_and_zero_if_rc(removed);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(res),
                                    Rvalue::Constant(Constant::Bool(true)),
                                ));
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Goto(merge_bb));
                                self.current_block = else_bb;
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(res),
                                    Rvalue::Constant(Constant::Bool(false)),
                                ));
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Goto(merge_bb));
                                self.current_block = merge_bb;
                                return res;
                            }
                            "toSet" => {
                                let elem_t = *elem_ty.clone();
                                let res_set = self.new_local(Ty::Set(elem_ty.clone()));
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(res_set),
                                    Rvalue::SetNew(elem_t.clone()),
                                ));
                                let add_fn = match &elem_t {
                                    Ty::String => "pace_set_add_str",
                                    Ty::Float => "pace_set_add_float",
                                    _ => "pace_set_add_int",
                                };
                                let len_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(len_local),
                                    Rvalue::BuiltinCall("pace_list_len".to_string(), vec![obj_local]),
                                ));
                                let idx_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(idx_local),
                                    Rvalue::Constant(Constant::Int("0".to_string())),
                                ));
                                let one_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(one_local),
                                    Rvalue::Constant(Constant::Int("1".to_string())),
                                ));
                                let cond_bb = self.new_block();
                                let body_bb = self.new_block();
                                let done_bb = self.new_block();
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Goto(cond_bb));
                                self.current_block = cond_bb;
                                let cond = self.new_local(Ty::Bool);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(cond),
                                    Rvalue::BinaryOp(pace_ast::BinaryOp::Lt, idx_local, len_local),
                                ));
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Branch {
                                        cond,
                                        then_block: body_bb,
                                        else_block: done_bb,
                                    });
                                self.current_block = body_bb;
                                let elem_local = self.new_local(elem_t);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(elem_local),
                                    Rvalue::ListGet(obj_local, idx_local),
                                ));
                                self.retain_if_rc(elem_local);
                                let dummy = self.new_local(Ty::Bool);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(dummy),
                                    Rvalue::BuiltinCall(add_fn.to_string(), vec![res_set, elem_local]),
                                ));
                                self.release_and_zero_if_rc(elem_local);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(idx_local),
                                    Rvalue::BinaryOp(pace_ast::BinaryOp::Add, idx_local, one_local),
                                ));
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Goto(cond_bb));
                                self.current_block = done_bb;
                                return res_set;
                            }
                            "removeWhere" => {
                                let elem_t = *elem_ty.clone();
                                let fn_local = self.build_expr(&args[0].expr);
                                let len_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(len_local),
                                    Rvalue::BuiltinCall("pace_list_len".to_string(), vec![obj_local]),
                                ));
                                let one_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(one_local),
                                    Rvalue::Constant(Constant::Int("1".to_string())),
                                ));
                                let zero_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(zero_local),
                                    Rvalue::Constant(Constant::Int("0".to_string())),
                                ));
                                let idx_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(idx_local),
                                    Rvalue::BinaryOp(pace_ast::BinaryOp::Sub, len_local, one_local),
                                ));
                                let cond_bb = self.new_block();
                                let body_bb = self.new_block();
                                let rm_bb = self.new_block();
                                let step_bb = self.new_block();
                                let done_bb = self.new_block();
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Goto(cond_bb));
                                self.current_block = cond_bb;
                                let cond = self.new_local(Ty::Bool);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(cond),
                                    Rvalue::BinaryOp(pace_ast::BinaryOp::GtEq, idx_local, zero_local),
                                ));
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Branch {
                                        cond,
                                        then_block: body_bb,
                                        else_block: done_bb,
                                    });
                                self.current_block = body_bb;
                                let elem_local = self.new_local(elem_t.clone());
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(elem_local),
                                    Rvalue::ListGet(obj_local, idx_local),
                                ));
                                self.retain_if_rc(elem_local);
                                let pred = self.new_local(Ty::Bool);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(pred),
                                    Rvalue::Call(fn_local, vec![elem_local]),
                                ));
                                self.release_and_zero_if_rc(elem_local);
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Branch {
                                        cond: pred,
                                        then_block: rm_bb,
                                        else_block: step_bb,
                                    });
                                self.current_block = rm_bb;
                                let removed = self.new_local(elem_t);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(removed),
                                    Rvalue::BuiltinCall("pace_list_remove_at".to_string(), vec![obj_local, idx_local]),
                                ));
                                self.release_and_zero_if_rc(removed);
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Goto(step_bb));
                                self.current_block = step_bb;
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(idx_local),
                                    Rvalue::BinaryOp(pace_ast::BinaryOp::Sub, idx_local, one_local),
                                ));
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Goto(cond_bb));
                                self.current_block = done_bb;
                                return self.new_local(Ty::Void);
                            }
                            "sortBy" => {
                                let elem_t = *elem_ty.clone();
                                let fn_local = self.build_expr(&args[0].expr);
                                let len_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(len_local),
                                    Rvalue::BuiltinCall("pace_list_len".to_string(), vec![obj_local]),
                                ));
                                let zero = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(zero),
                                    Rvalue::Constant(Constant::Int("0".to_string())),
                                ));
                                let one = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(one),
                                    Rvalue::Constant(Constant::Int("1".to_string())),
                                ));
                                let i_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(i_local),
                                    Rvalue::Constant(Constant::Int("1".to_string())),
                                ));
                                let outer_cond_bb = self.new_block();
                                let outer_body_bb = self.new_block();
                                let inner_cond_bb = self.new_block();
                                let inner_body_bb = self.new_block();
                                let swap_bb = self.new_block();
                                let outer_step_bb = self.new_block();
                                let done_bb = self.new_block();
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Goto(outer_cond_bb));
                                self.current_block = outer_cond_bb;
                                let ocond = self.new_local(Ty::Bool);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(ocond),
                                    Rvalue::BinaryOp(pace_ast::BinaryOp::Lt, i_local, len_local),
                                ));
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Branch {
                                        cond: ocond,
                                        then_block: outer_body_bb,
                                        else_block: done_bb,
                                    });
                                self.current_block = outer_body_bb;
                                let j_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(j_local),
                                    Rvalue::Use(i_local),
                                ));
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Goto(inner_cond_bb));
                                self.current_block = inner_cond_bb;
                                let j_gt_0 = self.new_local(Ty::Bool);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(j_gt_0),
                                    Rvalue::BinaryOp(pace_ast::BinaryOp::Gt, j_local, zero),
                                ));
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Branch {
                                        cond: j_gt_0,
                                        then_block: inner_body_bb,
                                        else_block: outer_step_bb,
                                    });
                                self.current_block = inner_body_bb;
                                let j_prev = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(j_prev),
                                    Rvalue::BinaryOp(pace_ast::BinaryOp::Sub, j_local, one),
                                ));
                                let a_local = self.new_local(elem_t.clone());
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(a_local),
                                    Rvalue::ListGet(obj_local, j_prev),
                                ));
                                self.retain_if_rc(a_local);
                                let b_local = self.new_local(elem_t);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(b_local),
                                    Rvalue::ListGet(obj_local, j_local),
                                ));
                                self.retain_if_rc(b_local);
                                let cmp_res = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(cmp_res),
                                    Rvalue::Call(fn_local, vec![a_local, b_local]),
                                ));
                                let should_swap = self.new_local(Ty::Bool);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(should_swap),
                                    Rvalue::BinaryOp(pace_ast::BinaryOp::Gt, cmp_res, zero),
                                ));
                                let no_swap_bb = self.new_block();
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Branch {
                                        cond: should_swap,
                                        then_block: swap_bb,
                                        else_block: no_swap_bb,
                                    });
                                self.current_block = swap_bb;
                                let d1 = self.new_local(Ty::Void);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(d1),
                                    Rvalue::ListSet(obj_local, j_prev, b_local),
                                ));
                                let d2 = self.new_local(Ty::Void);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(d2),
                                    Rvalue::ListSet(obj_local, j_local, a_local),
                                ));
                                self.release_and_zero_if_rc(a_local);
                                self.release_and_zero_if_rc(b_local);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(j_local),
                                    Rvalue::Use(j_prev),
                                ));
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Goto(inner_cond_bb));
                                self.current_block = no_swap_bb;
                                self.release_and_zero_if_rc(a_local);
                                self.release_and_zero_if_rc(b_local);
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Goto(outer_step_bb));
                                self.current_block = outer_step_bb;
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(i_local),
                                    Rvalue::BinaryOp(pace_ast::BinaryOp::Add, i_local, one),
                                ));
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Goto(outer_cond_bb));
                                self.current_block = done_bb;
                                return self.new_local(Ty::Void);
                            }
                            "join" => {
                                let sep_local = self.build_expr(&args[0].expr);
                                let temp = self.new_local(Ty::String);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall("pace_list_join".to_string(), vec![obj_local, sep_local]),
                                ));
                                return temp;
                            }
                            "enumerate" if args.is_empty() => {
                                let len_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(len_local),
                                    Rvalue::BuiltinCall("pace_list_len".to_string(), vec![obj_local]),
                                ));
                                let pair_list_ty = Ty::List(Box::new(Ty::Any));
                                let res_local = self.new_local(Ty::List(Box::new(pair_list_ty.clone())));
                                let res_cap = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(res_cap),
                                    Rvalue::Use(len_local),
                                ));
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(res_local),
                                    Rvalue::ListNew(pair_list_ty, res_cap),
                                ));
                                let idx_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(idx_local),
                                    Rvalue::Constant(Constant::Int("0".to_string())),
                                ));
                                let one_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(one_local),
                                    Rvalue::Constant(Constant::Int("1".to_string())),
                                ));
                                let cond_bb = self.new_block();
                                let body_bb = self.new_block();
                                let done_bb = self.new_block();
                                self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Goto(cond_bb));
                                self.current_block = cond_bb;
                                let cond = self.new_local(Ty::Bool);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(cond),
                                    Rvalue::BinaryOp(pace_ast::BinaryOp::Lt, idx_local, len_local),
                                ));
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Branch {
                                        cond,
                                        then_block: body_bb,
                                        else_block: done_bb,
                                    });
                                self.current_block = body_bb;
                                let elem_val = self.new_local((**elem_ty).clone());
                                self.push_stmt(Statement::Assign(Lvalue::Local(elem_val), Rvalue::ListGet(obj_local, idx_local)));
                                let idx_any = self.coerce_to_ty(idx_local, &Ty::Any);
                                let val_any = self.coerce_to_ty(elem_val, &Ty::Any);
                                let pair = self.new_local(Ty::List(Box::new(Ty::Any)));
                                let pcap = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(Lvalue::Local(pcap), Rvalue::Constant(Constant::Int("2".to_string()))));
                                self.push_stmt(Statement::Assign(Lvalue::Local(pair), Rvalue::ListNew(Ty::Any, pcap)));
                                let d1 = self.new_local(Ty::Void);
                                self.push_stmt(Statement::Assign(Lvalue::Local(d1), Rvalue::BuiltinCall("pace_list_push".to_string(), vec![pair, idx_any])));
                                let d2 = self.new_local(Ty::Void);
                                self.push_stmt(Statement::Assign(Lvalue::Local(d2), Rvalue::BuiltinCall("pace_list_push".to_string(), vec![pair, val_any])));
                                let d3 = self.new_local(Ty::Void);
                                self.push_stmt(Statement::Assign(Lvalue::Local(d3), Rvalue::BuiltinCall("pace_list_push".to_string(), vec![res_local, pair])));
                                self.release_and_zero_if_rc(pair);
                                self.release_and_zero_if_rc(val_any);
                                self.release_and_zero_if_rc(idx_any);
                                let next_idx = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(next_idx),
                                    Rvalue::BinaryOp(pace_ast::BinaryOp::Add, idx_local, one_local),
                                ));
                                self.push_stmt(Statement::Assign(Lvalue::Local(idx_local), Rvalue::Use(next_idx)));
                                self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Goto(cond_bb));
                                self.current_block = done_bb;
                                return res_local;
                            }
                            "forEach" | "enumerate" | "map" | "flatMap" | "filter" | "find" | "any" | "every" | "reduce" => {
                                let elem_t = *elem_ty.clone();
                                let (init_local, fn_local) = if member == "reduce" {
                                    (Some(self.build_expr(&args[0].expr)), self.build_expr(&args[1].expr))
                                } else {
                                    (None, self.build_expr(&args[0].expr))
                                };
                                let fn_ret_ty = match &self.locals[fn_local.0 as usize] {
                                    Ty::Closure(_, r) | Ty::Function(_, r) => *r.clone(),
                                    _ => Ty::Int,
                                };

                                let len_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(len_local),
                                    Rvalue::BuiltinCall("pace_list_len".to_string(), vec![obj_local]),
                                ));
                                let idx_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(idx_local),
                                    Rvalue::Constant(Constant::Int("0".to_string())),
                                ));
                                let one_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(one_local),
                                    Rvalue::Constant(Constant::Int("1".to_string())),
                                ));

                                // Initialize accumulator / result
                                let res_local = match member.as_str() {
                                    "forEach" | "enumerate" => self.new_local(Ty::Void),
                                    "flatMap" => {
                                        let inner_elem = match &fn_ret_ty {
                                            Ty::List(inner) => *inner.clone(),
                                            _ => Ty::Int,
                                        };
                                        let l = self.new_local(Ty::List(Box::new(inner_elem.clone())));
                                        let cap = self.new_local(Ty::Int);
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(cap),
                                            Rvalue::Constant(Constant::Int("4".to_string())),
                                        ));
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(l),
                                            Rvalue::ListNew(inner_elem, cap),
                                        ));
                                        l
                                    }
                                    "map" => {
                                        let l = self.new_local(Ty::List(Box::new(fn_ret_ty.clone())));
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(l),
                                            Rvalue::ListNew(fn_ret_ty.clone(), len_local),
                                        ));
                                        l
                                    }
                                    "filter" => {
                                        let l = self.new_local(Ty::List(Box::new(elem_t.clone())));
                                        let cap = self.new_local(Ty::Int);
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(cap),
                                            Rvalue::Constant(Constant::Int("4".to_string())),
                                        ));
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(l),
                                            Rvalue::ListNew(elem_t.clone(), cap),
                                        ));
                                        l
                                    }
                                    "find" => {
                                        let null_local = self.new_local(Ty::Optional(Box::new(Ty::Void)));
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(null_local),
                                            Rvalue::Constant(Constant::Int("0".to_string())),
                                        ));
                                        let l = self.new_local(Ty::Optional(Box::new(elem_t.clone())));
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(l),
                                            Rvalue::Use(null_local),
                                        ));
                                        l
                                    }
                                    "any" => {
                                        let l = self.new_local(Ty::Bool);
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(l),
                                            Rvalue::Constant(Constant::Bool(false)),
                                        ));
                                        l
                                    }
                                    "every" => {
                                        let l = self.new_local(Ty::Bool);
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(l),
                                            Rvalue::Constant(Constant::Bool(true)),
                                        ));
                                        l
                                    }
                                    "reduce" => {
                                        let init_l = init_local.unwrap();
                                        let init_ty = self.locals[init_l.0 as usize].clone();
                                        let l = self.new_local(init_ty);
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(l),
                                            Rvalue::Use(init_l),
                                        ));
                                        self.retain_if_rc(l);
                                        l
                                    }
                                    _ => unreachable!(),
                                };

                                let cond_bb = self.new_block();
                                let body_bb = self.new_block();
                                let step_bb = self.new_block();
                                let done_bb = self.new_block();

                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Goto(cond_bb));

                                self.current_block = cond_bb;
                                let loop_cond = self.new_local(Ty::Bool);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(loop_cond),
                                    Rvalue::BinaryOp(pace_ast::BinaryOp::Lt, idx_local, len_local),
                                ));
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Branch {
                                        cond: loop_cond,
                                        then_block: body_bb,
                                        else_block: done_bb,
                                    });

                                self.current_block = body_bb;
                                let elem_local = self.new_local(elem_t.clone());
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(elem_local),
                                    Rvalue::ListGet(obj_local, idx_local),
                                ));
                                self.retain_if_rc(elem_local);
                                let call_args = if member == "reduce" {
                                    vec![res_local, elem_local]
                                } else if member == "enumerate" {
                                    vec![idx_local, elem_local]
                                } else {
                                    vec![elem_local]
                                };
                                let call_res = self.new_local(fn_ret_ty.clone());
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(call_res),
                                    Rvalue::Call(fn_local, call_args),
                                ));

                                match member.as_str() {
                                    "forEach" | "enumerate" => {
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Goto(step_bb));
                                    }
                                    "flatMap" => {
                                        let inner_elem = match &fn_ret_ty {
                                            Ty::List(inner) => *inner.clone(),
                                            _ => Ty::Int,
                                        };
                                        let sub_len = self.new_local(Ty::Int);
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(sub_len),
                                            Rvalue::BuiltinCall("pace_list_len".to_string(), vec![call_res]),
                                        ));
                                        let sub_idx = self.new_local(Ty::Int);
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(sub_idx),
                                            Rvalue::Constant(Constant::Int("0".to_string())),
                                        ));
                                        let sub_cond_bb = self.new_block();
                                        let sub_body_bb = self.new_block();
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Goto(sub_cond_bb));
                                        self.current_block = sub_cond_bb;
                                        let scond = self.new_local(Ty::Bool);
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(scond),
                                            Rvalue::BinaryOp(pace_ast::BinaryOp::Lt, sub_idx, sub_len),
                                        ));
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Branch {
                                                cond: scond,
                                                then_block: sub_body_bb,
                                                else_block: step_bb,
                                            });
                                        self.current_block = sub_body_bb;
                                        let sub_elem = self.new_local(inner_elem);
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(sub_elem),
                                            Rvalue::ListGet(call_res, sub_idx),
                                        ));
                                        self.retain_if_rc(sub_elem);
                                        let dummy = self.new_local(Ty::Void);
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(dummy),
                                            Rvalue::BuiltinCall("pace_list_push".to_string(), vec![res_local, sub_elem]),
                                        ));
                                        self.release_and_zero_if_rc(sub_elem);
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(sub_idx),
                                            Rvalue::BinaryOp(pace_ast::BinaryOp::Add, sub_idx, one_local),
                                        ));
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Goto(sub_cond_bb));
                                    }
                                    "map" => {
                                        let dummy = self.new_local(Ty::Void);
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(dummy),
                                            Rvalue::BuiltinCall("pace_list_push".to_string(), vec![res_local, call_res]),
                                        ));
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Goto(step_bb));
                                    }
                                    "filter" => {
                                        let push_bb = self.new_block();
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Branch {
                                                cond: call_res,
                                                then_block: push_bb,
                                                else_block: step_bb,
                                            });
                                        self.current_block = push_bb;
                                        let dummy = self.new_local(Ty::Void);
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(dummy),
                                            Rvalue::BuiltinCall("pace_list_push".to_string(), vec![res_local, elem_local]),
                                        ));
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Goto(step_bb));
                                    }
                                    "find" => {
                                        let hit_bb = self.new_block();
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Branch {
                                                cond: call_res,
                                                then_block: hit_bb,
                                                else_block: step_bb,
                                            });
                                        self.current_block = hit_bb;
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(res_local),
                                            Rvalue::Use(elem_local),
                                        ));
                                        self.retain_if_rc(res_local);
                                        self.release_and_zero_if_rc(elem_local);
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Goto(done_bb));
                                    }
                                    "any" => {
                                        let hit_bb = self.new_block();
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Branch {
                                                cond: call_res,
                                                then_block: hit_bb,
                                                else_block: step_bb,
                                            });
                                        self.current_block = hit_bb;
                                        self.release_and_zero_if_rc(elem_local);
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(res_local),
                                            Rvalue::Constant(Constant::Bool(true)),
                                        ));
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Goto(done_bb));
                                    }
                                    "every" => {
                                        let miss_bb = self.new_block();
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Branch {
                                                cond: call_res,
                                                then_block: step_bb,
                                                else_block: miss_bb,
                                            });
                                        self.current_block = miss_bb;
                                        self.release_and_zero_if_rc(elem_local);
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(res_local),
                                            Rvalue::Constant(Constant::Bool(false)),
                                        ));
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Goto(done_bb));
                                    }
                                    "reduce" => {
                                        self.release_and_zero_if_rc(res_local);
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(res_local),
                                            Rvalue::Use(call_res),
                                        ));
                                        self.retain_if_rc(res_local);
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Goto(step_bb));
                                    }
                                    _ => unreachable!(),
                                }

                                self.current_block = step_bb;
                                self.release_and_zero_if_rc(call_res);
                                self.release_and_zero_if_rc(elem_local);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(idx_local),
                                    Rvalue::BinaryOp(pace_ast::BinaryOp::Add, idx_local, one_local),
                                ));
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Goto(cond_bb));

                                self.current_block = done_bb;
                                return res_local;
                            }
                            "pop" => {
                                let temp = self.new_local(Self::wrap_optional(elem_ty));
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall("pace_list_pop".to_string(), vec![obj_local]),
                                ));
                                return temp;
                            }
                            "clear" => {
                                let temp = self.new_local(Ty::Void);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall("pace_list_clear".to_string(), vec![obj_local]),
                                ));
                                return temp;
                            }
                            "get" => {
                                let idx_local = self.build_expr(&args[0].expr);
                                let zero = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(zero),
                                    Rvalue::Constant(Constant::Int("0".to_string())),
                                ));
                                let non_neg = self.new_local(Ty::Bool);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(non_neg),
                                    Rvalue::BinaryOp(pace_ast::BinaryOp::GtEq, idx_local, zero),
                                ));
                                let res = self.new_local(Self::wrap_optional(elem_ty));
                                let upper_bb = self.new_block();
                                let then_bb = self.new_block();
                                let else_bb = self.new_block();
                                let merge_bb = self.new_block();
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Branch {
                                        cond: non_neg,
                                        then_block: upper_bb,
                                        else_block: else_bb,
                                    });
                                self.current_block = upper_bb;
                                let len_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(len_local),
                                    Rvalue::BuiltinCall("pace_list_len".to_string(), vec![obj_local]),
                                ));
                                let in_upper = self.new_local(Ty::Bool);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(in_upper),
                                    Rvalue::BinaryOp(pace_ast::BinaryOp::Lt, idx_local, len_local),
                                ));
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Branch {
                                        cond: in_upper,
                                        then_block: then_bb,
                                        else_block: else_bb,
                                    });
                                self.current_block = then_bb;
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(res),
                                    Rvalue::ListGet(obj_local, idx_local),
                                ));
                                self.retain_if_rc(res);
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Goto(merge_bb));
                                self.current_block = else_bb;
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
                            "set" => {
                                let idx_local = self.build_expr(&args[0].expr);
                                let prev = self.current_expected_ty.take();
                                self.current_expected_ty = Some(*elem_ty.clone());
                                let val_local = self.build_expr(&args[1].expr);
                                self.current_expected_ty = prev;
                                let val_local = self.coerce_to_ty(val_local, elem_ty);
                                let temp = self.new_local(Ty::Void);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::ListSet(obj_local, idx_local, val_local),
                                ));
                                return temp;
                            }
                            _ => {}
                        }
                    } else if let Ty::Map(k_ty, v_ty) = &obj_ty {
                        match member.as_str() {
                            "__iter" | "keys" => {
                                let temp = self.new_local(Ty::List(k_ty.clone()));
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall("pace_map_keys".to_string(), vec![obj_local]),
                                ));
                                return temp;
                            }
                            "len" => {
                                let temp = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall("pace_map_len".to_string(), vec![obj_local]),
                                ));
                                return temp;
                            }
                            "has" | "containsKey" => {
                                let prev = self.current_expected_ty.take();
                                self.current_expected_ty = Some(*k_ty.clone());
                                let key_local = self.build_expr(&args[0].expr);
                                self.current_expected_ty = prev;
                                let key_suffix = match k_ty.as_ref() {
                                    Ty::String => "str",
                                    Ty::Float => "float",
                                    _ => "int",
                                };
                                let fn_name = format!("pace_map_has_{}", key_suffix);
                                let temp = self.new_local(Ty::Bool);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall(fn_name, vec![obj_local, key_local]),
                                ));
                                return temp;
                            }
                            "getOrDefault" => {
                                let prev = self.current_expected_ty.take();
                                self.current_expected_ty = Some(*k_ty.clone());
                                let key_local = self.build_expr(&args[0].expr);
                                self.current_expected_ty = Some(*v_ty.clone());
                                let def_local = self.build_expr(&args[1].expr);
                                self.current_expected_ty = prev;

                                let key_suffix = match k_ty.as_ref() {
                                    Ty::String => "str",
                                    Ty::Float => "float",
                                    _ => "int",
                                };
                                let has_fn = format!("pace_map_has_{}", key_suffix);
                                let has_local = self.new_local(Ty::Bool);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(has_local),
                                    Rvalue::BuiltinCall(has_fn, vec![obj_local, key_local]),
                                ));
                                let res_local = self.new_local(*v_ty.clone());
                                let then_bb = self.new_block();
                                let else_bb = self.new_block();
                                let merge_bb = self.new_block();
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Branch {
                                        cond: has_local,
                                        then_block: then_bb,
                                        else_block: else_bb,
                                    });
                                self.current_block = then_bb;
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(res_local),
                                    Rvalue::MapGet(obj_local, key_local),
                                ));
                                self.retain_if_rc(res_local);
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Goto(merge_bb));
                                self.current_block = else_bb;
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(res_local),
                                    Rvalue::Use(def_local),
                                ));
                                self.retain_if_rc(res_local);
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Goto(merge_bb));
                                self.current_block = merge_bb;
                                return res_local;
                            }
                            "getOrPut" => {
                                let prev = self.current_expected_ty.take();
                                self.current_expected_ty = Some(*k_ty.clone());
                                let key_local = self.build_expr(&args[0].expr);
                                self.current_expected_ty = prev;
                                let fn_local = self.build_expr(&args[1].expr);

                                let key_suffix = match k_ty.as_ref() {
                                    Ty::String => "str",
                                    Ty::Float => "float",
                                    _ => "int",
                                };
                                let has_fn = format!("pace_map_has_{}", key_suffix);
                                let has_local = self.new_local(Ty::Bool);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(has_local),
                                    Rvalue::BuiltinCall(has_fn, vec![obj_local, key_local]),
                                ));
                                let res_local = self.new_local(*v_ty.clone());
                                let then_bb = self.new_block();
                                let else_bb = self.new_block();
                                let merge_bb = self.new_block();
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Branch {
                                        cond: has_local,
                                        then_block: then_bb,
                                        else_block: else_bb,
                                    });
                                self.current_block = then_bb;
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(res_local),
                                    Rvalue::MapGet(obj_local, key_local),
                                ));
                                self.retain_if_rc(res_local);
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Goto(merge_bb));
                                self.current_block = else_bb;
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(res_local),
                                    Rvalue::Call(fn_local, vec![]),
                                ));
                                let dummy = self.new_local(Ty::Void);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(dummy),
                                    Rvalue::MapSet(obj_local, key_local, res_local),
                                ));
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Goto(merge_bb));
                                self.current_block = merge_bb;
                                return res_local;
                            }
                            "values" => {
                                let temp = self.new_local(Ty::List(v_ty.clone()));
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall("pace_map_values".to_string(), vec![obj_local]),
                                ));
                                return temp;
                            }
                            "clone" => {
                                let temp = self.new_local(Ty::Map(k_ty.clone(), v_ty.clone()));
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall("pace_map_clone".to_string(), vec![obj_local]),
                                ));
                                return temp;
                            }
                            "merge" => {
                                let other_local = self.build_expr(&args[0].expr);
                                let temp = self.new_local(Ty::Map(k_ty.clone(), v_ty.clone()));
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall(
                                        "pace_map_merge".to_string(),
                                        vec![obj_local, other_local],
                                    ),
                                ));
                                return temp;
                            }
                            "entries" => {
                                let pair_list_ty = Ty::List(Box::new(Ty::Any));
                                let res_local = self.new_local(Ty::List(Box::new(pair_list_ty.clone())));
                                let res_cap = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(res_cap),
                                    Rvalue::Constant(Constant::Int("4".to_string())),
                                ));
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(res_local),
                                    Rvalue::ListNew(pair_list_ty, res_cap),
                                ));
                                let cap_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(cap_local),
                                    Rvalue::BuiltinCall("pace_map_capacity".to_string(), vec![obj_local]),
                                ));
                                let idx_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(idx_local),
                                    Rvalue::Constant(Constant::Int("0".to_string())),
                                ));
                                let one_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(one_local),
                                    Rvalue::Constant(Constant::Int("1".to_string())),
                                ));
                                let cond_bb = self.new_block();
                                let check_occ_bb = self.new_block();
                                let body_bb = self.new_block();
                                let step_bb = self.new_block();
                                let done_bb = self.new_block();
                                self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Goto(cond_bb));
                                self.current_block = cond_bb;
                                let cond = self.new_local(Ty::Bool);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(cond),
                                    Rvalue::BinaryOp(pace_ast::BinaryOp::Lt, idx_local, cap_local),
                                ));
                                self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Branch {
                                    cond,
                                    then_block: check_occ_bb,
                                    else_block: done_bb,
                                });
                                self.current_block = check_occ_bb;
                                let occ = self.new_local(Ty::Bool);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(occ),
                                    Rvalue::BuiltinCall("pace_map_bucket_occupied".to_string(), vec![obj_local, idx_local]),
                                ));
                                self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Branch {
                                    cond: occ,
                                    then_block: body_bb,
                                    else_block: step_bb,
                                });
                                self.current_block = body_bb;
                                let kl = self.new_local((**k_ty).clone());
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(kl),
                                    Rvalue::BuiltinCall("pace_map_bucket_key".to_string(), vec![obj_local, idx_local]),
                                ));
                                let vl = self.new_local((**v_ty).clone());
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(vl),
                                    Rvalue::BuiltinCall("pace_map_bucket_val".to_string(), vec![obj_local, idx_local]),
                                ));
                                let ka = self.coerce_to_ty(kl, &Ty::Any);
                                let va = self.coerce_to_ty(vl, &Ty::Any);
                                let pair = self.new_local(Ty::List(Box::new(Ty::Any)));
                                let pcap = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(Lvalue::Local(pcap), Rvalue::Constant(Constant::Int("2".to_string()))));
                                self.push_stmt(Statement::Assign(Lvalue::Local(pair), Rvalue::ListNew(Ty::Any, pcap)));
                                let d1 = self.new_local(Ty::Void);
                                self.push_stmt(Statement::Assign(Lvalue::Local(d1), Rvalue::BuiltinCall("pace_list_push".to_string(), vec![pair, ka])));
                                let d2 = self.new_local(Ty::Void);
                                self.push_stmt(Statement::Assign(Lvalue::Local(d2), Rvalue::BuiltinCall("pace_list_push".to_string(), vec![pair, va])));
                                let d3 = self.new_local(Ty::Void);
                                self.push_stmt(Statement::Assign(Lvalue::Local(d3), Rvalue::BuiltinCall("pace_list_push".to_string(), vec![res_local, pair])));
                                self.release_and_zero_if_rc(pair);
                                self.release_and_zero_if_rc(va);
                                self.release_and_zero_if_rc(ka);
                                self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Goto(step_bb));
                                self.current_block = step_bb;
                                let next_idx = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(next_idx),
                                    Rvalue::BinaryOp(pace_ast::BinaryOp::Add, idx_local, one_local),
                                ));
                                self.push_stmt(Statement::Assign(Lvalue::Local(idx_local), Rvalue::Use(next_idx)));
                                self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Goto(cond_bb));
                                self.current_block = done_bb;
                                return res_local;
                            }
                            "forEach" | "filter" | "mapValues" | "mapKeys" | "any" | "every" => {
                                let fn_local = self.build_expr(&args[0].expr);
                                let fn_ret_ty = match &self.locals[fn_local.0 as usize] {
                                    Ty::Closure(_, r) | Ty::Function(_, r) => *r.clone(),
                                    _ => Ty::Void,
                                };
                                let res_local = match member.as_str() {
                                    "forEach" => self.new_local(Ty::Void),
                                    "filter" => {
                                        let l = self.new_local(Ty::Map(k_ty.clone(), v_ty.clone()));
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(l),
                                            Rvalue::MapNew(*k_ty.clone(), *v_ty.clone()),
                                        ));
                                        l
                                    }
                                    "mapValues" => {
                                        let l = self.new_local(Ty::Map(
                                            k_ty.clone(),
                                            Box::new(fn_ret_ty.clone()),
                                        ));
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(l),
                                            Rvalue::MapNew(*k_ty.clone(), fn_ret_ty.clone()),
                                        ));
                                        l
                                    }
                                    "mapKeys" => {
                                        let l = self.new_local(Ty::Map(
                                            Box::new(fn_ret_ty.clone()),
                                            v_ty.clone(),
                                        ));
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(l),
                                            Rvalue::MapNew(fn_ret_ty.clone(), *v_ty.clone()),
                                        ));
                                        l
                                    }
                                    "any" => {
                                        let l = self.new_local(Ty::Bool);
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(l),
                                            Rvalue::Constant(Constant::Bool(false)),
                                        ));
                                        l
                                    }
                                    "every" => {
                                        let l = self.new_local(Ty::Bool);
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(l),
                                            Rvalue::Constant(Constant::Bool(true)),
                                        ));
                                        l
                                    }
                                    _ => unreachable!(),
                                };
                                let cap_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(cap_local),
                                    Rvalue::BuiltinCall(
                                        "pace_map_capacity".to_string(),
                                        vec![obj_local],
                                    ),
                                ));
                                let idx_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(idx_local),
                                    Rvalue::Constant(Constant::Int("0".to_string())),
                                ));
                                let one_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(one_local),
                                    Rvalue::Constant(Constant::Int("1".to_string())),
                                ));
                                let cond_bb = self.new_block();
                                let check_bb = self.new_block();
                                let body_bb = self.new_block();
                                let step_bb = self.new_block();
                                let done_bb = self.new_block();
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Goto(cond_bb));
                                self.current_block = cond_bb;
                                let cond = self.new_local(Ty::Bool);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(cond),
                                    Rvalue::BinaryOp(pace_ast::BinaryOp::Lt, idx_local, cap_local),
                                ));
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Branch {
                                        cond,
                                        then_block: check_bb,
                                        else_block: done_bb,
                                    });
                                self.current_block = check_bb;
                                let occ = self.new_local(Ty::Bool);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(occ),
                                    Rvalue::BuiltinCall(
                                        "pace_map_bucket_occupied".to_string(),
                                        vec![obj_local, idx_local],
                                    ),
                                ));
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Branch {
                                        cond: occ,
                                        then_block: body_bb,
                                        else_block: step_bb,
                                    });
                                self.current_block = body_bb;
                                let k_local = self.new_local(*k_ty.clone());
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(k_local),
                                    Rvalue::BuiltinCall(
                                        "pace_map_bucket_key".to_string(),
                                        vec![obj_local, idx_local],
                                    ),
                                ));
                                self.retain_if_rc(k_local);
                                let v_local = self.new_local(*v_ty.clone());
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(v_local),
                                    Rvalue::BuiltinCall(
                                        "pace_map_bucket_val".to_string(),
                                        vec![obj_local, idx_local],
                                    ),
                                ));
                                self.retain_if_rc(v_local);
                                let call_res = self.new_local(fn_ret_ty);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(call_res),
                                    Rvalue::Call(fn_local, vec![k_local, v_local]),
                                ));
                                match member.as_str() {
                                    "forEach" => {
                                        self.release_and_zero_if_rc(v_local);
                                        self.release_and_zero_if_rc(k_local);
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Goto(step_bb));
                                    }
                                    "filter" => {
                                        let put_bb = self.new_block();
                                        let skip_bb = self.new_block();
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Branch {
                                                cond: call_res,
                                                then_block: put_bb,
                                                else_block: skip_bb,
                                            });
                                        self.current_block = put_bb;
                                        let dummy = self.new_local(Ty::Void);
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(dummy),
                                            Rvalue::MapSet(res_local, k_local, v_local),
                                        ));
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Goto(skip_bb));
                                        self.current_block = skip_bb;
                                        self.release_and_zero_if_rc(v_local);
                                        self.release_and_zero_if_rc(k_local);
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Goto(step_bb));
                                    }
                                    "mapValues" => {
                                        let dummy = self.new_local(Ty::Void);
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(dummy),
                                            Rvalue::MapSet(res_local, k_local, call_res),
                                        ));
                                        self.release_and_zero_if_rc(call_res);
                                        self.release_and_zero_if_rc(v_local);
                                        self.release_and_zero_if_rc(k_local);
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Goto(step_bb));
                                    }
                                    "mapKeys" => {
                                        let dummy = self.new_local(Ty::Void);
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(dummy),
                                            Rvalue::MapSet(res_local, call_res, v_local),
                                        ));
                                        self.release_and_zero_if_rc(call_res);
                                        self.release_and_zero_if_rc(v_local);
                                        self.release_and_zero_if_rc(k_local);
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Goto(step_bb));
                                    }
                                    "any" => {
                                        self.release_and_zero_if_rc(v_local);
                                        self.release_and_zero_if_rc(k_local);
                                        let hit_bb = self.new_block();
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Branch {
                                                cond: call_res,
                                                then_block: hit_bb,
                                                else_block: step_bb,
                                            });
                                        self.current_block = hit_bb;
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(res_local),
                                            Rvalue::Constant(Constant::Bool(true)),
                                        ));
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Goto(done_bb));
                                    }
                                    "every" => {
                                        self.release_and_zero_if_rc(v_local);
                                        self.release_and_zero_if_rc(k_local);
                                        let miss_bb = self.new_block();
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Branch {
                                                cond: call_res,
                                                then_block: step_bb,
                                                else_block: miss_bb,
                                            });
                                        self.current_block = miss_bb;
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(res_local),
                                            Rvalue::Constant(Constant::Bool(false)),
                                        ));
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Goto(done_bb));
                                    }
                                    _ => unreachable!(),
                                }
                                self.current_block = step_bb;
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(idx_local),
                                    Rvalue::BinaryOp(pace_ast::BinaryOp::Add, idx_local, one_local),
                                ));
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Goto(cond_bb));
                                self.current_block = done_bb;
                                return res_local;
                            }
                            "remove" => {
                                let prev = self.current_expected_ty.take();
                                self.current_expected_ty = Some(*k_ty.clone());
                                let key_local = self.build_expr(&args[0].expr);
                                self.current_expected_ty = prev;
                                let key_suffix = match k_ty.as_ref() {
                                    Ty::String => "str",
                                    Ty::Float => "float",
                                    _ => "int",
                                };
                                let fn_name = format!("pace_map_remove_{}", key_suffix);
                                let temp = self.new_local(Self::wrap_optional(v_ty));
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall(fn_name, vec![obj_local, key_local]),
                                ));
                                return temp;
                            }
                            "clear" => {
                                let temp = self.new_local(Ty::Void);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall("pace_map_clear".to_string(), vec![obj_local]),
                                ));
                                return temp;
                            }
                            "get" => {
                                let prev = self.current_expected_ty.take();
                                self.current_expected_ty = Some(*k_ty.clone());
                                let key_local = self.build_expr(&args[0].expr);
                                self.current_expected_ty = prev;
                                let temp = self.new_local(Self::wrap_optional(v_ty));
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::MapGet(obj_local, key_local),
                                ));
                                self.retain_if_rc(temp);
                                return temp;
                            }
                            "set" => {
                                let prev = self.current_expected_ty.take();
                                self.current_expected_ty = Some(*k_ty.clone());
                                let key_local = self.build_expr(&args[0].expr);
                                self.current_expected_ty = Some(*v_ty.clone());
                                let val_local = self.build_expr(&args[1].expr);
                                self.current_expected_ty = prev;
                                let val_local = self.coerce_to_ty(val_local, v_ty);
                                let temp = self.new_local(Ty::Void);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::MapSet(obj_local, key_local, val_local),
                                ));
                                return temp;
                            }
                            _ => {}
                        }
                    } else if let Ty::Set(elem_ty) = &obj_ty {
                        let is_str = matches!(**elem_ty, Ty::String);
                        match member.as_str() {
                            "len" => {
                                let temp = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall("pace_set_len".to_string(), vec![obj_local]),
                                ));
                                return temp;
                            }
                            "add" | "has" | "contains" | "remove" => {
                                let prev = self.current_expected_ty.take();
                                self.current_expected_ty = Some(*elem_ty.clone());
                                let key_local = self.build_expr(&args[0].expr);
                                self.current_expected_ty = prev;
                                let base = match member.as_str() {
                                    "add" => "pace_set_add_",
                                    "remove" => "pace_set_remove_",
                                    _ => "pace_set_has_",
                                };
                                let suffix = if is_str {
                                    "str"
                                } else if matches!(elem_ty.as_ref(), Ty::Float) {
                                    "float"
                                } else {
                                    "int"
                                };
                                let fn_name = format!("{}{}", base, suffix);
                                let temp = self.new_local(Ty::Bool);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall(fn_name, vec![obj_local, key_local]),
                                ));
                                return temp;
                            }
                            "clear" => {
                                let temp = self.new_local(Ty::Void);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall("pace_set_clear".to_string(), vec![obj_local]),
                                ));
                                return temp;
                            }
                            "toList" | "__iter" => {
                                let temp = self.new_local(Ty::List(elem_ty.clone()));
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall("pace_set_to_list".to_string(), vec![obj_local]),
                                ));
                                return temp;
                            }
                            "clone" => {
                                let temp = self.new_local(Ty::Set(elem_ty.clone()));
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall("pace_set_clone".to_string(), vec![obj_local]),
                                ));
                                return temp;
                            }
                            "addAll" => {
                                let arg_local = self.build_expr(&args[0].expr);
                                let arg_ty = self.locals[arg_local.0 as usize].clone();
                                let temp = self.new_local(Ty::Void);
                                if matches!(arg_ty, Ty::Set(_)) {
                                    self.push_stmt(Statement::Assign(
                                        Lvalue::Local(temp),
                                        Rvalue::BuiltinCall(
                                            "pace_set_add_all_set".to_string(),
                                            vec![obj_local, arg_local],
                                        ),
                                    ));
                                } else {
                                    let kind_val = match elem_ty.as_ref() {
                                        Ty::String => "1",
                                        Ty::Float => "2",
                                        _ => "0",
                                    };
                                    let kind_local = self.new_local(Ty::Int);
                                    self.push_stmt(Statement::Assign(
                                        Lvalue::Local(kind_local),
                                        Rvalue::Constant(Constant::Int(kind_val.to_string())),
                                    ));
                                    self.push_stmt(Statement::Assign(
                                        Lvalue::Local(temp),
                                        Rvalue::BuiltinCall(
                                            "pace_set_add_all_list".to_string(),
                                            vec![obj_local, arg_local, kind_local],
                                        ),
                                    ));
                                }
                                return temp;
                            }
                            "union" | "intersection" | "difference" | "symmetricDifference" => {
                                let other_local = self.build_expr(&args[0].expr);
                                let fn_name = if member == "symmetricDifference" {
                                    "pace_set_symmetric_difference".to_string()
                                } else {
                                    format!("pace_set_{}", member)
                                };
                                let temp = self.new_local(Ty::Set(elem_ty.clone()));
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall(fn_name, vec![obj_local, other_local]),
                                ));
                                return temp;
                            }
                            "isSubsetOf" | "isSupersetOf" | "isDisjointWith" => {
                                let other_local = self.build_expr(&args[0].expr);
                                let fn_name = match member.as_str() {
                                    "isSubsetOf" => "pace_set_is_subset",
                                    "isSupersetOf" => "pace_set_is_superset",
                                    _ => "pace_set_is_disjoint",
                                };
                                let temp = self.new_local(Ty::Bool);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall(fn_name.to_string(), vec![obj_local, other_local]),
                                ));
                                return temp;
                            }
                            "forEach" | "map" | "filter" | "any" | "every" => {
                                let elem_t = *elem_ty.clone();
                                let fn_local = self.build_expr(&args[0].expr);
                                let fn_ret_ty = match &self.locals[fn_local.0 as usize] {
                                    Ty::Closure(_, r) | Ty::Function(_, r) => *r.clone(),
                                    _ => Ty::Void,
                                };
                                let list_local = self.new_local(Ty::List(elem_ty.clone()));
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(list_local),
                                    Rvalue::BuiltinCall("pace_set_to_list".to_string(), vec![obj_local]),
                                ));
                                let len_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(len_local),
                                    Rvalue::BuiltinCall("pace_list_len".to_string(), vec![list_local]),
                                ));
                                let idx_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(idx_local),
                                    Rvalue::Constant(Constant::Int("0".to_string())),
                                ));
                                let one_local = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(one_local),
                                    Rvalue::Constant(Constant::Int("1".to_string())),
                                ));
                                let res_local = match member.as_str() {
                                    "forEach" => self.new_local(Ty::Void),
                                    "map" => {
                                        let l = self.new_local(Ty::List(Box::new(fn_ret_ty.clone())));
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(l),
                                            Rvalue::ListNew(fn_ret_ty.clone(), len_local),
                                        ));
                                        l
                                    }
                                    "filter" => {
                                        let l = self.new_local(Ty::Set(elem_ty.clone()));
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(l),
                                            Rvalue::SetNew(elem_t.clone()),
                                        ));
                                        l
                                    }
                                    "any" => {
                                        let l = self.new_local(Ty::Bool);
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(l),
                                            Rvalue::Constant(Constant::Bool(false)),
                                        ));
                                        l
                                    }
                                    "every" => {
                                        let l = self.new_local(Ty::Bool);
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(l),
                                            Rvalue::Constant(Constant::Bool(true)),
                                        ));
                                        l
                                    }
                                    _ => unreachable!(),
                                };
                                let cond_bb = self.new_block();
                                let body_bb = self.new_block();
                                let step_bb = self.new_block();
                                let done_bb = self.new_block();
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Goto(cond_bb));
                                self.current_block = cond_bb;
                                let cond = self.new_local(Ty::Bool);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(cond),
                                    Rvalue::BinaryOp(pace_ast::BinaryOp::Lt, idx_local, len_local),
                                ));
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Branch {
                                        cond,
                                        then_block: body_bb,
                                        else_block: done_bb,
                                    });
                                self.current_block = body_bb;
                                let elem_local = self.new_local(elem_t.clone());
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(elem_local),
                                    Rvalue::ListGet(list_local, idx_local),
                                ));
                                self.retain_if_rc(elem_local);
                                let call_res = self.new_local(fn_ret_ty);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(call_res),
                                    Rvalue::Call(fn_local, vec![elem_local]),
                                ));
                                match member.as_str() {
                                    "forEach" => {
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Goto(step_bb));
                                    }
                                    "map" => {
                                        let dummy = self.new_local(Ty::Void);
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(dummy),
                                            Rvalue::BuiltinCall("pace_list_push".to_string(), vec![res_local, call_res]),
                                        ));
                                        self.release_and_zero_if_rc(call_res);
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Goto(step_bb));
                                    }
                                    "filter" => {
                                        let add_fn = match &elem_t {
                                            Ty::String => "pace_set_add_str",
                                            Ty::Float => "pace_set_add_float",
                                            _ => "pace_set_add_int",
                                        };
                                        let add_bb = self.new_block();
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Branch {
                                                cond: call_res,
                                                then_block: add_bb,
                                                else_block: step_bb,
                                            });
                                        self.current_block = add_bb;
                                        let dummy = self.new_local(Ty::Bool);
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(dummy),
                                            Rvalue::BuiltinCall(add_fn.to_string(), vec![res_local, elem_local]),
                                        ));
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Goto(step_bb));
                                    }
                                    "any" => {
                                        let hit_bb = self.new_block();
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Branch {
                                                cond: call_res,
                                                then_block: hit_bb,
                                                else_block: step_bb,
                                            });
                                        self.current_block = hit_bb;
                                        self.release_and_zero_if_rc(elem_local);
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(res_local),
                                            Rvalue::Constant(Constant::Bool(true)),
                                        ));
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Goto(done_bb));
                                    }
                                    "every" => {
                                        let miss_bb = self.new_block();
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Branch {
                                                cond: call_res,
                                                then_block: step_bb,
                                                else_block: miss_bb,
                                            });
                                        self.current_block = miss_bb;
                                        self.release_and_zero_if_rc(elem_local);
                                        self.push_stmt(Statement::Assign(
                                            Lvalue::Local(res_local),
                                            Rvalue::Constant(Constant::Bool(false)),
                                        ));
                                        self.blocks[self.current_block.0 as usize].terminator =
                                            Some(Terminator::Goto(done_bb));
                                    }
                                    _ => unreachable!(),
                                }
                                self.current_block = step_bb;
                                self.release_and_zero_if_rc(elem_local);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(idx_local),
                                    Rvalue::BinaryOp(pace_ast::BinaryOp::Add, idx_local, one_local),
                                ));
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Goto(cond_bb));
                                self.current_block = done_bb;
                                self.release_and_zero_if_rc(list_local);
                                return res_local;
                            }
                            _ => {}
                        }
                    } else if let Ty::String = &obj_ty {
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
                            "split" => ("pace_string_split", Ty::List(Box::new(Ty::String))),
                            "lines" => ("pace_string_lines", Ty::List(Box::new(Ty::String))),
                            "toInt" => ("pace_string_to_int", Ty::Result(Box::new(Ty::Int), Box::new(Ty::String))),
                            "toFloat" => ("pace_string_to_float", Ty::Result(Box::new(Ty::Float), Box::new(Ty::String))),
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
                    } else if let Ty::Ptr = &obj_ty {
                        let (fn_name, ret_ty) = match member.as_str() {
                            "isNull" => ("pace_ptr_is_null", Ty::Bool),
                            "readPtr" => ("pace_ptr_read_ptr", Ty::Ptr),
                            "writePtr" => ("pace_ptr_write_ptr", Ty::Void),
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
                    } else if let Ty::Int = &obj_ty {
                        match member.as_str() {
                            "toInt" => return obj_local,
                            "toFloat" => {
                                let temp = self.new_local(Ty::Float);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall("pace_int_to_float".to_string(), vec![obj_local]),
                                ));
                                return temp;
                            }
                            "toString" => {
                                let temp = self.new_local(Ty::String);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall("pace_int_to_string".to_string(), vec![obj_local]),
                                ));
                                return temp;
                            }
                            "abs" => {
                                let temp = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall("pace_int_abs".to_string(), vec![obj_local]),
                                ));
                                return temp;
                            }
                            _ => {}
                        }
                    } else if let Ty::Float = &obj_ty {
                        match member.as_str() {
                            "toFloat" => return obj_local,
                            "toInt" => {
                                let temp = self.new_local(Ty::Int);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall("pace_float_to_int".to_string(), vec![obj_local]),
                                ));
                                return temp;
                            }
                            "toString" => {
                                let temp = self.new_local(Ty::String);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall("pace_float_to_string".to_string(), vec![obj_local]),
                                ));
                                return temp;
                            }
                            "abs" => {
                                let temp = self.new_local(Ty::Float);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall("pace_float_abs".to_string(), vec![obj_local]),
                                ));
                                return temp;
                            }
                            _ => {}
                        }
                    } else if let Ty::Bool = &obj_ty {
                        match member.as_str() {
                            "toInt" => return obj_local,
                            "toString" => {
                                let temp = self.new_local(Ty::String);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::BuiltinCall("pace_bool_to_string".to_string(), vec![obj_local]),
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
                    } else if let Ty::Struct(id) | Ty::Class(id) | Ty::Actor(id) = obj_ty {
                        let mut target_id = id;
                        if is_super && let Some(&parent_id) = self.class_parents.get(&id) {
                            target_id = parent_id;
                        }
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
                            if let Some(Ty::Function(_, ret)) =
                                self.methods_env.get(&global_name)
                            {
                                ret_ty = *ret.clone();
                            }

                            if matches!(obj_ty, Ty::Class(_))
                                && !is_super
                                && let Some(vtable) = self.class_vtables.get(&id)
                                && let Some(vtable_idx) =
                                    vtable.iter().position(|v| &v.name == member)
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
                    }
                }
            }

            if is_instantiation {
                let ty = inst_ty.unwrap();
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
                    let (expected_field_names, expected_field_tys): (Vec<String>, Vec<Ty>) =
                        match &ty {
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
                    if matches!(ty, Ty::Class(_) | Ty::Actor(_)) {
                        for (i, arg_local) in arg_locals.iter().enumerate() {
                            if expected_field_tys
                                .get(i)
                                .is_some_and(Self::is_owned_field_rc_ty)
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
                if let Some(Ty::Function(ptys, ret)) = self.global_functions_env.get(&global_name)
                {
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

                if is_enum_variant {
                    let eid = enum_id.unwrap();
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
                                    super::super::resolve_ast_type(self.named_types, fty)
                                        .unwrap_or(Ty::Int),
                                );
                            }
                            (ns, ts)
                        })
                        .unwrap_or_default();
                    let arg_locals = self.build_ordered_call_args(
                        args,
                        if v_names.is_empty() { None } else { Some(&v_names) },
                        None,
                        &v_tys,
                    );
                    let temp = self.new_local(Ty::Enum(eid));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::InstantiateEnum(eid, global_name.clone(), arg_locals),
                    ));
                    return temp;
                }

                let (param_names, param_defaults) =
                    self.lookup_fn_param_info(&global_name, false);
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

    fn build_single_call_arg(
        &mut self,
        arg: &Expr,
        exp_ty: Option<&Ty>,
        is_extern: bool,
    ) -> Local {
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
