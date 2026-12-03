use crate::mir::*;
use pace_hir::Expr;
use pace_ty::Ty;

use super::MirBuilder;

impl<'a> MirBuilder<'a> {
    fn build_is_empty(&mut self, len_fn: &str, obj_local: Local, is_empty: bool) -> Local {
        let len_local = self.new_local(Ty::Int);
        self.push_stmt(Statement::Assign(
            Lvalue::Local(len_local),
            Rvalue::BuiltinCall(len_fn.to_string(), vec![obj_local]),
        ));
        let zero = self.new_local(Ty::Int);
        self.push_stmt(Statement::Assign(
            Lvalue::Local(zero),
            Rvalue::Constant(Constant::Int("0".to_string())),
        ));
        let temp = self.new_local(Ty::Bool);
        let op = if is_empty {
            pace_ast::BinaryOp::EqEq
        } else {
            pace_ast::BinaryOp::NotEq
        };
        self.push_stmt(Statement::Assign(
            Lvalue::Local(temp),
            Rvalue::BinaryOp(op, len_local, zero),
        ));
        temp
    }

    pub fn build_expr(&mut self, expr: &Expr) -> Local {
        match expr {
            Expr::Super(_) => {
                self.current_self_local
                    .expect("Super used outside of a method")
            }
            Expr::Closure {
                params,
                return_type,
                body,
                captured_vars,
                span: _,
            } => {
                static CLOSURE_COUNTER: std::sync::atomic::AtomicU64 =
                    std::sync::atomic::AtomicU64::new(0);
                let cid = CLOSURE_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                let closure_name = format!("__closure_{}", cid);

                let known_ret_ty = return_type
                    .as_ref()
                    .and_then(|t| super::resolve_ast_type(self.named_types, t))
                    .or_else(|| match &self.current_expected_ty {
                        Some(Ty::Closure(_, r) | Ty::Function(_, r)) => Some((**r).clone()),
                        _ => None,
                    });

                let mut fn_builder = MirBuilder::new(
                    self.global_fns.clone(),
                    self.struct_defs,
                    self.class_defs,
                    self.class_vtables,
                    self.enum_defs,
                    self.global_env,
                    self.local_types,
                    self.named_types,
                    self.static_fields_env,
                    self.methods_env,
                    self.class_parents,
                    self.global_functions_env,
                    self.global_vars_env,
                    self.resolved_global_names,
                );
                fn_builder.fn_param_names = self.fn_param_names.clone();
                fn_builder.narrowed_ident_spans = self.narrowed_ident_spans.clone();

                let mut mir_params = Vec::new();
                let mut param_tys = Vec::new();
                for param in params {
                    let ty = self.local_types.get(&param.id).cloned().unwrap_or(Ty::Int);
                    param_tys.push(ty.clone());
                    let local = fn_builder.new_local(ty);
                    fn_builder.hir_to_local.insert(param.id, local);
                    mir_params.push(local);
                }

                let mut captured_mir_locals = Vec::new();
                let mut capture_is_owned = Vec::new();
                let mut env_layout = Vec::new();
                fn_builder.captured_vars_in_scope = self.captured_vars_in_scope.clone();
                for cap_id in captured_vars {
                    if let Some((cell_local, var_ty)) = self.boxed_var_cells.get(cap_id).cloned() {
                        captured_mir_locals.push(cell_local);
                        capture_is_owned.push(true);
                        let fn_cell_local = fn_builder.new_local(Ty::Optional(Box::new(Ty::Void)));
                        fn_builder.boxed_var_cells.insert(*cap_id, (fn_cell_local, var_ty));
                        fn_builder.closure_env_locals.insert(fn_cell_local);
                        env_layout.push((fn_cell_local, Ty::Optional(Box::new(Ty::Void))));
                    } else if let Some(local) = self.hir_to_local.get(cap_id) {
                        captured_mir_locals.push(*local);
                        let ty = self.locals[local.0 as usize].clone();
                        capture_is_owned.push(Self::is_owned_field_rc_ty(&ty));
                        let fn_local = fn_builder.new_local(ty.clone());
                        fn_builder.hir_to_local.insert(*cap_id, fn_local);
                        fn_builder.closure_env_locals.insert(fn_local);
                        env_layout.push((fn_local, ty));
                    }
                }

                fn_builder.current_return_ty = known_ret_ty.clone();
                let ret_ty = match body {
                    pace_hir::ClosureBody::Expr(e) => {
                        let prev_expected = fn_builder.current_expected_ty.take();
                        fn_builder.current_expected_ty = known_ret_ty.clone();
                        let body_local = fn_builder.build_expr(e);
                        fn_builder.current_expected_ty = prev_expected;
                        let ret_ty = known_ret_ty
                            .unwrap_or_else(|| fn_builder.locals[body_local.0 as usize].clone());
                        let ret_local = fn_builder.new_local(ret_ty.clone());
                        fn_builder.push_stmt(Statement::Assign(
                            Lvalue::Local(ret_local),
                            Rvalue::Use(body_local),
                        ));
                        if Self::is_rc_ty(&ret_ty) {
                            fn_builder.push_stmt(Statement::Retain(Lvalue::Local(ret_local)));
                        }
                        if fn_builder.blocks[fn_builder.current_block.0 as usize]
                            .terminator
                            .is_none()
                        {
                            fn_builder.blocks[fn_builder.current_block.0 as usize].terminator =
                                Some(Terminator::Return(ret_local));
                        }
                        ret_ty
                    }
                    pace_hir::ClosureBody::Block(b) => {
                        fn_builder.build_block(b);
                        known_ret_ty
                            .unwrap_or_else(|| Self::infer_closure_block_ret_ty(&fn_builder))
                    }
                };

                let mut non_released = mir_params.clone();
                non_released.extend(env_layout.iter().map(|(l, _)| *l));
                let nested_closures = std::mem::take(&mut fn_builder.closure_functions);
                let fn_body = fn_builder.finish(&non_released, &ret_ty);

                self.closure_functions.extend(nested_closures);
                self.closure_functions.push(MirFunction {
                    name: closure_name.clone(),
                    params: mir_params,
                    return_type: ret_ty.clone(),
                    is_async: false,
                    is_inline: false,
                    env_layout: Some(env_layout),
                    body: fn_body,
                });

                let closure_ty = Ty::Closure(param_tys, Box::new(ret_ty));
                let temp = self.new_local(closure_ty);

                for (cap_local, is_owned) in captured_mir_locals.iter().zip(capture_is_owned) {
                    if is_owned {
                        self.push_stmt(Statement::Retain(Lvalue::Local(*cap_local)));
                    }
                }
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::MakeClosure(closure_name, captured_mir_locals),
                ));
                temp
            }
            Expr::Ident(id, name, _, span) => {
                if let Some(Ty::Enum(enum_id)) = self.global_env.get(id)
                    && let Some(variants) = self.enum_defs.get(enum_id)
                {
                    for v in variants {
                        if v.id == *id {
                            let temp = self.new_local(Ty::Enum(*enum_id));
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(temp),
                                Rvalue::InstantiateEnum(*enum_id, v.name.to_string(), vec![]),
                            ));
                            return temp;
                        }
                    }
                }

                let resolved_local = if let Some((cell_local, var_ty)) = self.boxed_var_cells.get(id).cloned() {
                    let temp = self.new_local(var_ty.clone());
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BoxGet(cell_local, var_ty),
                    ));
                    self.retain_if_rc(temp);
                    temp
                } else if let Some(l) = self.hir_to_local.get(id) {
                    *l
                } else if let Some(ty) = self.global_env.get(id).or_else(|| self.local_types.get(id)) {
                    let g_name = self
                        .resolved_global_names
                        .get(id)
                        .cloned()
                        .unwrap_or_else(|| name.to_string());
                    self.build_global_read(g_name, ty.clone())
                } else {
                    eprintln!("ICE: Local not found for id {:?} name {}", id, name);
                    Local(0)
                };

                if self.narrowed_ident_spans.contains(span)
                    && let Ty::Optional(inner) = self.locals[resolved_local.0 as usize].clone()
                {
                    let unwrapped = self.new_local(*inner);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(unwrapped),
                        Rvalue::Use(resolved_local),
                    ));
                    return unwrapped;
                }
                resolved_local
            }
            Expr::Null(_) => {
                // In C, we can just represent null as 0 or a special Option struct
                // For simplicity, we just use Void as the inner type
                let local = self.new_local(Ty::Optional(Box::new(Ty::Void)));
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(local),
                    Rvalue::Constant(Constant::Int("0".to_string())), // Represent null as 0 in MIR for MVP
                ));
                local
            }
            Expr::Unary { op, expr, .. } => {
                let inner = self.build_expr(expr);
                let ret_ty = match op {
                    pace_ast::UnaryOp::Neg => self.locals[inner.0 as usize].clone(),
                    pace_ast::UnaryOp::Not => Ty::Bool,
                };
                let temp = self.new_local(ret_ty);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::UnaryOp(*op, inner),
                ));
                temp
            }
            Expr::Binary {
                left, op, right, ..
            } => {
                if *op == pace_ast::BinaryOp::And || *op == pace_ast::BinaryOp::Or {
                    let is_and = *op == pace_ast::BinaryOp::And;
                    let lhs = self.build_expr(left);
                    let res_local = self.new_local(Ty::Bool);
                    let rhs_bb = self.new_block();
                    let short_bb = self.new_block();
                    let merge_bb = self.new_block();

                    let (true_bb, false_bb) = if is_and {
                        (rhs_bb, short_bb)
                    } else {
                        (short_bb, rhs_bb)
                    };
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Branch {
                            cond: lhs,
                            then_block: true_bb,
                            else_block: false_bb,
                        });

                    self.current_block = short_bb;
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(res_local),
                        Rvalue::Constant(Constant::Bool(!is_and)),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(merge_bb));

                    self.current_block = rhs_bb;
                    let rhs = self.build_expr(right);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(res_local),
                        Rvalue::Use(rhs),
                    ));
                    if self.blocks[self.current_block.0 as usize]
                        .terminator
                        .is_none()
                    {
                        self.blocks[self.current_block.0 as usize].terminator =
                            Some(Terminator::Goto(merge_bb));
                    }

                    self.current_block = merge_bb;
                    return res_local;
                }

                if *op == pace_ast::BinaryOp::NullCoalesce {
                    let lhs = self.build_expr(left);
                    let lhs_ty = self.locals[lhs.0 as usize].clone();
                    let inner_ty = match &lhs_ty {
                        Ty::Optional(inner) | Ty::Result(inner, _) => (**inner).clone(),
                        _ => lhs_ty.clone(),
                    };
                    let cond = self.new_local(Ty::Bool);
                    let cond_rval = if matches!(lhs_ty, Ty::Result(_, _)) {
                        Rvalue::ResultIsOk(lhs)
                    } else {
                        Rvalue::OptionIsSome(lhs)
                    };
                    self.push_stmt(Statement::Assign(Lvalue::Local(cond), cond_rval));

                    let res = self.new_local(inner_ty.clone());
                    let then_bb = self.new_block();
                    let else_bb = self.new_block();
                    let merge_bb = self.new_block();
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Branch {
                            cond,
                            then_block: then_bb,
                            else_block: else_bb,
                        });

                    if matches!(lhs_ty, Ty::Result(_, _)) {
                        self.current_block = then_bb;
                        let ok_val = self.new_local(inner_ty.clone());
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(ok_val),
                            Rvalue::ResultOk(lhs),
                        ));
                        let then_end_bb = self.current_block;

                        self.current_block = else_bb;
                        let rhs = self.build_expr(right);
                        let rhs_ty = self.locals[rhs.0 as usize].clone();
                        if matches!(rhs_ty, Ty::Optional(_)) && !matches!(inner_ty, Ty::Optional(_)) {
                            let wrapped = Self::wrap_optional(&inner_ty);
                            self.locals[res.0 as usize] = wrapped.clone();
                            if Self::is_rc_ty(&wrapped) {
                                self.register_scope_managed_local(res);
                            }
                        }
                        let final_ty = self.locals[res.0 as usize].clone();
                        if rhs_ty != Ty::Never {
                            let rhs_val = self.coerce_to_ty(rhs, &final_ty);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(res),
                                Rvalue::Use(rhs_val),
                            ));
                            self.retain_if_rc(res);
                        }
                        self.blocks[self.current_block.0 as usize].terminator =
                            Some(Terminator::Goto(merge_bb));

                        self.current_block = then_end_bb;
                        let then_val = if final_ty != inner_ty {
                            self.coerce_to_ty(ok_val, &final_ty)
                        } else {
                            ok_val
                        };
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(res),
                            Rvalue::Use(then_val),
                        ));
                        self.retain_if_rc(res);
                        self.blocks[self.current_block.0 as usize].terminator =
                            Some(Terminator::Goto(merge_bb));
                    } else {
                        self.current_block = then_bb;
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(res),
                            Rvalue::Use(lhs),
                        ));
                        self.retain_if_rc(res);
                        self.blocks[self.current_block.0 as usize].terminator =
                            Some(Terminator::Goto(merge_bb));

                        self.current_block = else_bb;
                        let rhs = self.build_expr(right);
                        let rhs_ty = self.locals[rhs.0 as usize].clone();
                        if matches!(rhs_ty, Ty::Optional(_)) && !matches!(inner_ty, Ty::Optional(_)) {
                            let wrapped = Self::wrap_optional(&inner_ty);
                            self.locals[res.0 as usize] = wrapped.clone();
                            if Self::is_rc_ty(&wrapped) {
                                self.register_scope_managed_local(res);
                            }
                        }
                        let final_ty = self.locals[res.0 as usize].clone();
                        if rhs_ty != Ty::Never {
                            let rhs_val = self.coerce_to_ty(rhs, &final_ty);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(res),
                                Rvalue::Use(rhs_val),
                            ));
                            self.retain_if_rc(res);
                        }
                        self.blocks[self.current_block.0 as usize].terminator =
                            Some(Terminator::Goto(merge_bb));
                    }

                    self.current_block = merge_bb;
                    return res;
                }

                let lhs = self.build_expr(left);
                let rhs = self.build_expr(right);

                let ret_ty = if matches!(
                    op,
                    pace_ast::BinaryOp::Add
                        | pace_ast::BinaryOp::Sub
                        | pace_ast::BinaryOp::Mul
                        | pace_ast::BinaryOp::Div
                        | pace_ast::BinaryOp::Mod
                ) {
                    self.locals[lhs.0 as usize].clone()
                } else {
                    Ty::Int
                };

                let temp = self.new_local(ret_ty);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::BinaryOp(*op, lhs, rhs),
                ));
                temp
            }
            Expr::IntLiteral(val, _) => {
                let local = self.new_local(Ty::Int);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(local),
                    Rvalue::Constant(Constant::Int(val.clone())),
                ));
                local
            }
            Expr::FloatLiteral(val, _) => {
                let local = self.new_local(Ty::Float);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(local),
                    Rvalue::Constant(Constant::Float(val.clone())),
                ));
                local
            }
            Expr::BoolLiteral(val, _) => {
                let local = self.new_local(Ty::Bool);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(local),
                    Rvalue::Constant(Constant::Bool(*val)),
                ));
                local
            }
            Expr::StringLiteral(val, _) => {
                let temp = self.new_local(Ty::String);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::Constant(Constant::String(val.clone())),
                ));
                temp
            }
            Expr::InterpolatedString(exprs, _) => {
                let mut args = Vec::new();
                for expr in exprs {
                    args.push(self.build_expr(expr));
                }
                let temp = self.new_local(Ty::String);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::BuiltinCall("interpolate_string".to_string(), args),
                ));
                temp
            }
            Expr::OptionalMemberAccess { object, member, .. } => {
                let obj = self.build_expr(object);
                let obj_ty = self.locals[obj.0 as usize].clone();
                if let Ty::Optional(inner_ty) = obj_ty {
                    self.build_optional_member(obj, *inner_ty, member)
                } else {
                    obj
                }
            }
            Expr::MemberAccess { object, member, .. } => {
                // If the object is a type (class/struct), it's a static access
                if let Expr::Ident(id, _name, generic_args, _) = &**object {
                    if let Some(target_module) = self.resolved_global_names.get(id) {
                        let g_name = format!("{}_{}", target_module, member);
                        if let Some(var_ty) = self.global_vars_env.get(&g_name) {
                            return self.build_global_read(g_name, var_ty.clone());
                        }
                    }
                    let is_type_name = self
                        .resolved_global_names
                        .get(id)
                        .is_some_and(|m| self.named_types.contains_key(m))
                        || self
                            .named_types
                            .keys()
                            .any(|k| k.ends_with(&format!("_{}", _name)) || k == _name)
                        || generic_args.is_some();
                    let mut ty_opt = self.global_env.get(id).cloned();
                    if ty_opt.is_none() {
                        ty_opt = self.local_types.get(id).cloned();
                    }
                    if let Some(ty) = ty_opt.filter(|_| is_type_name) {
                        if matches!(ty, Ty::Struct(_) | Ty::Class(_)) {
                            let mut type_name = "";
                            let nid = match ty {
                                Ty::Struct(i) => i,
                                Ty::Class(i) => i,
                                _ => unreachable!(),
                            };
                            for (name, &(tid, _)) in self.named_types {
                                if nid == tid {
                                    type_name = name;
                                    break;
                                }
                            }

                            let static_name = format!("{}_{}", type_name, member);

                            let mut field_ty = Ty::Int;
                            if let Some(sfty) = self.static_fields_env.get(&static_name) {
                                field_ty = sfty.clone();
                            } else if let Some(mty) = self.methods_env.get(&static_name) {
                                field_ty = mty.clone();
                            }

                            return self.build_global_read(static_name, field_ty);
                        } else if let Ty::Enum(enum_id) = ty {
                            let temp = self.new_local(Ty::Enum(enum_id));
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(temp),
                                Rvalue::InstantiateEnum(enum_id, member.to_string(), vec![]),
                            ));
                            return temp;
                        }
                    }
                }

                let obj_local = self.build_expr(object);
                let obj_ty = self.locals[obj_local.0 as usize].clone();
                if let Ty::Optional(inner_ty) = obj_ty {
                    return self.build_optional_member(obj_local, *inner_ty, member);
                }
                self.build_member_on_local(obj_local, obj_ty, member)
            }
            Expr::Call { callee, args, .. } => {
                let mut is_instantiation = false;
                let mut inst_ty = None;
                let mut struct_name = String::new();
                let mut is_global = false;
                let mut global_name = String::new();

                if let Expr::Ident(id, name, _, _) = &**callee {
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

                    if let Some(mangled) = self.resolved_global_names.get(id) {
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
                    } else if let Some(expected) = &self.current_expected_ty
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
                } else if let Expr::OptionalMemberAccess { object, member, .. } = &**callee {
                    let obj_local = self.build_expr(object);
                    let obj_ty = self.locals[obj_local.0 as usize].clone();
                    if let Ty::Optional(inner_ty) = obj_ty {
                        return self.build_optional_method_call(obj_local, *inner_ty, member, args);
                    }
                } else if let Expr::MemberAccess { object, member, .. } = &**callee {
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
                            let possible_global = format!("{}_{}", mangled, member);
                            if self.global_functions_env.contains_key(&possible_global)
                                || self.methods_env.contains_key(&possible_global)
                            {
                                is_static_method = true;
                                is_global = true;
                                global_name = possible_global;
                            } else {
                                // Might be a generic instantiation from a module alias
                                let mut found_type = false;
                                for tname in self.named_types.keys() {
                                    if tname == &possible_global {
                                        found_type = true;
                                        break;
                                    }
                                }
                                if found_type {
                                    is_static_method = true;
                                    is_global = true;
                                    global_name = possible_global;
                                }
                            }
                        }
                        let mut ty_opt = self.global_env.get(id).cloned();
                        if ty_opt.is_none() {
                            ty_opt = self.local_types.get(id).cloned();
                        }
                        if let Some(ty) = ty_opt.filter(|t| is_type_name || matches!(t, Ty::Enum(_))) {
                            if matches!(ty, Ty::Struct(_) | Ty::Class(_)) {
                                let mut type_name = "";
                                let nid = match ty {
                                    Ty::Struct(i) => i,
                                    Ty::Class(i) => i,
                                    _ => unreachable!(),
                                };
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
                            } else if let Ty::Enum(_) = ty {
                                is_global = true;
                                global_name = member.to_string();
                                is_static_method = true;
                            }
                        } else if let Some(&(nid, kind)) = self.named_types.get(&name.to_string()) {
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

                    if !is_static_method {
                        // It's an instance method
                        let is_super = matches!(&**object, Expr::Super(_));
                        let obj_local = self.build_expr(object);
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
                                    let suffix = if matches!(**elem_ty, Ty::String) {
                                        "str"
                                    } else if matches!(**elem_ty, Ty::Float) {
                                        "float"
                                    } else if matches!(
                                        **elem_ty,
                                        Ty::Class(_)
                                            | Ty::List(_)
                                            | Ty::Map(_, _)
                                            | Ty::Set(_)
                                            | Ty::StringBuilder
                                            | Ty::Closure(_, _)
                                    ) {
                                        "ptr"
                                    } else {
                                        "int"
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
                                "join" => {
                                    let sep_local = self.build_expr(&args[0].expr);
                                    let temp = self.new_local(Ty::String);
                                    self.push_stmt(Statement::Assign(
                                        Lvalue::Local(temp),
                                        Rvalue::BuiltinCall("pace_list_join".to_string(), vec![obj_local, sep_local]),
                                    ));
                                    return temp;
                                }
                                "forEach" | "map" | "filter" | "find" | "any" | "every" | "reduce" => {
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
                                    } else {
                                        vec![elem_local]
                                    };
                                    let call_res = self.new_local(fn_ret_ty.clone());
                                    self.push_stmt(Statement::Assign(
                                        Lvalue::Local(call_res),
                                        Rvalue::Call(fn_local, call_args),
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
                                            self.push_stmt(Statement::Assign(
                                                Lvalue::Local(res_local),
                                                Rvalue::Constant(Constant::Bool(false)),
                                            ));
                                            self.blocks[self.current_block.0 as usize].terminator =
                                                Some(Terminator::Goto(done_bb));
                                        }
                                        "reduce" => {
                                            self.push_stmt(Statement::Assign(
                                                Lvalue::Local(res_local),
                                                Rvalue::Use(call_res),
                                            ));
                                            self.blocks[self.current_block.0 as usize].terminator =
                                                Some(Terminator::Goto(step_bb));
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
                                "values" => {
                                    let temp = self.new_local(Ty::List(v_ty.clone()));
                                    self.push_stmt(Statement::Assign(
                                        Lvalue::Local(temp),
                                        Rvalue::BuiltinCall("pace_map_values".to_string(), vec![obj_local]),
                                    ));
                                    return temp;
                                }
                                "forEach" => {
                                    let fn_local = self.build_expr(&args[0].expr);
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
                                    let dummy = self.new_local(Ty::Void);
                                    self.push_stmt(Statement::Assign(
                                        Lvalue::Local(dummy),
                                        Rvalue::Call(fn_local, vec![k_local, v_local]),
                                    ));
                                    self.release_and_zero_if_rc(v_local);
                                    self.release_and_zero_if_rc(k_local);
                                    self.blocks[self.current_block.0 as usize].terminator =
                                        Some(Terminator::Goto(step_bb));
                                    self.current_block = step_bb;
                                    self.push_stmt(Statement::Assign(
                                        Lvalue::Local(idx_local),
                                        Rvalue::BinaryOp(pace_ast::BinaryOp::Add, idx_local, one_local),
                                    ));
                                    self.blocks[self.current_block.0 as usize].terminator =
                                        Some(Terminator::Goto(cond_bb));
                                    self.current_block = done_bb;
                                    let ret = self.new_local(Ty::Void);
                                    return ret;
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
                                "union" | "intersection" | "difference" => {
                                    let other_local = self.build_expr(&args[0].expr);
                                    let fn_name = format!("pace_set_{}", member);
                                    let temp = self.new_local(Ty::Set(elem_ty.clone()));
                                    self.push_stmt(Statement::Assign(
                                        Lvalue::Local(temp),
                                        Rvalue::BuiltinCall(fn_name, vec![obj_local, other_local]),
                                    ));
                                    return temp;
                                }
                                _ => {}
                            }
                        } else if let Ty::String = &obj_ty {
                            let (fn_name, ret_ty) = match member.as_str() {
                                "len" => ("pace_string_len", Ty::Int),
                                "contains" => ("pace_string_contains", Ty::Bool),
                                "startsWith" => ("pace_string_starts_with", Ty::Bool),
                                "endsWith" => ("pace_string_ends_with", Ty::Bool),
                                "indexOf" => ("pace_string_index_of", Ty::Int),
                                "trim" => ("pace_string_trim", Ty::String),
                                "slice" => ("pace_string_slice", Ty::String),
                                "replace" => ("pace_string_replace", Ty::String),
                                "toLower" => ("pace_string_to_lower", Ty::String),
                                "toUpper" => ("pace_string_to_upper", Ty::String),
                                "split" => ("pace_string_split", Ty::List(Box::new(Ty::String))),
                                "toInt" => ("pace_string_to_int", Ty::Result(Box::new(Ty::Int), Box::new(Ty::String))),
                                "toFloat" => ("pace_string_to_float", Ty::Result(Box::new(Ty::Float), Box::new(Ty::String))),
                                "charAt" => ("pace_string_char_at", Ty::Optional(Box::new(Ty::String))),
                                "chars" => ("pace_string_chars", Ty::List(Box::new(Ty::String))),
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
                        } else if let Ty::Result(ok_ty, _) = &obj_ty {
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
                                let method_param_names: Option<Vec<String>> =
                                    self.fn_param_names.get(&global_name).map(|ns| {
                                        if ns.first().map(|s| s.as_str()) == Some("self") {
                                            ns[1..].to_vec()
                                        } else {
                                            ns.clone()
                                        }
                                    });
                                let ordered_args = self.build_ordered_call_args(
                                    args,
                                    method_param_names.as_deref(),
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
                        let init_param_names: Option<Vec<String>> =
                            self.fn_param_names.get(&init_name).map(|ns| {
                                if ns.first().map(|s| s.as_str()) == Some("self") {
                                    ns[1..].to_vec()
                                } else {
                                    ns.clone()
                                }
                            });
                        let arg_locals = self.build_ordered_call_args(
                            args,
                            init_param_names.as_deref(),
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

                    if let Expr::MemberAccess { object, .. } = &**callee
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
                                        super::resolve_ast_type(self.named_types, fty)
                                            .unwrap_or(Ty::Int),
                                    );
                                }
                                (ns, ts)
                            })
                            .unwrap_or_default();
                        let arg_locals = self.build_ordered_call_args(
                            args,
                            if v_names.is_empty() { None } else { Some(&v_names) },
                            &v_tys,
                        );
                        let temp = self.new_local(Ty::Enum(eid));
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(temp),
                            Rvalue::InstantiateEnum(eid, global_name.clone(), arg_locals),
                        ));
                        return temp;
                    }

                    let param_names = self.fn_param_names.get(&global_name).cloned();
                    let arg_locals = self.build_ordered_call_args(
                        args,
                        param_names.as_deref(),
                        param_tys_opt.as_deref().unwrap_or(&[]),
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
            Expr::BuiltinCall(name, args, _) => {
                let mut arg_locals = Vec::new();
                for arg in args {
                    arg_locals.push(self.build_expr(arg));
                }
                let ret_ty = if name == "sleep" {
                    Ty::Future(Box::new(Ty::Void))
                } else if name == "panic" {
                    Ty::Never
                } else if name.as_str().starts_with("pace_") {
                    match name.as_str() {
                        "pace_eprintln" | "pace_env_set" | "pace_env_remove" | "pace_time_sleep_ms"
                        | "pace_test_mark_used" | "pace_test_mark_finished" => Ty::Void,
                        "pace_process_exit" => Ty::Never,
                        "pace_file_exists" | "pace_dir_exists" | "pace_env_has" => Ty::Bool,
                        "pace_time_now_ms" | "pace_time_monotonic_ms" | "pace_os_cpus" | "pace_os_pid" => Ty::Int,
                        "pace_os_name" | "pace_os_arch" | "pace_os_temp_dir" | "pace_process_cwd"
                        | "pace_path_join" | "pace_path_dirname" | "pace_path_basename" | "pace_path_ext" => Ty::String,
                        "pace_env_get" | "pace_os_home_dir" => Ty::Optional(Box::new(Ty::String)),
                        "pace_env_vars" => Ty::Map(Box::new(Ty::String), Box::new(Ty::String)),
                        "pace_process_args" => Ty::List(Box::new(Ty::String)),
                        "pace_read_line" | "pace_file_read_text" => {
                            Ty::Result(Box::new(Ty::String), Box::new(Ty::String))
                        }
                        "pace_file_size" | "pace_process_exec" => {
                            Ty::Result(Box::new(Ty::Int), Box::new(Ty::String))
                        }
                        "pace_dir_list" | "pace_process_run_raw" | "pace_process_run_args" => {
                            Ty::Result(Box::new(Ty::List(Box::new(Ty::String))), Box::new(Ty::String))
                        }
                        "pace_file_write_text" | "pace_file_append_text" | "pace_file_remove"
                        | "pace_file_copy" | "pace_file_move" | "pace_dir_make" | "pace_dir_remove" => {
                            Ty::Result(Box::new(Ty::Void), Box::new(Ty::String))
                        }
                        "pace_math_sqrt" | "pace_math_pow" | "pace_math_abs"
                        | "pace_math_round" | "pace_math_floor" | "pace_math_ceil"
                        | "pace_math_sin" | "pace_math_cos" | "pace_math_tan" => Ty::Float,
                        _ => Ty::Int,
                    }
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
            Expr::If {
                cond,
                then_block,
                else_block,
                ..
            } => {
                let cond_local = self.build_expr(cond);
                let then_bb = self.new_block();
                let else_bb = self.new_block();
                let merge_bb = self.new_block();

                let current_bb = self.current_block;
                self.blocks[current_bb.0 as usize].terminator = Some(Terminator::Branch {
                    cond: cond_local,
                    then_block: then_bb,
                    else_block: else_bb,
                });

                self.current_block = then_bb;
                self.build_block(then_block);
                if self.blocks[self.current_block.0 as usize]
                    .terminator
                    .is_none()
                {
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(merge_bb));
                }

                self.current_block = else_bb;
                if let Some(eb) = else_block {
                    self.build_block(eb);
                }
                if self.blocks[self.current_block.0 as usize]
                    .terminator
                    .is_none()
                {
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(merge_bb));
                }

                self.current_block = merge_bb;
                self.new_local(Ty::Int)
            }
            Expr::While { cond, body, .. } => {
                let cond_bb = self.new_block();
                let body_bb = self.new_block();
                let merge_bb = self.new_block();

                let current_bb = self.current_block;
                self.blocks[current_bb.0 as usize].terminator = Some(Terminator::Goto(cond_bb));

                self.current_block = cond_bb;
                let cond_local = self.build_expr(cond);
                self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Branch {
                    cond: cond_local,
                    then_block: body_bb,
                    else_block: merge_bb,
                });

                self.current_block = body_bb;
                let loop_scope_depth = self.scope_stack.len();
                self.loop_stack.push((cond_bb, merge_bb, loop_scope_depth));
                self.build_block(body);
                self.loop_stack.pop();
                if self.blocks[self.current_block.0 as usize]
                    .terminator
                    .is_none()
                {
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(cond_bb));
                }

                self.current_block = merge_bb;
                self.new_local(Ty::Int)
            }
            Expr::Match { subject, arms, .. } => {
                let subject_local = self.build_expr(subject);
                let subject_ty = self.locals[subject_local.0 as usize].clone();
                let mut temp_ty = self.current_expected_ty.clone().unwrap_or(Ty::Void);
                let temp = self.new_local(temp_ty.clone());

                let assign_match_arm =
                    |this: &mut Self, temp_ty: &mut Ty, arm_local: Local| {
                        let arm_ty = this.locals[arm_local.0 as usize].clone();
                        if arm_ty == Ty::Never {
                            return;
                        }
                        if *temp_ty == Ty::Void {
                            *temp_ty = arm_ty;
                            this.locals[temp.0 as usize] = temp_ty.clone();
                            if Self::is_rc_ty(temp_ty)
                                && this.scope_stack.len() > 1
                                && !this.scope_managed_locals.contains(&temp)
                            {
                                this.scope_stack.last_mut().unwrap().push(temp);
                                this.scope_managed_locals.insert(temp);
                            }
                        }
                        let coerced = this.coerce_to_ty(arm_local, temp_ty);
                        this.push_stmt(Statement::Assign(
                            Lvalue::Local(temp),
                            Rvalue::Use(coerced),
                        ));
                        this.retain_if_rc(temp);
                    };

                let tag_local = if matches!(subject_ty, Ty::Enum(_)) {
                    let tl = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(tl),
                        Rvalue::EnumTag(subject_local),
                    ));
                    Some(tl)
                } else {
                    None
                };

                let merge_bb = self.new_block();
                let mut current_bb = self.current_block;

                for arm in arms {
                    let next_arm_bb = self.new_block();
                    let check_guard_bb = self.new_block();
                    let body_bb = self.new_block();

                    self.current_block = current_bb;
                    if let Some(cond_local) =
                        self.build_match_pattern_cond(subject_local, &subject_ty, &arm.pattern, tag_local)
                    {
                        self.blocks[self.current_block.0 as usize].terminator =
                            Some(Terminator::Branch {
                                cond: cond_local,
                                then_block: check_guard_bb,
                                else_block: next_arm_bb,
                            });
                    } else {
                        self.blocks[self.current_block.0 as usize].terminator =
                            Some(Terminator::Goto(check_guard_bb));
                    }

                    self.current_block = check_guard_bb;
                    self.bind_match_pattern_vars(subject_local, &subject_ty, &arm.pattern);

                    if let Some(guard) = &arm.guard {
                        let g_local = self.build_expr(guard);
                        self.blocks[self.current_block.0 as usize].terminator =
                            Some(Terminator::Branch {
                                cond: g_local,
                                then_block: body_bb,
                                else_block: next_arm_bb,
                            });
                        self.current_block = body_bb;
                    }

                    match &arm.body {
                        pace_hir::MatchBody::Expr(e) => {
                            let arm_local = self.build_expr(e);
                            if self.blocks[self.current_block.0 as usize]
                                .terminator
                                .is_none()
                            {
                                assign_match_arm(self, &mut temp_ty, arm_local);
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Goto(merge_bb));
                            }
                        }
                        pace_hir::MatchBody::Block(block) => {
                            self.scope_stack.push(Vec::new());
                            if !block.statements.is_empty() {
                                let last_idx = block.statements.len() - 1;
                                for stmt in &block.statements[..last_idx] {
                                    if self.build_stmt(stmt) {
                                        break;
                                    }
                                }
                                if self.blocks[self.current_block.0 as usize]
                                    .terminator
                                    .is_none()
                                {
                                    if let pace_hir::Stmt::ExprStmt(tail_expr, _) =
                                        &block.statements[last_idx]
                                    {
                                        let tail_local = self.build_expr(tail_expr);
                                        if self.blocks[self.current_block.0 as usize]
                                            .terminator
                                            .is_none()
                                        {
                                            let tail_ty = self.locals[tail_local.0 as usize].clone();
                                            if tail_ty != Ty::Never && tail_ty != Ty::Void {
                                                // Pop scope AFTER assigning temp so RC tail stays alive until retained into temp
                                                let arm_locals = self.scope_stack.pop().unwrap();
                                                assign_match_arm(self, &mut temp_ty, tail_local);
                                                for l in arm_locals.into_iter().rev() {
                                                    self.push_stmt(Statement::Release(Lvalue::Local(l)));
                                                }
                                                self.blocks[self.current_block.0 as usize]
                                                    .terminator = Some(Terminator::Goto(merge_bb));
                                            } else {
                                                let arm_locals = self.scope_stack.pop().unwrap();
                                                for l in arm_locals.into_iter().rev() {
                                                    self.push_stmt(Statement::Release(Lvalue::Local(l)));
                                                }
                                                self.blocks[self.current_block.0 as usize]
                                                    .terminator = Some(Terminator::Goto(merge_bb));
                                            }
                                            current_bb = next_arm_bb;
                                            self.current_block = next_arm_bb;
                                            continue;
                                        }
                                    } else {
                                        self.build_stmt(&block.statements[last_idx]);
                                    }
                                }
                            }
                            let arm_locals = self.scope_stack.pop().unwrap();
                            if self.blocks[self.current_block.0 as usize]
                                .terminator
                                .is_none()
                            {
                                for l in arm_locals.into_iter().rev() {
                                    self.push_stmt(Statement::Release(Lvalue::Local(l)));
                                }
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Goto(merge_bb));
                            }
                        }
                    }

                    current_bb = next_arm_bb;
                    self.current_block = next_arm_bb;
                }

                if self.blocks[current_bb.0 as usize].terminator.is_none() {
                    self.blocks[current_bb.0 as usize].terminator =
                        Some(Terminator::Goto(merge_bb));
                }

                self.current_block = merge_bb;
                temp
            }
            Expr::Assign { target, value, .. } => {
                if let Expr::Ident(id, _, _, _) = &**target
                    && let Some((cell_local, var_ty)) = self.boxed_var_cells.get(id).cloned()
                {
                    let prev = self.current_expected_ty.take();
                    self.current_expected_ty = Some(var_ty.clone());
                    let rval = self.build_expr(value);
                    self.current_expected_ty = prev;
                    let store_local = if self.locals[rval.0 as usize] != var_ty {
                        let coerced = self.new_local(var_ty.clone());
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(coerced),
                            Rvalue::Use(rval),
                        ));
                        self.retain_if_rc(coerced);
                        coerced
                    } else {
                        rval
                    };
                    if Self::is_owned_field_rc_ty(&var_ty) {
                        self.push_stmt(Statement::Retain(Lvalue::Local(store_local)));
                    }
                    self.push_stmt(Statement::BoxSet(cell_local, store_local));
                    return store_local;
                }
                if let Expr::Index { target: idx_target, index: idx_expr, span: _ } = &**target {
                    let obj_local = self.build_expr(idx_target);
                    let obj_ty = self.locals[obj_local.0 as usize].clone();
                    let idx_local = self.build_expr(idx_expr);
                    let prev = self.current_expected_ty.take();
                    match &obj_ty {
                        Ty::List(elem) => {
                            self.current_expected_ty = Some(*elem.clone());
                        }
                        Ty::Map(_, val) => {
                            self.current_expected_ty = Some(*val.clone());
                        }
                        _ => {}
                    }
                    let val_local = self.build_expr(value);
                    self.current_expected_ty = prev;

                    match obj_ty {
                        Ty::List(elem_ty) => {
                            let val_local = self.coerce_to_ty(val_local, &elem_ty);
                            let dummy = self.new_local(Ty::Void);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(dummy),
                                Rvalue::ListSet(obj_local, idx_local, val_local),
                            ));
                        }
                        Ty::Map(_, val_ty) => {
                            let val_local = self.coerce_to_ty(val_local, &val_ty);
                            let dummy = self.new_local(Ty::Void);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(dummy),
                                Rvalue::MapSet(obj_local, idx_local, val_local),
                            ));
                        }
                        other => {
                            eprintln!("ICE: Index assignment on non-collection type {:?}", other);
                        }
                    }
                    return val_local;
                }

                let mut is_static_assign = false;
                let mut static_name = String::new();
                let lvalue = match &**target {
                    Expr::Ident(id, name, _, _) => {
                        if let Some(l) = self.hir_to_local.get(id) {
                            Lvalue::Local(*l)
                        } else {
                            is_static_assign = true;
                            static_name = self
                                .resolved_global_names
                                .get(id)
                                .cloned()
                                .unwrap_or_else(|| name.to_string());
                            Lvalue::Local(Local(0))
                        }
                    }
                    Expr::MemberAccess { object, member, .. } => {
                        if let Expr::Ident(id, name, generic_args, _) = &**object {
                            let is_type_name = self
                                .resolved_global_names
                                .get(id)
                                .is_some_and(|m| self.named_types.contains_key(m))
                                || self
                                    .named_types
                                    .keys()
                                    .any(|k| k.ends_with(&format!("_{}", name)) || k == name)
                                || generic_args.is_some();
                            if is_type_name {
                                let mut ty_opt = self.global_env.get(id).cloned();
                                if ty_opt.is_none() {
                                    ty_opt = self.local_types.get(id).cloned();
                                }
                                if let Some(ty) = ty_opt
                                    && matches!(ty, Ty::Struct(_) | Ty::Class(_))
                                {
                                    let mut type_name = "";
                                    let nid = match ty {
                                        Ty::Struct(i) => i,
                                        Ty::Class(i) => i,
                                        _ => unreachable!(),
                                    };
                                    for (n, &(tid, _)) in self.named_types {
                                        if nid == tid {
                                            type_name = n;
                                            break;
                                        }
                                    }
                                    static_name = format!("{}_{}", type_name, member);
                                    is_static_assign = true;
                                }
                            }
                        }

                        if is_static_assign {
                            // Dummy Lvalue, not used for static assign
                            let temp = self.new_local(Ty::Int);
                            Lvalue::Local(temp)
                        } else {
                            let obj_local = self.build_expr(object);
                            Lvalue::FieldAccess(obj_local, member.to_string())
                        }
                    }
                    _ => {
                        eprintln!("ICE: Invalid assignment target");
                        Lvalue::Local(Local(0))
                    }
                };
                if is_static_assign {
                    let static_ty = match &**target {
                        Expr::Ident(id, _, _, _) => self
                            .global_vars_env
                            .get(&static_name)
                            .or_else(|| self.global_env.get(id))
                            .or_else(|| self.local_types.get(id))
                            .cloned()
                            .unwrap_or(Ty::Int),
                        _ => self
                            .static_fields_env
                            .get(&static_name)
                            .cloned()
                            .unwrap_or(Ty::Int),
                    };
                    let prev = self.current_expected_ty.take();
                    self.current_expected_ty = Some(static_ty.clone());
                    let rval = self.build_expr(value);
                    self.current_expected_ty = prev;
                    return self.emit_global_write(static_name, &static_ty, rval);
                }

                let lval_ty = match &lvalue {
                    Lvalue::Local(l) => self.locals[l.0 as usize].clone(),
                    Lvalue::FieldAccess(obj, member) => {
                        let mut field_ty = Ty::Int;
                        let obj_ty = self.locals[obj.0 as usize].clone();
                        let mut found = false;
                        if let Ty::Struct(id) | Ty::Class(id) | Ty::Actor(id) = obj_ty {
                            let defs = if matches!(obj_ty, Ty::Struct(_)) {
                                self.struct_defs.get(&id)
                            } else {
                                self.class_defs.get(&id)
                            };
                            if let Some(fields) = defs {
                                for pace_ty::ResolvedField { name: n, ty: t, .. } in fields {
                                    if n == member {
                                        field_ty = t.clone();
                                        found = true;
                                        break;
                                    }
                                }
                            }
                        }
                        if !found {
                            eprintln!("ICE: Field not found: member={}, obj_ty={:?}", member, obj_ty);
                            field_ty = Ty::Int;
                        }
                        field_ty
                    }
                    Lvalue::EnumFieldAccess(_, _, _) => {
                        eprintln!("ICE: Cannot assign to enum field");
                        Ty::Int
                    }
                };
                let prev = self.current_expected_ty.take();
                self.current_expected_ty = Some(lval_ty.clone());
                let rval = self.build_expr(value);
                self.current_expected_ty = prev;
                let retain_field_store = matches!(
                    &lvalue,
                    Lvalue::FieldAccess(obj, _)
                        if matches!(self.locals[obj.0 as usize], Ty::Class(_) | Ty::Actor(_))
                ) && Self::is_owned_field_rc_ty(&lval_ty);
                if Self::is_rc_ty(&lval_ty) || retain_field_store {
                    self.push_stmt(Statement::Retain(Lvalue::Local(rval)));
                    self.push_stmt(Statement::Release(lvalue.clone()));
                }
                self.push_stmt(Statement::Assign(lvalue.clone(), Rvalue::Use(rval)));
                rval
            }
            Expr::CompoundAssign {
                target,
                op,
                value,
                ..
            } => self.build_compound_assign(target, *op, value),
            Expr::Await(inner, _) => {
                let prev_expected = self.current_expected_ty.take();
                self.current_expected_ty = prev_expected.clone().map(|t| Ty::Future(Box::new(t)));
                let inner_local = self.build_expr(inner);
                self.current_expected_ty = prev_expected;
                let inner_ty = self.locals[inner_local.0 as usize].clone();
                let ret_ty = if let Ty::Future(inner_t) = inner_ty {
                    *inner_t
                } else {
                    inner_ty
                };
                let temp = self.new_local(ret_ty);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::BuiltinCall("pace_await_fiber".to_string(), vec![inner_local]),
                ));
                temp
            }
            Expr::Try(inner, _) => {
                let inner_local = self.build_expr(inner);
                let inner_ty = self.locals[inner_local.0 as usize].clone();
                match inner_ty {
                    Ty::Result(ok_ty, err_ty) => {
                        let cond_local = self.new_local(Ty::Bool);
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(cond_local),
                            Rvalue::ResultIsOk(inner_local),
                        ));
                        let ok_bb = self.new_block();
                        let err_bb = self.new_block();
                        let merge_bb = self.new_block();
                        let cur_bb = self.current_block;
                        self.blocks[cur_bb.0 as usize].terminator = Some(Terminator::Branch {
                            cond: cond_local,
                            then_block: ok_bb,
                            else_block: err_bb,
                        });

                        self.current_block = err_bb;
                        let err_ret = self.new_local(Ty::Result(Box::new(Ty::Void), err_ty));
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(err_ret),
                            Rvalue::ResultPropagateErr(inner_local),
                        ));
                        self.release_scopes_from(1, Some(err_ret));
                        self.blocks[self.current_block.0 as usize].terminator =
                            Some(Terminator::Return(err_ret));

                        self.current_block = ok_bb;
                        let out_local = self.new_local(*ok_ty);
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(out_local),
                            Rvalue::ResultOk(inner_local),
                        ));
                        self.retain_if_rc(out_local);
                        self.blocks[ok_bb.0 as usize].terminator = Some(Terminator::Goto(merge_bb));

                        self.current_block = merge_bb;
                        out_local
                    }
                    Ty::Optional(val_ty) => {
                        let cond_local = self.new_local(Ty::Bool);
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(cond_local),
                            Rvalue::OptionIsSome(inner_local),
                        ));
                        let some_bb = self.new_block();
                        let none_bb = self.new_block();
                        let merge_bb = self.new_block();
                        let cur_bb = self.current_block;
                        self.blocks[cur_bb.0 as usize].terminator = Some(Terminator::Branch {
                            cond: cond_local,
                            then_block: some_bb,
                            else_block: none_bb,
                        });

                        self.current_block = none_bb;
                        let null_local = self.new_local(Ty::Optional(Box::new(Ty::Void)));
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(null_local),
                            Rvalue::Constant(Constant::Int("0".to_string())),
                        ));
                        self.release_scopes_from(1, Some(null_local));
                        self.blocks[self.current_block.0 as usize].terminator =
                            Some(Terminator::Return(null_local));

                        self.current_block = some_bb;
                        let out_local = self.new_local(*val_ty);
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(out_local),
                            Rvalue::Use(inner_local),
                        ));
                        self.retain_if_rc(out_local);
                        self.blocks[some_bb.0 as usize].terminator =
                            Some(Terminator::Goto(merge_bb));

                        self.current_block = merge_bb;
                        out_local
                    }
                    _ => inner_local,
                }
            }
            Expr::ForceUnwrap(inner, _) => {
                let inner_local = self.build_expr(inner);
                let inner_ty = self.locals[inner_local.0 as usize].clone();
                let (val_ty, is_result, cond_rval) = match inner_ty {
                    Ty::Result(ok_ty, _) => (*ok_ty, true, Rvalue::ResultIsOk(inner_local)),
                    Ty::Optional(v_ty) => (*v_ty, false, Rvalue::OptionIsSome(inner_local)),
                    _ => return inner_local,
                };
                let cond = self.new_local(Ty::Bool);
                self.push_stmt(Statement::Assign(Lvalue::Local(cond), cond_rval));
                let ok_bb = self.new_block();
                let panic_bb = self.new_block();
                let merge_bb = self.new_block();
                self.blocks[self.current_block.0 as usize].terminator =
                    Some(Terminator::Branch {
                        cond,
                        then_block: ok_bb,
                        else_block: panic_bb,
                    });

                self.current_block = panic_bb;
                let msg_local = self.new_local(Ty::String);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(msg_local),
                    Rvalue::Constant(Constant::String(if is_result {
                        "Attempted to force-unwrap an error Result".to_string()
                    } else {
                        "Attempted to force-unwrap a null optional".to_string()
                    })),
                ));
                let void_local = self.new_local(Ty::Never);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(void_local),
                    Rvalue::BuiltinCall("pace_panic_str".to_string(), vec![msg_local]),
                ));
                self.blocks[self.current_block.0 as usize].terminator =
                    Some(Terminator::Goto(merge_bb));

                self.current_block = ok_bb;
                let out_local = self.new_local(val_ty);
                let ok_rval = if is_result {
                    Rvalue::ResultOk(inner_local)
                } else {
                    Rvalue::Use(inner_local)
                };
                self.push_stmt(Statement::Assign(Lvalue::Local(out_local), ok_rval));
                self.retain_if_rc(out_local);
                self.blocks[self.current_block.0 as usize].terminator =
                    Some(Terminator::Goto(merge_bb));

                self.current_block = merge_bb;
                out_local
            }
            Expr::Catch {
                expr,
                err_binding,
                body,
                ..
            } => {
                let lhs = self.build_expr(expr);
                let lhs_ty = self.locals[lhs.0 as usize].clone();
                let (inner_ty, err_ty_opt, is_result, cond_rval) = match lhs_ty {
                    Ty::Result(ok_ty, err_ty) => (*ok_ty, Some(*err_ty), true, Rvalue::ResultIsOk(lhs)),
                    Ty::Optional(inner) => (*inner, None, false, Rvalue::OptionIsSome(lhs)),
                    _ => return lhs,
                };
                let cond = self.new_local(Ty::Bool);
                self.push_stmt(Statement::Assign(Lvalue::Local(cond), cond_rval));

                let ok_bb = self.new_block();
                let catch_bb = self.new_block();
                let merge_bb = self.new_block();
                let res = self.new_local(inner_ty.clone());
                self.blocks[self.current_block.0 as usize].terminator =
                    Some(Terminator::Branch {
                        cond,
                        then_block: ok_bb,
                        else_block: catch_bb,
                    });

                let outer_scope_idx = self.scope_stack.len().saturating_sub(1);
                self.current_block = catch_bb;
                self.scope_stack.push(Vec::new());
                if let (Some((err_id, _, _)), Some(err_ty)) = (err_binding, err_ty_opt) {
                    let err_local = self.new_local(err_ty.clone());
                    self.hir_to_local.insert(*err_id, err_local);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(err_local),
                        Rvalue::ResultErr(lhs),
                    ));
                    self.retain_if_rc(err_local);
                    if Self::is_rc_ty(&err_ty) {
                        self.register_scope_managed_local(err_local);
                    }
                }

                let assign_catch_val = |this: &mut Self, val_local: Local| {
                    let val_ty = this.locals[val_local.0 as usize].clone();
                    if matches!(val_ty, Ty::Optional(_)) && !matches!(inner_ty, Ty::Optional(_)) {
                        let wrapped = Self::wrap_optional(&inner_ty);
                        this.locals[res.0 as usize] = wrapped.clone();
                        if Self::is_rc_ty(&wrapped) && !this.scope_stack.is_empty() {
                            this.scope_stack[outer_scope_idx].push(res);
                        }
                    }
                    let final_ty = this.locals[res.0 as usize].clone();
                    if val_ty != Ty::Never
                        && final_ty != Ty::Void
                        && this.blocks[this.current_block.0 as usize].terminator.is_none()
                    {
                        let coerced = this.coerce_to_ty(val_local, &final_ty);
                        this.push_stmt(Statement::Assign(
                            Lvalue::Local(res),
                            Rvalue::Use(coerced),
                        ));
                        this.retain_if_rc(res);
                    }
                };

                match body {
                    pace_hir::CatchBody::Expr(fallback) => {
                        let fb = self.build_expr(fallback);
                        assign_catch_val(self, fb);
                    }
                    pace_hir::CatchBody::Block(block) => {
                        if !block.statements.is_empty() {
                            let last_idx = block.statements.len() - 1;
                            for stmt in &block.statements[..last_idx] {
                                if self.build_stmt(stmt) {
                                    break;
                                }
                            }
                            if self.blocks[self.current_block.0 as usize]
                                .terminator
                                .is_none()
                            {
                                if let pace_hir::Stmt::ExprStmt(tail_expr, _) =
                                    &block.statements[last_idx]
                                {
                                    let tail = self.build_expr(tail_expr);
                                    assign_catch_val(self, tail);
                                } else {
                                    self.build_stmt(&block.statements[last_idx]);
                                }
                            }
                        }
                    }
                }

                let catch_locals = self.scope_stack.pop().unwrap();
                if self.blocks[self.current_block.0 as usize]
                    .terminator
                    .is_none()
                {
                    for l in catch_locals.into_iter().rev() {
                        self.push_stmt(Statement::Release(Lvalue::Local(l)));
                    }
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(merge_bb));
                }

                self.current_block = ok_bb;
                let final_ty = self.locals[res.0 as usize].clone();
                if final_ty != Ty::Void {
                    if is_result {
                        let ok_val = self.new_local(inner_ty.clone());
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(ok_val),
                            Rvalue::ResultOk(lhs),
                        ));
                        let coerced = if final_ty != inner_ty {
                            self.coerce_to_ty(ok_val, &final_ty)
                        } else {
                            ok_val
                        };
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(res),
                            Rvalue::Use(coerced),
                        ));
                        self.retain_if_rc(res);
                    } else if final_ty != inner_ty {
                        let unwrapped = self.new_local(inner_ty.clone());
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(unwrapped),
                            Rvalue::Use(lhs),
                        ));
                        let coerced = self.coerce_to_ty(unwrapped, &final_ty);
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(res),
                            Rvalue::Use(coerced),
                        ));
                        self.retain_if_rc(res);
                    } else {
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(res),
                            Rvalue::Use(lhs),
                        ));
                        self.retain_if_rc(res);
                    }
                }
                self.blocks[self.current_block.0 as usize].terminator =
                    Some(Terminator::Goto(merge_bb));

                self.current_block = merge_bb;
                res
            }
            Expr::ListLiteral(elements, _) => {
                let (has_expected, elem_ty) =
                    if let Some(Ty::List(inner)) = &self.current_expected_ty {
                        (true, *inner.clone())
                    } else {
                        (false, Ty::Int)
                    };
                let cap_val = elements.len().max(4);
                let cap_local = self.new_local(Ty::Int);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(cap_local),
                    Rvalue::Constant(Constant::Int(cap_val.to_string())),
                ));
                let mut elem_locals = Vec::new();
                for elem in elements {
                    let prev = self.current_expected_ty.take();
                    self.current_expected_ty = Some(elem_ty.clone());
                    let el = self.build_expr(elem);
                    self.current_expected_ty = prev;
                    elem_locals.push(el);
                }
                let actual_elem_ty = if has_expected {
                    elem_ty
                } else if !elem_locals.is_empty() {
                    let mut inferred = self.locals[elem_locals[0].0 as usize].clone();
                    for &el in &elem_locals[1..] {
                        let t = &self.locals[el.0 as usize];
                        if matches!(&inferred, Ty::Optional(inner) if **inner == Ty::Void)
                            && !matches!(t, Ty::Optional(inner) if **inner == Ty::Void)
                        {
                            inferred = match t {
                                Ty::Optional(_) => t.clone(),
                                other => Ty::Optional(Box::new(other.clone())),
                            };
                        } else if matches!(t, Ty::Optional(inner) if **inner == Ty::Void)
                            && !matches!(&inferred, Ty::Optional(_))
                        {
                            inferred = Ty::Optional(Box::new(inferred));
                        }
                    }
                    inferred
                } else {
                    elem_ty
                };
                let list_ty = Ty::List(Box::new(actual_elem_ty.clone()));
                let list_local = self.new_local(list_ty);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(list_local),
                    Rvalue::ListNew(actual_elem_ty.clone(), cap_local),
                ));
                for el in elem_locals {
                    let el = self.coerce_to_ty(el, &actual_elem_ty);
                    let dummy = self.new_local(Ty::Void);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(dummy),
                        Rvalue::BuiltinCall("pace_list_push".to_string(), vec![list_local, el]),
                    ));
                }
                list_local
            }
            Expr::MapLiteral(entries, _) => {
                if entries.is_empty()
                    && let Some(Ty::Set(elem_ty)) = &self.current_expected_ty
                {
                    let ety = (**elem_ty).clone();
                    let set_local = self.new_local(Ty::Set(Box::new(ety.clone())));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(set_local),
                        Rvalue::SetNew(ety),
                    ));
                    return set_local;
                }
                let (has_expected, mut k_ty, mut v_ty) =
                    if let Some(Ty::Map(k, v)) = &self.current_expected_ty {
                        (true, *k.clone(), *v.clone())
                    } else {
                        (false, Ty::String, Ty::Int)
                    };
                let mut evaluated_entries = Vec::new();
                for (k, v) in entries {
                    let prev = self.current_expected_ty.take();
                    self.current_expected_ty = Some(k_ty.clone());
                    let k_local = self.build_expr(k);
                    self.current_expected_ty = Some(v_ty.clone());
                    let v_local = self.build_expr(v);
                    self.current_expected_ty = prev;
                    evaluated_entries.push((k_local, v_local));
                }
                if !has_expected && !evaluated_entries.is_empty() {
                    k_ty = self.locals[evaluated_entries[0].0.0 as usize].clone();
                    v_ty = self.locals[evaluated_entries[0].1.0 as usize].clone();
                    for &(_, vl) in &evaluated_entries[1..] {
                        let t = &self.locals[vl.0 as usize];
                        if matches!(&v_ty, Ty::Optional(inner) if **inner == Ty::Void)
                            && !matches!(t, Ty::Optional(inner) if **inner == Ty::Void)
                        {
                            v_ty = match t {
                                Ty::Optional(_) => t.clone(),
                                other => Ty::Optional(Box::new(other.clone())),
                            };
                        } else if matches!(t, Ty::Optional(inner) if **inner == Ty::Void)
                            && !matches!(&v_ty, Ty::Optional(_))
                        {
                            v_ty = Ty::Optional(Box::new(v_ty));
                        }
                    }
                }
                let map_ty = Ty::Map(Box::new(k_ty.clone()), Box::new(v_ty.clone()));
                let map_local = self.new_local(map_ty);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(map_local),
                    Rvalue::MapNew(k_ty.clone(), v_ty.clone()),
                ));
                for (k_local, v_local) in evaluated_entries {
                    let k_local = self.coerce_to_ty(k_local, &k_ty);
                    let v_local = self.coerce_to_ty(v_local, &v_ty);
                    let dummy = self.new_local(Ty::Void);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(dummy),
                        Rvalue::MapSet(map_local, k_local, v_local),
                    ));
                }
                map_local
            }
            Expr::SetLiteral(elements, _) => {
                let (has_expected, mut elem_ty) =
                    if let Some(Ty::Set(inner)) = &self.current_expected_ty {
                        (true, (**inner).clone())
                    } else {
                        (false, Ty::Int)
                    };
                let mut eval_elems = Vec::new();
                for e in elements {
                    let prev = self.current_expected_ty.take();
                    if has_expected {
                        self.current_expected_ty = Some(elem_ty.clone());
                    }
                    let l = self.build_expr(e);
                    self.current_expected_ty = prev;
                    eval_elems.push(l);
                }
                if !has_expected && !eval_elems.is_empty() {
                    elem_ty = self.locals[eval_elems[0].0 as usize].clone();
                }
                let set_local = self.new_local(Ty::Set(Box::new(elem_ty.clone())));
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(set_local),
                    Rvalue::SetNew(elem_ty.clone()),
                ));
                let add_fn = match elem_ty {
                    Ty::String => "pace_set_add_str",
                    Ty::Float => "pace_set_add_float",
                    _ => "pace_set_add_int",
                };
                for el in eval_elems {
                    let el_coerced = self.coerce_to_ty(el, &elem_ty);
                    let dummy = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(dummy),
                        Rvalue::BuiltinCall(add_fn.to_string(), vec![set_local, el_coerced]),
                    ));
                }
                set_local
            }
            Expr::Index { target, index, span: _ } => {
                let obj_local = self.build_expr(target);
                let obj_ty = self.locals[obj_local.0 as usize].clone();
                if let Ty::Optional(inner_ty) = obj_ty {
                    return self.build_optional_index(obj_local, *inner_ty, index);
                }
                self.build_index_on_local(obj_local, obj_ty, index)
            }
            Expr::OptionalIndex { target, index, span: _ } => {
                let obj_local = self.build_expr(target);
                let obj_ty = self.locals[obj_local.0 as usize].clone();
                if let Ty::Optional(inner_ty) = obj_ty {
                    self.build_optional_index(obj_local, *inner_ty, index)
                } else {
                    self.build_index_on_local(obj_local, obj_ty, index)
                }
            }
        }
    }

    pub(crate) fn build_global_read(&mut self, global_name: String, ty: Ty) -> Local {
        let temp = self.new_local(ty);
        self.push_stmt(Statement::Assign(
            Lvalue::Local(temp),
            Rvalue::GlobalRead(global_name),
        ));
        self.retain_if_rc(temp);
        temp
    }

    pub(crate) fn emit_global_write(
        &mut self,
        global_name: String,
        target_ty: &Ty,
        rval_local: Local,
    ) -> Local {
        let store_local = if &self.locals[rval_local.0 as usize] != target_ty {
            let coerced = self.new_local(target_ty.clone());
            self.push_stmt(Statement::Assign(
                Lvalue::Local(coerced),
                Rvalue::Use(rval_local),
            ));
            self.retain_if_rc(coerced);
            coerced
        } else {
            rval_local
        };
        if Self::is_owned_field_rc_ty(target_ty) {
            self.push_stmt(Statement::Retain(Lvalue::Local(store_local)));
        }
        self.push_stmt(Statement::GlobalWrite(global_name, store_local));
        store_local
    }

    fn wrap_optional(ty: &Ty) -> Ty {
        if matches!(ty, Ty::Optional(_)) {
            ty.clone()
        } else {
            Ty::Optional(Box::new(ty.clone()))
        }
    }

    fn coerce_to_ty(&mut self, local: Local, target_ty: &Ty) -> Local {
        if &self.locals[local.0 as usize] != target_ty {
            let coerced = self.new_local(target_ty.clone());
            self.push_stmt(Statement::Assign(
                Lvalue::Local(coerced),
                Rvalue::Use(local),
            ));
            self.retain_if_rc(coerced);
            coerced
        } else {
            local
        }
    }

    fn coerce_optional_args(&mut self, param_tys: &[Ty], arg_locals: &mut [Local]) {
        for (i, pty) in param_tys.iter().enumerate() {
            if i < arg_locals.len()
                && matches!(pty, Ty::Optional(_))
                && self.locals[arg_locals[i].0 as usize] != *pty
            {
                let coerced = self.new_local(pty.clone());
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(coerced),
                    Rvalue::Use(arg_locals[i]),
                ));
                arg_locals[i] = coerced;
            }
        }
    }

    fn infer_closure_block_ret_ty(fn_builder: &MirBuilder) -> Ty {
        let mut inferred: Option<Ty> = None;
        for block in &fn_builder.blocks {
            if let Some(Terminator::Return(local)) = &block.terminator {
                let arm_ty = fn_builder.locals[local.0 as usize].clone();
                inferred = Some(match inferred {
                    None => arm_ty,
                    Some(prev) if prev == arm_ty => prev,
                    Some(Ty::Optional(inner)) if *inner == Ty::Void => match arm_ty {
                        Ty::Optional(_) => arm_ty,
                        other => Ty::Optional(Box::new(other)),
                    },
                    Some(prev)
                        if matches!(&arm_ty, Ty::Optional(inner) if **inner == Ty::Void) =>
                    {
                        match prev {
                            Ty::Optional(_) => prev,
                            other => Ty::Optional(Box::new(other)),
                        }
                    }
                    Some(prev) => prev,
                });
            }
        }
        inferred.unwrap_or(Ty::Void)
    }

    fn build_ordered_call_args(
        &mut self,
        args: &[pace_hir::HirCallArg],
        expected_names: Option<&[String]>,
        expected_tys: &[Ty],
    ) -> Vec<Local> {
        let has_named = args.iter().any(|a| a.label.is_some());
        if !has_named || expected_names.is_none() {
            let mut built = Vec::with_capacity(args.len());
            for (i, pace_hir::HirCallArg { expr: arg, .. }) in args.iter().enumerate() {
                let prev = self.current_expected_ty.take();
                self.current_expected_ty = expected_tys.get(i).cloned();
                let mut l = self.build_expr(arg);
                self.current_expected_ty = prev;
                if let Some(exp_ty) = expected_tys.get(i) {
                    l = self.coerce_to_ty(l, exp_ty);
                }
                built.push(l);
            }
            return built;
        }

        let names = expected_names.unwrap();
        let slot_count = names.len().max(expected_tys.len());
        let mut slots: Vec<Option<Local>> = vec![None; slot_count];
        let mut pos_idx = 0usize;

        for pace_hir::HirCallArg { label, expr: arg } in args {
            let slot = if let Some(lbl) = label {
                names.iter().position(|n| n == lbl)
            } else {
                let idx = pos_idx;
                pos_idx += 1;
                (idx < slot_count).then_some(idx)
            };
            if let Some(s) = slot {
                let prev = self.current_expected_ty.take();
                self.current_expected_ty = expected_tys.get(s).cloned();
                let mut l = self.build_expr(arg);
                self.current_expected_ty = prev;
                if let Some(exp_ty) = expected_tys.get(s) {
                    l = self.coerce_to_ty(l, exp_ty);
                }
                slots[s] = Some(l);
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

    fn build_index_on_local(&mut self, obj_local: Local, obj_ty: Ty, index: &Expr) -> Local {
        let idx_local = self.build_expr(index);
        match obj_ty {
            Ty::List(elem_ty) => {
                let temp = self.new_local(*elem_ty);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::ListGet(obj_local, idx_local),
                ));
                self.retain_if_rc(temp);
                temp
            }
            Ty::Map(_, val_ty) => {
                let temp = self.new_local(Self::wrap_optional(&val_ty));
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::MapGet(obj_local, idx_local),
                ));
                self.retain_if_rc(temp);
                temp
            }
            other => {
                eprintln!("ICE: Indexing non-collection type {:?}", other);
                self.new_local(Ty::Int)
            }
        }
    }

    fn build_optional_index(&mut self, opt_local: Local, inner_ty: Ty, index: &Expr) -> Local {
        let elem_ty = match &inner_ty {
            Ty::List(e) => (**e).clone(),
            Ty::Map(_, v) => (**v).clone(),
            _ => Ty::Int,
        };
        let res_ty = Self::wrap_optional(&elem_ty);
        let cond = self.new_local(Ty::Bool);
        self.push_stmt(Statement::Assign(
            Lvalue::Local(cond),
            Rvalue::OptionIsSome(opt_local),
        ));
        let res = self.new_local(res_ty.clone());
        let then_bb = self.new_block();
        let else_bb = self.new_block();
        let merge_bb = self.new_block();
        self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Branch {
            cond,
            then_block: then_bb,
            else_block: else_bb,
        });

        self.current_block = then_bb;
        let unwrapped = self.new_local(inner_ty.clone());
        self.push_stmt(Statement::Assign(
            Lvalue::Local(unwrapped),
            Rvalue::Use(opt_local),
        ));
        self.retain_if_rc(unwrapped);
        let val = self.build_index_on_local(unwrapped, inner_ty, index);
        let val_coerced = self.coerce_to_ty(val, &res_ty);
        self.push_stmt(Statement::Assign(
            Lvalue::Local(res),
            Rvalue::Use(val_coerced),
        ));
        self.retain_if_rc(res);
        self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Goto(merge_bb));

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
        self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Goto(merge_bb));

        self.current_block = merge_bb;
        res
    }

    fn build_optional_member(
        &mut self,
        opt_local: Local,
        inner_ty: Ty,
        member: &pace_span::Symbol,
    ) -> Local {
        let cond = self.new_local(Ty::Bool);
        self.push_stmt(Statement::Assign(
            Lvalue::Local(cond),
            Rvalue::OptionIsSome(opt_local),
        ));
        let placeholder_ty = Ty::Optional(Box::new(Ty::Void));
        let res = self.new_local(placeholder_ty);
        let then_bb = self.new_block();
        let else_bb = self.new_block();
        let merge_bb = self.new_block();
        self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Branch {
            cond,
            then_block: then_bb,
            else_block: else_bb,
        });

        self.current_block = then_bb;
        let unwrapped = self.new_local(inner_ty.clone());
        self.push_stmt(Statement::Assign(
            Lvalue::Local(unwrapped),
            Rvalue::Use(opt_local),
        ));
        self.retain_if_rc(unwrapped);
        let val = self.build_member_on_local(unwrapped, inner_ty, member);
        let val_ty = self.locals[val.0 as usize].clone();
        let res_ty = Self::wrap_optional(&val_ty);
        self.locals[res.0 as usize] = res_ty.clone();
        if Self::is_rc_ty(&res_ty) {
            self.register_scope_managed_local(res);
        }
        let val_coerced = self.coerce_to_ty(val, &res_ty);
        self.push_stmt(Statement::Assign(
            Lvalue::Local(res),
            Rvalue::Use(val_coerced),
        ));
        self.retain_if_rc(res);
        self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Goto(merge_bb));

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
        self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Goto(merge_bb));

        self.current_block = merge_bb;
        res
    }

    fn build_optional_method_call(
        &mut self,
        opt_local: Local,
        inner_ty: Ty,
        member: &pace_span::Symbol,
        args: &[pace_hir::HirCallArg],
    ) -> Local {
        let cond = self.new_local(Ty::Bool);
        self.push_stmt(Statement::Assign(
            Lvalue::Local(cond),
            Rvalue::OptionIsSome(opt_local),
        ));
        let placeholder_ty = Ty::Optional(Box::new(Ty::Void));
        let res = self.new_local(placeholder_ty);
        let then_bb = self.new_block();
        let else_bb = self.new_block();
        let merge_bb = self.new_block();
        self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Branch {
            cond,
            then_block: then_bb,
            else_block: else_bb,
        });

        self.current_block = then_bb;
        let unwrapped = self.new_local(inner_ty.clone());
        self.push_stmt(Statement::Assign(
            Lvalue::Local(unwrapped),
            Rvalue::Use(opt_local),
        ));
        self.retain_if_rc(unwrapped);
        let call_val = self.build_instance_method_on_local(unwrapped, inner_ty, member, args);
        let call_ty = self.locals[call_val.0 as usize].clone();
        if matches!(call_ty, Ty::Void | Ty::Never) {
            self.locals[res.0 as usize] = Ty::Void;
        } else {
            let res_ty = Self::wrap_optional(&call_ty);
            self.locals[res.0 as usize] = res_ty.clone();
            if Self::is_rc_ty(&res_ty) {
                self.register_scope_managed_local(res);
            }
            let coerced = self.coerce_to_ty(call_val, &res_ty);
            self.push_stmt(Statement::Assign(
                Lvalue::Local(res),
                Rvalue::Use(coerced),
            ));
            self.retain_if_rc(res);
        }
        self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Goto(merge_bb));

        self.current_block = else_bb;
        if !matches!(self.locals[res.0 as usize], Ty::Void) {
            let null_local = self.new_local(Ty::Optional(Box::new(Ty::Void)));
            self.push_stmt(Statement::Assign(
                Lvalue::Local(null_local),
                Rvalue::Constant(Constant::Int("0".to_string())),
            ));
            self.push_stmt(Statement::Assign(
                Lvalue::Local(res),
                Rvalue::Use(null_local),
            ));
        }
        self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Goto(merge_bb));

        self.current_block = merge_bb;
        res
    }

    fn build_instance_method_on_local(
        &mut self,
        obj_local: Local,
        obj_ty: Ty,
        member: &pace_span::Symbol,
        args: &[pace_hir::HirCallArg],
    ) -> Local {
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
        match &obj_ty {
            Ty::String => {
                let (fn_name, ret_ty) = match member.as_str() {
                    "len" => ("pace_string_len", Ty::Int),
                    "contains" => ("pace_string_contains", Ty::Bool),
                    "startsWith" => ("pace_string_starts_with", Ty::Bool),
                    "endsWith" => ("pace_string_ends_with", Ty::Bool),
                    "indexOf" => ("pace_string_index_of", Ty::Int),
                    "trim" => ("pace_string_trim", Ty::String),
                    "slice" => ("pace_string_slice", Ty::String),
                    "replace" => ("pace_string_replace", Ty::String),
                    "toLower" => ("pace_string_to_lower", Ty::String),
                    "toUpper" => ("pace_string_to_upper", Ty::String),
                    "split" => ("pace_string_split", Ty::List(Box::new(Ty::String))),
                    "toInt" => ("pace_string_to_int", Ty::Result(Box::new(Ty::Int), Box::new(Ty::String))),
                    "toFloat" => ("pace_string_to_float", Ty::Result(Box::new(Ty::Float), Box::new(Ty::String))),
                    "charAt" => ("pace_string_char_at", Ty::Optional(Box::new(Ty::String))),
                    "chars" => ("pace_string_chars", Ty::List(Box::new(Ty::String))),
                    _ => ("", Ty::Void),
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
                temp
            }
            Ty::List(_) if member == "len" => {
                let temp = self.new_local(Ty::Int);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::BuiltinCall("pace_list_len".to_string(), vec![obj_local]),
                ));
                temp
            }
            Ty::Map(_, _) if member == "len" => {
                let temp = self.new_local(Ty::Int);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::BuiltinCall("pace_map_len".to_string(), vec![obj_local]),
                ));
                temp
            }
            Ty::Set(_) if member == "len" => {
                let temp = self.new_local(Ty::Int);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::BuiltinCall("pace_set_len".to_string(), vec![obj_local]),
                ));
                temp
            }
            Ty::StringBuilder if member == "len" => {
                let temp = self.new_local(Ty::Int);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::BuiltinCall("pace_sb_len".to_string(), vec![obj_local]),
                ));
                temp
            }
            Ty::Struct(id) | Ty::Class(id) | Ty::Actor(id) => {
                let id = *id;
                let mut curr_id = Some(id);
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
                if let Some(global_name) = resolved_method_name {
                    let method_param_tys = match self.methods_env.get(&global_name) {
                        Some(Ty::Function(ptys, _)) if !ptys.is_empty() => ptys[1..].to_vec(),
                        _ => Vec::new(),
                    };
                    let method_param_names = self.fn_param_names.get(&global_name).map(|ns| {
                        if ns.first().map(|s| s.as_str()) == Some("self") {
                            ns[1..].to_vec()
                        } else {
                            ns.clone()
                        }
                    });
                    let ordered_args = self.build_ordered_call_args(
                        args,
                        method_param_names.as_deref(),
                        &method_param_tys,
                    );
                    let mut new_arg_locals = vec![obj_local];
                    new_arg_locals.extend(ordered_args);
                    let ret_ty = match self.methods_env.get(&global_name) {
                        Some(Ty::Function(_, ret)) => *ret.clone(),
                        _ => Ty::Int,
                    };
                    if matches!(obj_ty, Ty::Class(_))
                        && let Some(vtable) = self.class_vtables.get(&id)
                        && let Some(vtable_idx) = vtable.iter().position(|v| v.name == *member)
                    {
                        let temp = self.new_local(ret_ty);
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(temp),
                            Rvalue::VirtualCall(vtable_idx, obj_local, new_arg_locals[1..].to_vec()),
                        ));
                        return temp;
                    }
                    let temp = self.new_local(ret_ty);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::GlobalCall(global_name, new_arg_locals),
                    ));
                    temp
                } else {
                    self.new_local(Ty::Void)
                }
            }
            _ => self.new_local(Ty::Void),
        }
    }

    fn build_member_on_local(
        &mut self,
        obj_local: Local,
        obj_ty: Ty,
        member: &pace_span::Symbol,
    ) -> Local {
        let len_fn = match &obj_ty {
            Ty::List(_) => Some("pace_list_len"),
            Ty::String => Some("pace_string_len"),
            Ty::StringBuilder => Some("pace_sb_len"),
            Ty::Map(_, _) => Some("pace_map_len"),
            Ty::Set(_) => Some("pace_set_len"),
            _ => None,
        };
        if let Some(fn_name) = len_fn {
            if member == "len" {
                let len_local = self.new_local(Ty::Int);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(len_local),
                    Rvalue::BuiltinCall(fn_name.to_string(), vec![obj_local]),
                ));
                return len_local;
            }
            if member == "isEmpty" || member == "isNotEmpty" {
                return self.build_is_empty(fn_name, obj_local, member == "isEmpty");
            }
        }
        if let Ty::List(elem_ty) = &obj_ty
            && (member == "first" || member == "last")
        {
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
            let cond = self.new_local(Ty::Bool);
            self.push_stmt(Statement::Assign(
                Lvalue::Local(cond),
                Rvalue::BinaryOp(pace_ast::BinaryOp::Gt, len_local, zero),
            ));
            let res = self.new_local(Self::wrap_optional(elem_ty));
            let then_bb = self.new_block();
            let else_bb = self.new_block();
            let merge_bb = self.new_block();
            self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Branch {
                cond,
                then_block: then_bb,
                else_block: else_bb,
            });
            self.current_block = then_bb;
            let idx = if member == "first" {
                zero
            } else {
                let one = self.new_local(Ty::Int);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(one),
                    Rvalue::Constant(Constant::Int("1".to_string())),
                ));
                let last_idx = self.new_local(Ty::Int);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(last_idx),
                    Rvalue::BinaryOp(pace_ast::BinaryOp::Sub, len_local, one),
                ));
                last_idx
            };
            self.push_stmt(Statement::Assign(
                Lvalue::Local(res),
                Rvalue::ListGet(obj_local, idx),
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
        let field_ty = match obj_ty {
            Ty::Struct(id) => {
                let mut ft = Ty::Int;
                if let Some(fields) = self.struct_defs.get(&id) {
                    for pace_ty::ResolvedField { name: n, ty: t, .. } in fields {
                        if n == member {
                            ft = t.clone();
                            break;
                        }
                    }
                }
                ft
            }
            Ty::Class(id) | Ty::Actor(id) => {
                let mut ft = Ty::Int;
                if let Some(fields) = self.class_defs.get(&id) {
                    for pace_ty::ResolvedField { name: n, ty: t, .. } in fields {
                        if n == member {
                            ft = t.clone();
                            break;
                        }
                    }
                }
                ft
            }
            Ty::Enum(id) => {
                let mut ft = Ty::Int;
                if let Some(variants) = self.enum_defs.get(&id) {
                    for v in variants {
                        if v.name == *member {
                            ft = Ty::Enum(id);
                            break;
                        }
                    }
                }
                ft
            }
            _ => Ty::Int,
        };

        let temp = self.new_local(field_ty);
        self.push_stmt(Statement::Assign(
            Lvalue::Local(temp),
            Rvalue::FieldAccess(obj_local, member.to_string()),
        ));
        self.retain_if_rc(temp);
        temp
    }

    fn build_match_pattern_cond(
        &mut self,
        subject_local: Local,
        subject_ty: &Ty,
        pattern: &pace_hir::Pattern,
        tag_local: Option<Local>,
    ) -> Option<Local> {
        match pattern {
            pace_hir::Pattern::CatchAll(_) => None,
            pace_hir::Pattern::Ident(_, name, _) => {
                if let Ty::Enum(enum_id) = subject_ty
                    && let Some(variants) = self.enum_defs.get(enum_id)
                    && let Some(tag) = variants.iter().position(|v| v.name == *name)
                    && let Some(tl) = tag_local
                {
                    let c = self.new_local(Ty::Int);
                    let cond = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(c),
                        Rvalue::Constant(Constant::Int(tag.to_string())),
                    ));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(cond),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::EqEq, tl, c),
                    ));
                    Some(cond)
                } else if matches!(subject_ty, Ty::Optional(_)) {
                    let cond = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(cond),
                        Rvalue::OptionIsSome(subject_local),
                    ));
                    Some(cond)
                } else {
                    None
                }
            }
            pace_hir::Pattern::Null(_) => {
                let is_some = self.new_local(Ty::Bool);
                let is_null = self.new_local(Ty::Bool);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(is_some),
                    Rvalue::OptionIsSome(subject_local),
                ));
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(is_null),
                    Rvalue::UnaryOp(pace_ast::UnaryOp::Not, is_some),
                ));
                Some(is_null)
            }
            pace_hir::Pattern::BoolLiteral(b, _) => {
                let c = self.new_local(Ty::Bool);
                let cond = self.new_local(Ty::Bool);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(c),
                    Rvalue::Constant(Constant::Bool(*b)),
                ));
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(cond),
                    Rvalue::BinaryOp(pace_ast::BinaryOp::EqEq, subject_local, c),
                ));
                Some(cond)
            }
            pace_hir::Pattern::IntLiteral(v, _) => {
                if let Ty::Optional(_) = subject_ty {
                    let is_some = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(is_some),
                        Rvalue::OptionIsSome(subject_local),
                    ));
                    let unwrapped = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(unwrapped),
                        Rvalue::Use(subject_local),
                    ));
                    let c = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(c),
                        Rvalue::Constant(Constant::Int(v.clone())),
                    ));
                    let eq = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(eq),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::EqEq, unwrapped, c),
                    ));
                    let cond = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(cond),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::And, is_some, eq),
                    ));
                    Some(cond)
                } else {
                    let c = self.new_local(Ty::Int);
                    let cond = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(c),
                        Rvalue::Constant(Constant::Int(v.clone())),
                    ));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(cond),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::EqEq, subject_local, c),
                    ));
                    Some(cond)
                }
            }
            pace_hir::Pattern::StringLiteral(s, _) => {
                let c = self.new_local(Ty::String);
                let cond = self.new_local(Ty::Bool);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(c),
                    Rvalue::Constant(Constant::String(s.clone())),
                ));
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(cond),
                    Rvalue::BinaryOp(pace_ast::BinaryOp::EqEq, subject_local, c),
                ));
                Some(cond)
            }
            pace_hir::Pattern::Variant { name, .. } => {
                if matches!(subject_ty, Ty::Result(_, _)) {
                    let is_ok = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(is_ok),
                        Rvalue::ResultIsOk(subject_local),
                    ));
                    if name.as_str() == "ok" {
                        Some(is_ok)
                    } else {
                        let is_err = self.new_local(Ty::Bool);
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(is_err),
                            Rvalue::UnaryOp(pace_ast::UnaryOp::Not, is_ok),
                        ));
                        Some(is_err)
                    }
                } else if let Ty::Enum(enum_id) = subject_ty
                    && let Some(variants) = self.enum_defs.get(enum_id)
                    && let Some(tag) = variants.iter().position(|v| v.name == *name)
                    && let Some(tl) = tag_local
                {
                    let c = self.new_local(Ty::Int);
                    let cond = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(c),
                        Rvalue::Constant(Constant::Int(tag.to_string())),
                    ));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(cond),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::EqEq, tl, c),
                    ));
                    Some(cond)
                } else {
                    None
                }
            }
            pace_hir::Pattern::Or(pats, _) => {
                let mut acc: Option<Local> = None;
                for p in pats {
                    let sub = self.build_match_pattern_cond(subject_local, subject_ty, p, tag_local)?;
                    acc = Some(match acc {
                        None => sub,
                        Some(prev) => {
                            let combined = self.new_local(Ty::Bool);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(combined),
                                Rvalue::BinaryOp(pace_ast::BinaryOp::Or, prev, sub),
                            ));
                            combined
                        }
                    });
                }
                acc
            }
        }
    }

    fn bind_match_pattern_vars(
        &mut self,
        subject_local: Local,
        subject_ty: &Ty,
        pattern: &pace_hir::Pattern,
    ) {
        match pattern {
            pace_hir::Pattern::Ident(id, name, _) => {
                let is_enum_variant = if let Ty::Enum(enum_id) = subject_ty
                    && let Some(variants) = self.enum_defs.get(enum_id)
                {
                    variants.iter().any(|v| v.name == *name)
                } else {
                    false
                };
                if !is_enum_variant {
                    let bind_ty = if let Ty::Optional(inner) = subject_ty {
                        (**inner).clone()
                    } else {
                        subject_ty.clone()
                    };
                    let f_local = self.new_local(bind_ty);
                    self.hir_to_local.insert(*id, f_local);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(f_local),
                        Rvalue::Use(subject_local),
                    ));
                    self.retain_if_rc(f_local);
                }
            }
            pace_hir::Pattern::Variant {
                name,
                fields: Some(pfields),
                ..
            } => {
                if let Ty::Result(ok_ty, err_ty) = subject_ty {
                    if !pfields.is_empty() {
                        let (pf_id, _, _) = pfields[0];
                        let (fty, rval) = if name.as_str() == "ok" {
                            ((**ok_ty).clone(), Rvalue::ResultOk(subject_local))
                        } else {
                            ((**err_ty).clone(), Rvalue::ResultErr(subject_local))
                        };
                        let f_local = self.new_local(fty);
                        self.hir_to_local.insert(pf_id, f_local);
                        self.push_stmt(Statement::Assign(Lvalue::Local(f_local), rval));
                        self.retain_if_rc(f_local);
                    }
                } else if let Ty::Enum(enum_id) = subject_ty
                    && let Some(variants) = self.enum_defs.get(enum_id)
                    && let Some(v) = variants.iter().find(|v| v.name == *name)
                    && let Some(vfields) = &v.fields
                {
                    for (i, (pf_id, _, _)) in pfields.iter().enumerate() {
                        if i < vfields.len() {
                            let fty = self.local_types.get(pf_id).unwrap_or(&Ty::Int).clone();
                            let f_local = self.new_local(fty);
                            self.hir_to_local.insert(*pf_id, f_local);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(f_local),
                                Rvalue::EnumFieldAccess(
                                    subject_local,
                                    name.to_string(),
                                    vfields[i].0.to_string(),
                                ),
                            ));
                            self.retain_if_rc(f_local);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn build_compound_assign(
        &mut self,
        target: &Expr,
        op: pace_ast::BinaryOp,
        value: &Expr,
    ) -> Local {
        match target {
            Expr::Index { target: arr, index, .. } => {
                let arr_local = self.build_expr(arr);
                let arr_ty = self.locals[arr_local.0 as usize].clone();
                let idx_local = self.build_expr(index);
                match arr_ty {
                    Ty::List(elem_ty) => {
                        let cur = self.new_local((*elem_ty).clone());
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(cur),
                            Rvalue::ListGet(arr_local, idx_local),
                        ));
                        let rhs = self.build_expr(value);
                        let new_val = self.new_local((*elem_ty).clone());
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(new_val),
                            Rvalue::BinaryOp(op, cur, rhs),
                        ));
                        let dummy = self.new_local(Ty::Void);
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(dummy),
                            Rvalue::ListSet(arr_local, idx_local, new_val),
                        ));
                        new_val
                    }
                    Ty::Map(_, v_ty) => {
                        let cur = self.new_local((*v_ty).clone());
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(cur),
                            Rvalue::MapGet(arr_local, idx_local),
                        ));
                        let rhs = self.build_expr(value);
                        let new_val = self.new_local((*v_ty).clone());
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(new_val),
                            Rvalue::BinaryOp(op, cur, rhs),
                        ));
                        let dummy = self.new_local(Ty::Void);
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(dummy),
                            Rvalue::MapSet(arr_local, idx_local, new_val),
                        ));
                        new_val
                    }
                    _ => self.build_expr(value),
                }
            }
            Expr::MemberAccess { object, member, .. } => {
                if let Expr::Ident(id, _, _, _) = &**object
                    && let Some(mangled) = self.resolved_global_names.get(id)
                    && self.named_types.values().any(|(tid, _)| tid == id)
                {
                    let static_name = format!("{}_{}", mangled, member);
                    let static_ty = self
                        .static_fields_env
                        .get(&static_name)
                        .cloned()
                        .unwrap_or(Ty::Int);
                    let cur = self.build_global_read(static_name.clone(), static_ty.clone());
                    let rhs = self.build_expr(value);
                    let new_val = self.new_local(static_ty.clone());
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(new_val),
                        Rvalue::BinaryOp(op, cur, rhs),
                    ));
                    return self.emit_global_write(static_name, &static_ty, new_val);
                }
                let obj_local = self.build_expr(object);
                let obj_ty = self.locals[obj_local.0 as usize].clone();
                let mut field_ty = Ty::Int;
                if let Ty::Struct(id) | Ty::Class(id) | Ty::Actor(id) = obj_ty {
                    let defs = if matches!(obj_ty, Ty::Struct(_)) {
                        self.struct_defs.get(&id)
                    } else {
                        self.class_defs.get(&id)
                    };
                    if let Some(fields) = defs
                        && let Some(f) = fields.iter().find(|f| f.name == member.as_str())
                    {
                        field_ty = f.ty.clone();
                    }
                }
                let lval = Lvalue::FieldAccess(obj_local, member.to_string());
                let cur = self.new_local(field_ty.clone());
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(cur),
                    Rvalue::FieldAccess(obj_local, member.to_string()),
                ));
                let rhs = self.build_expr(value);
                let new_val = self.new_local(field_ty.clone());
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(new_val),
                    Rvalue::BinaryOp(op, cur, rhs),
                ));
                if Self::is_rc_ty(&field_ty) {
                    self.push_stmt(Statement::Retain(Lvalue::Local(new_val)));
                    self.push_stmt(Statement::Release(lval.clone()));
                }
                self.push_stmt(Statement::Assign(lval, Rvalue::Use(new_val)));
                new_val
            }
            Expr::Ident(id, name, _, _) => {
                if let Some((cell_local, var_ty)) = self.boxed_var_cells.get(id).cloned() {
                    let cur = self.new_local(var_ty.clone());
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(cur),
                        Rvalue::BoxGet(cell_local, var_ty.clone()),
                    ));
                    let rhs = self.build_expr(value);
                    let new_val = self.new_local(var_ty.clone());
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(new_val),
                        Rvalue::BinaryOp(op, cur, rhs),
                    ));
                    if Self::is_rc_ty(&var_ty) {
                        self.push_stmt(Statement::Retain(Lvalue::Local(new_val)));
                    }
                    self.push_stmt(Statement::BoxSet(cell_local, new_val));
                    return new_val;
                }
                if let Some(&local) = self.hir_to_local.get(id) {
                    let ty = self.locals[local.0 as usize].clone();
                    let rhs = self.build_expr(value);
                    let new_val = self.new_local(ty.clone());
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(new_val),
                        Rvalue::BinaryOp(op, local, rhs),
                    ));
                    if Self::is_rc_ty(&ty) {
                        self.push_stmt(Statement::Retain(Lvalue::Local(new_val)));
                        self.push_stmt(Statement::Release(Lvalue::Local(local)));
                    }
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(local),
                        Rvalue::Use(new_val),
                    ));
                    return new_val;
                }
                let ty = self
                    .global_env
                    .get(id)
                    .or_else(|| self.local_types.get(id))
                    .cloned()
                    .unwrap_or(Ty::Int);
                let g_name = self
                    .resolved_global_names
                    .get(id)
                    .cloned()
                    .unwrap_or_else(|| name.to_string());
                let cur = self.build_global_read(g_name.clone(), ty.clone());
                let rhs = self.build_expr(value);
                let new_val = self.new_local(ty.clone());
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(new_val),
                    Rvalue::BinaryOp(op, cur, rhs),
                ));
                self.emit_global_write(g_name, &ty, new_val)
            }
            _ => self.build_expr(value),
        }
    }
}
