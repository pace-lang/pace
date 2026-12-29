mod calls;
mod control_flow;
mod members;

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
                    super::MirTypeEnv {
                        struct_defs: self.struct_defs,
                        class_defs: self.class_defs,
                        class_vtables: self.class_vtables,
                        enum_defs: self.enum_defs,
                        global_env: self.global_env,
                        local_types: self.local_types,
                        named_types: self.named_types,
                        static_fields_env: self.static_fields_env,
                        methods_env: self.methods_env,
                        class_parents: self.class_parents,
                        global_functions_env: self.global_functions_env,
                        global_vars_env: self.global_vars_env,
                        resolved_global_names: self.resolved_global_names,
                        trait_methods: self.trait_methods,
                    },
                );
                fn_builder.fn_param_names = self.fn_param_names.clone();
                fn_builder.fn_param_defaults = self.fn_param_defaults.clone();
                fn_builder.narrowed_ident_spans = self.narrowed_ident_spans.clone();
                fn_builder.narrowed_ident_types = self.narrowed_ident_types.clone();
                fn_builder.package_version = self.package_version.clone();
                fn_builder.resolved_type_casts = self.resolved_type_casts.clone();
                fn_builder.resolved_member_methods = self.resolved_member_methods.clone();
                fn_builder.resolved_extension_wrappers = self.resolved_extension_wrappers.clone();
                fn_builder.extern_fn_names = self.extern_fn_names.clone();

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
                        fn_builder
                            .boxed_var_cells
                            .insert(*cap_id, (fn_cell_local, var_ty));
                        fn_builder.closure_env_locals.insert(fn_cell_local);
                        env_layout.push((fn_cell_local, Ty::Optional(Box::new(Ty::Void))));
                    } else if let Some(local) = self.hir_to_local.get(cap_id) {
                        captured_mir_locals.push(*local);
                        let ty = self.locals[local.0 as usize].clone();
                        capture_is_owned.push(self.is_owned_field_rc_ty(&ty));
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
                        let body_local = fn_builder.coerce_if_any(body_local, &ret_ty);
                        let ret_local = fn_builder.new_local(ret_ty.clone());
                        fn_builder.push_stmt(Statement::Assign(
                            Lvalue::Local(ret_local),
                            Rvalue::Use(body_local),
                        ));
                        if fn_builder.has_rc_ownership(&ret_ty) {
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

                let resolved_local =
                    if let Some((cell_local, var_ty)) = self.boxed_var_cells.get(id).cloned() {
                        let temp = self.new_local(var_ty.clone());
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(temp),
                            Rvalue::BoxGet(cell_local, var_ty),
                        ));
                        self.retain_if_rc(temp);
                        temp
                    } else if let Some(l) = self.hir_to_local.get(id) {
                        *l
                    } else if let Some(ty) =
                        self.global_env.get(id).or_else(|| self.local_types.get(id))
                    {
                        let g_name = self
                            .resolved_global_names
                            .get(id)
                            .cloned()
                            .unwrap_or_else(|| name.to_string());
                        self.build_global_read(g_name, ty.clone())
                    } else if name == "PACE_PKG_VERSION" {
                        return self.emit_package_version_const();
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
                    self.retain_if_rc(unwrapped);
                    return unwrapped;
                }
                if let Some(narrowed_ty) = self.narrowed_ident_types.get(span).cloned()
                    && self.locals[resolved_local.0 as usize] == Ty::Any
                {
                    return self.coerce_to_ty(resolved_local, &narrowed_ty);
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
                    self.push_scope();
                    let rhs = self.build_expr(right);
                    if self.blocks[self.current_block.0 as usize]
                        .terminator
                        .is_none()
                    {
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(res_local),
                            Rvalue::Use(rhs),
                        ));
                        self.pop_and_release_scope(true);
                        self.blocks[self.current_block.0 as usize].terminator =
                            Some(Terminator::Goto(merge_bb));
                    } else {
                        self.scope_stack.pop();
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
                    if Self::is_rc_ty(&inner_ty) {
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(res),
                            Rvalue::Constant(Constant::Int("0".to_string())),
                        ));
                    }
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
                        self.retain_if_rc(ok_val);
                        let then_end_bb = self.current_block;

                        self.current_block = else_bb;
                        self.push_scope();
                        let rhs = self.build_expr(right);
                        let rhs_ty = self.locals[rhs.0 as usize].clone();
                        if matches!(rhs_ty, Ty::Optional(_)) && !matches!(inner_ty, Ty::Optional(_))
                        {
                            let wrapped = Self::wrap_optional(&inner_ty);
                            self.locals[res.0 as usize] = wrapped.clone();
                            if self.has_rc_ownership(&wrapped) {
                                self.register_scope_managed_local_at(
                                    res,
                                    self.scope_stack.len().saturating_sub(2),
                                );
                            }
                        }
                        let final_ty = self.locals[res.0 as usize].clone();
                        if rhs_ty != Ty::Never
                            && self.blocks[self.current_block.0 as usize]
                                .terminator
                                .is_none()
                        {
                            let rhs_val = self.coerce_to_ty(rhs, &final_ty);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(res),
                                Rvalue::Use(rhs_val),
                            ));
                            self.retain_if_rc(res);
                        }
                        self.pop_and_release_scope(true);
                        if self.blocks[self.current_block.0 as usize]
                            .terminator
                            .is_none()
                        {
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(merge_bb));
                        }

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
                        self.push_stmt(Statement::Assign(Lvalue::Local(res), Rvalue::Use(lhs)));
                        self.retain_if_rc(res);
                        self.blocks[self.current_block.0 as usize].terminator =
                            Some(Terminator::Goto(merge_bb));

                        self.current_block = else_bb;
                        self.push_scope();
                        let rhs = self.build_expr(right);
                        let rhs_ty = self.locals[rhs.0 as usize].clone();
                        if matches!(rhs_ty, Ty::Optional(_)) && !matches!(inner_ty, Ty::Optional(_))
                        {
                            let wrapped = Self::wrap_optional(&inner_ty);
                            self.locals[res.0 as usize] = wrapped.clone();
                            if self.has_rc_ownership(&wrapped) {
                                self.register_scope_managed_local_at(
                                    res,
                                    self.scope_stack.len().saturating_sub(2),
                                );
                            }
                        }
                        let final_ty = self.locals[res.0 as usize].clone();
                        if rhs_ty != Ty::Never
                            && self.blocks[self.current_block.0 as usize]
                                .terminator
                                .is_none()
                        {
                            let rhs_val = self.coerce_to_ty(rhs, &final_ty);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(res),
                                Rvalue::Use(rhs_val),
                            ));
                            self.retain_if_rc(res);
                        }
                        self.pop_and_release_scope(true);
                        if self.blocks[self.current_block.0 as usize]
                            .terminator
                            .is_none()
                        {
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(merge_bb));
                        }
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
                        | pace_ast::BinaryOp::BitAnd
                        | pace_ast::BinaryOp::BitOr
                        | pace_ast::BinaryOp::BitXor
                        | pace_ast::BinaryOp::Shl
                        | pace_ast::BinaryOp::Shr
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
            Expr::BytesLiteral(bytes, _) => {
                let temp = self.new_local(Ty::Bytes);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::Constant(Constant::Bytes(bytes.clone())),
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
                        match ty {
                            Ty::Struct(nid) | Ty::Class(nid) => {
                                let mut type_name = "";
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
                            }
                            Ty::Enum(enum_id) => {
                                let temp = self.new_local(Ty::Enum(enum_id));
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(temp),
                                    Rvalue::InstantiateEnum(enum_id, member.to_string(), vec![]),
                                ));
                                return temp;
                            }
                            _ => {}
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
            Expr::Call { callee, args, .. } => self.build_call_expr(callee, args),
            Expr::BuiltinCall(name, args, _) => self.build_builtin_call_expr(name, args),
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

                let mut temp_ty = if else_block.is_some() {
                    self.current_expected_ty.clone().unwrap_or(Ty::Void)
                } else {
                    Ty::Void
                };
                let temp = self.new_local(temp_ty.clone());

                let current_bb = self.current_block;
                self.blocks[current_bb.0 as usize].terminator = Some(Terminator::Branch {
                    cond: cond_local,
                    then_block: then_bb,
                    else_block: else_bb,
                });

                let assign_if_branch = |this: &mut Self, temp_ty: &mut Ty, branch_local: Local| -> bool {
                    let branch_ty = this.locals[branch_local.0 as usize].clone();
                    if branch_ty == Ty::Never || branch_ty == Ty::Void {
                        return false;
                    }
                    if *temp_ty == Ty::Void {
                        *temp_ty = branch_ty;
                        this.locals[temp.0 as usize] = temp_ty.clone();
                        if Self::is_rc_ty(temp_ty) {
                            this.register_scope_managed_local_at(
                                temp,
                                this.scope_stack.len().saturating_sub(2),
                            );
                        }
                    } else if matches!(branch_ty, Ty::Optional(ref inner) if **inner == Ty::Void)
                        && !matches!(temp_ty, Ty::Optional(_))
                    {
                        *temp_ty = Ty::Optional(Box::new(temp_ty.clone()));
                        this.locals[temp.0 as usize] = temp_ty.clone();
                    } else if matches!(temp_ty, Ty::Optional(inner) if **inner == Ty::Void)
                        && !matches!(branch_ty, Ty::Optional(_))
                    {
                        *temp_ty = Ty::Optional(Box::new(branch_ty));
                        this.locals[temp.0 as usize] = temp_ty.clone();
                        if Self::is_rc_ty(temp_ty) {
                            this.register_scope_managed_local_at(
                                temp,
                                this.scope_stack.len().saturating_sub(2),
                            );
                        }
                    } else if branch_ty != *temp_ty
                        && this.current_expected_ty.is_none()
                        && !Self::are_if_branch_types_compatible(temp_ty, &branch_ty)
                    {
                        // Statement-position if/else with unrelated branch tail types
                        // (e.g. `rem = Slice(...)` in `then`, `hasMore = false` in `else`).
                        return false;
                    }
                    let coerced = this.coerce_to_ty(branch_local, temp_ty);
                    this.push_stmt(Statement::Assign(Lvalue::Local(temp), Rvalue::Use(coerced)));
                    this.retain_if_rc(temp);
                    true
                };

                self.current_block = then_bb;
                let (then_tail, then_inner) =
                    self.build_block_with_tail(then_block, else_block.is_some());
                let mut then_assigned = false;
                if let Some(tl) = then_tail
                    && self.blocks[self.current_block.0 as usize]
                        .terminator
                        .is_none()
                {
                    let tl_ty = &self.locals[tl.0 as usize];
                    if *tl_ty != Ty::Never && *tl_ty != Ty::Void {
                        then_assigned = assign_if_branch(self, &mut temp_ty, tl);
                    }
                }
                self.pop_and_release_scope(then_inner);
                let then_end_bb = self.current_block;
                let then_reaches_merge = self.blocks[then_end_bb.0 as usize].terminator.is_none();
                if then_reaches_merge {
                    self.blocks[then_end_bb.0 as usize].terminator =
                        Some(Terminator::Goto(merge_bb));
                }

                let mut void_result = false;
                let void_from_then = then_reaches_merge && !then_assigned;
                if void_from_then && temp_ty != Ty::Void {
                    for scope in self.scope_stack.iter_mut().rev() {
                        if let Some(pos) = scope.iter().rposition(|&l| l == temp) {
                            scope.remove(pos);
                            break;
                        }
                    }
                    void_result = true;
                }

                self.current_block = else_bb;
                if let Some(eb) = else_block {
                    let (else_tail, else_inner) = self.build_block_with_tail(eb, !void_from_then);
                    let mut else_assigned = false;
                    if !void_from_then
                        && let Some(el) = else_tail
                        && self.blocks[self.current_block.0 as usize]
                            .terminator
                            .is_none()
                    {
                        let el_ty = &self.locals[el.0 as usize];
                        if *el_ty != Ty::Never && *el_ty != Ty::Void {
                            else_assigned = assign_if_branch(self, &mut temp_ty, el);
                        }
                    }
                    self.pop_and_release_scope(else_inner);
                    let else_reaches_merge = self.blocks[self.current_block.0 as usize]
                        .terminator
                        .is_none();
                    if else_reaches_merge && !else_assigned && temp_ty != Ty::Void {
                        if then_assigned && self.has_rc_ownership(&temp_ty) {
                            self.blocks[then_end_bb.0 as usize]
                                .statements
                                .push(Statement::Release(Lvalue::Local(temp)));
                        }
                        for scope in self.scope_stack.iter_mut().rev() {
                            if let Some(pos) = scope.iter().rposition(|&l| l == temp) {
                                scope.remove(pos);
                                break;
                            }
                        }
                        void_result = true;
                    }
                }
                if self.blocks[self.current_block.0 as usize]
                    .terminator
                    .is_none()
                {
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(merge_bb));
                }

                self.current_block = merge_bb;
                if void_result {
                    self.new_local(Ty::Void)
                } else {
                    temp
                }
            }
            Expr::Unsafe { block, .. } => {
                let (tail, inner) = self.build_block_with_tail(block, true);
                if let Some(tl) = tail {
                    let tl_ty = self.locals[tl.0 as usize].clone();
                    self.retain_if_rc(tl);
                    self.pop_and_release_scope(inner);
                    let res = self.new_local(tl_ty);
                    self.push_stmt(Statement::Assign(Lvalue::Local(res), Rvalue::Use(tl)));
                    res
                } else {
                    self.pop_and_release_scope(inner);
                    self.new_local(Ty::Void)
                }
            }
            Expr::While { cond, body, .. } => {
                let cond_bb = self.new_block();
                let body_bb = self.new_block();
                let merge_bb = self.new_block();

                let current_bb = self.current_block;
                self.blocks[current_bb.0 as usize].terminator = Some(Terminator::Goto(cond_bb));

                self.current_block = cond_bb;
                self.push_scope();
                let cond_local = self.build_expr(cond);
                self.pop_and_release_scope(true);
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

                let assign_match_arm = |this: &mut Self, temp_ty: &mut Ty, arm_local: Local| {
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
                            && let Some(scope) = this.scope_stack.last_mut()
                        {
                            scope.push(temp);
                            this.scope_managed_locals.insert(temp);
                        }
                    }
                    let coerced = this.coerce_to_ty(arm_local, temp_ty);
                    this.push_stmt(Statement::Assign(Lvalue::Local(temp), Rvalue::Use(coerced)));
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
                    if let Some(cond_local) = self.build_match_pattern_cond(
                        subject_local,
                        &subject_ty,
                        &arm.pattern,
                        tag_local,
                    ) {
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
                    self.push_scope();
                    self.bind_match_pattern_vars(subject_local, &subject_ty, &arm.pattern);

                    if let Some(guard) = &arm.guard {
                        let g_local = self.build_expr(guard);
                        let guard_fail_bb = self.new_block();
                        self.blocks[self.current_block.0 as usize].terminator =
                            Some(Terminator::Branch {
                                cond: g_local,
                                then_block: body_bb,
                                else_block: guard_fail_bb,
                            });
                        self.current_block = guard_fail_bb;
                        if let Some(arm_pat_locals) = self.scope_stack.last().cloned() {
                            for l in arm_pat_locals.into_iter().rev() {
                                self.push_stmt(Statement::Release(Lvalue::Local(l)));
                            }
                        }
                        self.blocks[guard_fail_bb.0 as usize].terminator =
                            Some(Terminator::Goto(next_arm_bb));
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
                                self.pop_and_release_scope(true);
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Goto(merge_bb));
                            } else {
                                self.scope_stack.pop();
                            }
                        }
                        pace_hir::MatchBody::Block(block) => {
                            self.push_scope();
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
                                            let tail_ty =
                                                self.locals[tail_local.0 as usize].clone();
                                            if tail_ty != Ty::Never && tail_ty != Ty::Void {
                                                // Pop scope AFTER assigning temp so RC tail stays alive until retained into temp
                                                let arm_locals =
                                                    self.scope_stack.pop().unwrap_or_else(|| {
                                                        eprintln!(
                                                            "ICE: empty scope stack when closing match arm"
                                                        );
                                                        Vec::new()
                                                    });
                                                assign_match_arm(self, &mut temp_ty, tail_local);
                                                for l in arm_locals.into_iter().rev() {
                                                    self.push_stmt(Statement::Release(
                                                        Lvalue::Local(l),
                                                    ));
                                                }
                                                self.pop_and_release_scope(true);
                                                self.blocks[self.current_block.0 as usize]
                                                    .terminator = Some(Terminator::Goto(merge_bb));
                                            } else {
                                                let arm_locals =
                                                    self.scope_stack.pop().unwrap_or_else(|| {
                                                        eprintln!(
                                                            "ICE: empty scope stack when closing match arm"
                                                        );
                                                        Vec::new()
                                                    });
                                                for l in arm_locals.into_iter().rev() {
                                                    self.push_stmt(Statement::Release(
                                                        Lvalue::Local(l),
                                                    ));
                                                }
                                                self.pop_and_release_scope(true);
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
                            let arm_locals = self.scope_stack.pop().unwrap_or_else(|| {
                                eprintln!("ICE: empty scope stack when closing match arm");
                                Vec::new()
                            });
                            if self.blocks[self.current_block.0 as usize]
                                .terminator
                                .is_none()
                            {
                                for l in arm_locals.into_iter().rev() {
                                    self.push_stmt(Statement::Release(Lvalue::Local(l)));
                                }
                                self.pop_and_release_scope(true);
                                self.blocks[self.current_block.0 as usize].terminator =
                                    Some(Terminator::Goto(merge_bb));
                            } else {
                                self.scope_stack.pop();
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
                    let rval = self.coerce_if_any(rval, &var_ty);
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
                    if self.is_owned_field_rc_ty(&var_ty) {
                        self.push_stmt(Statement::Retain(Lvalue::Local(store_local)));
                    }
                    self.push_stmt(Statement::BoxSet(cell_local, store_local));
                    return store_local;
                }
                if let Expr::Index {
                    target: idx_target,
                    index: idx_expr,
                    span: _,
                } = &**target
                {
                    let obj_local = self.build_expr(idx_target);
                    let obj_ty = self.locals[obj_local.0 as usize].clone();
                    let idx_local = self.build_expr(idx_expr);
                    let prev = self.current_expected_ty.take();
                    match &obj_ty {
                        Ty::List(elem) | Ty::Array(elem, _) => {
                            self.current_expected_ty = Some(*elem.clone());
                        }
                        Ty::Bytes => {
                            self.current_expected_ty = Some(Ty::Int);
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
                        Ty::Array(elem_ty, arr_len) => {
                            let val_local = self.coerce_to_ty(val_local, &elem_ty);
                            let dummy = self.new_local(Ty::Void);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(dummy),
                                Rvalue::ArraySet(obj_local, idx_local, val_local, arr_len),
                            ));
                        }
                        Ty::Bytes => {
                            let val_local = self.coerce_to_ty(val_local, &Ty::Int);
                            let dummy = self.new_local(Ty::Void);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(dummy),
                                Rvalue::BuiltinCall(
                                    "pace_bytes_set".to_string(),
                                    vec![obj_local, idx_local, val_local],
                                ),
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
                                if let Some(nid) = ty_opt.and_then(|ty| match ty {
                                    Ty::Struct(i) | Ty::Class(i) => Some(i),
                                    _ => None,
                                }) {
                                    let mut type_name = "";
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
                    let rval = self.coerce_if_any(rval, &static_ty);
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
                            eprintln!(
                                "ICE: Field not found: member={}, obj_ty={:?}",
                                member, obj_ty
                            );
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
                let rval = self.coerce_if_any(rval, &lval_ty);
                let rval = if matches!(&lvalue, Lvalue::FieldAccess(_, _))
                    && matches!(&lval_ty, Ty::Optional(_))
                    && self.locals[rval.0 as usize] != lval_ty
                {
                    let boxed = self.new_local(lval_ty.clone());
                    self.push_stmt(Statement::Assign(Lvalue::Local(boxed), Rvalue::Use(rval)));
                    if self.has_rc_ownership(&lval_ty) {
                        self.push_stmt(Statement::Retain(Lvalue::Local(boxed)));
                    }
                    boxed
                } else {
                    rval
                };
                let retain_field_store = matches!(
                    &lvalue,
                    Lvalue::FieldAccess(obj, _)
                        if matches!(self.locals[obj.0 as usize], Ty::Class(_) | Ty::Actor(_))
                ) && self.is_owned_field_rc_ty(&lval_ty);
                if self.has_rc_ownership(&lval_ty) || retain_field_store {
                    self.push_stmt(Statement::Retain(Lvalue::Local(rval)));
                    self.push_stmt(Statement::Release(lvalue.clone()));
                }
                self.push_stmt(Statement::Assign(lvalue.clone(), Rvalue::Use(rval)));
                rval
            }
            Expr::CompoundAssign {
                target, op, value, ..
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
                self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Branch {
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
            Expr::Is { expr, span, .. } => {
                let val_local = self.build_expr(expr);
                let val_local = self.coerce_to_ty(val_local, &Ty::Any);
                let target_ty = self
                    .resolved_type_casts
                    .get(span)
                    .cloned()
                    .unwrap_or(Ty::Any);
                let temp = self.new_local(Ty::Bool);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::AnyIs(val_local, target_ty),
                ));
                temp
            }
            Expr::AsOpt { expr, span, .. } => {
                let val_local = self.build_expr(expr);
                let val_local = self.coerce_to_ty(val_local, &Ty::Any);
                let target_ty = self
                    .resolved_type_casts
                    .get(span)
                    .cloned()
                    .unwrap_or(Ty::Any);
                let opt_ty = if matches!(target_ty, Ty::Optional(_)) {
                    target_ty.clone()
                } else {
                    Ty::Optional(Box::new(target_ty.clone()))
                };
                let temp = self.new_local(opt_ty);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::AnyAsOpt(val_local, target_ty),
                ));
                temp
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
                    Ty::Result(ok_ty, err_ty) => {
                        (*ok_ty, Some(*err_ty), true, Rvalue::ResultIsOk(lhs))
                    }
                    Ty::Optional(inner) => (*inner, None, false, Rvalue::OptionIsSome(lhs)),
                    _ => return lhs,
                };
                let cond = self.new_local(Ty::Bool);
                self.push_stmt(Statement::Assign(Lvalue::Local(cond), cond_rval));

                let ok_bb = self.new_block();
                let catch_bb = self.new_block();
                let merge_bb = self.new_block();
                let res = self.new_local(inner_ty.clone());
                self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Branch {
                    cond,
                    then_block: ok_bb,
                    else_block: catch_bb,
                });

                let outer_scope_idx = self.scope_stack.len().saturating_sub(1);
                self.current_block = catch_bb;
                self.push_scope();
                if let (Some((err_id, _, _)), Some(err_ty)) = (err_binding, err_ty_opt) {
                    let err_local = self.new_local(err_ty.clone());
                    self.hir_to_local.insert(*err_id, err_local);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(err_local),
                        Rvalue::ResultErr(lhs),
                    ));
                    self.retain_if_rc(err_local);
                    if self.has_rc_ownership(&err_ty) {
                        self.register_scope_managed_local(err_local);
                    }
                }

                let assign_catch_val = |this: &mut Self, val_local: Local| {
                    let val_ty = this.locals[val_local.0 as usize].clone();
                    if matches!(val_ty, Ty::Optional(_)) && !matches!(inner_ty, Ty::Optional(_)) {
                        let wrapped = Self::wrap_optional(&inner_ty);
                        this.locals[res.0 as usize] = wrapped.clone();
                        if this.has_rc_ownership(&wrapped) {
                            this.register_scope_managed_local_at(res, outer_scope_idx);
                        }
                    }
                    let final_ty = this.locals[res.0 as usize].clone();
                    if val_ty != Ty::Never
                        && final_ty != Ty::Void
                        && this.blocks[this.current_block.0 as usize]
                            .terminator
                            .is_none()
                    {
                        let coerced = this.coerce_to_ty(val_local, &final_ty);
                        this.push_stmt(Statement::Assign(Lvalue::Local(res), Rvalue::Use(coerced)));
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

                let catch_locals = self.scope_stack.pop().unwrap_or_else(|| {
                    eprintln!("ICE: empty scope stack when closing catch block");
                    Vec::new()
                });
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
                        self.retain_if_rc(ok_val);
                        let coerced = if final_ty != inner_ty {
                            self.coerce_to_ty(ok_val, &final_ty)
                        } else {
                            ok_val
                        };
                        self.push_stmt(Statement::Assign(Lvalue::Local(res), Rvalue::Use(coerced)));
                        self.retain_if_rc(res);
                    } else if final_ty != inner_ty {
                        let unwrapped = self.new_local(inner_ty.clone());
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(unwrapped),
                            Rvalue::Use(lhs),
                        ));
                        let coerced = self.coerce_to_ty(unwrapped, &final_ty);
                        self.push_stmt(Statement::Assign(Lvalue::Local(res), Rvalue::Use(coerced)));
                        self.retain_if_rc(res);
                    } else {
                        self.push_stmt(Statement::Assign(Lvalue::Local(res), Rvalue::Use(lhs)));
                        self.retain_if_rc(res);
                    }
                }
                self.blocks[self.current_block.0 as usize].terminator =
                    Some(Terminator::Goto(merge_bb));

                self.current_block = merge_bb;
                res
            }
            Expr::ListLiteral(elements, _) => {
                if let Some(Ty::Array(elem_ty, arr_len)) = self.current_expected_ty.clone() {
                    let mut elem_locals = Vec::with_capacity(elements.len());
                    let prev = self.current_expected_ty.take();
                    for elem in elements {
                        self.current_expected_ty = Some((*elem_ty).clone());
                        let l = self.build_expr(elem);
                        let coerced = self.coerce_to_ty(l, &elem_ty);
                        elem_locals.push(coerced);
                    }
                    self.current_expected_ty = prev;
                    let temp = self.new_local(Ty::Array(elem_ty.clone(), arr_len));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::ArrayNew(*elem_ty, arr_len, elem_locals),
                    ));
                    return temp;
                }
                let outer_is_any = matches!(&self.current_expected_ty, Some(Ty::Any));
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
                    if has_expected {
                        self.current_expected_ty = Some(elem_ty.clone());
                    } else if outer_is_any {
                        self.current_expected_ty = Some(Ty::Any);
                    }
                    let el = self.build_expr(elem);
                    self.current_expected_ty = prev;
                    elem_locals.push(el);
                }
                let actual_elem_ty = if has_expected {
                    elem_ty
                } else if !elem_locals.is_empty() {
                    let mut inferred = self.locals[elem_locals[0].0 as usize].clone();
                    for &el in &elem_locals[1..] {
                        let t = self.locals[el.0 as usize].clone();
                        inferred = Self::unify_mir_literal_types(inferred, &t);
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
                let outer_is_any = matches!(&self.current_expected_ty, Some(Ty::Any));
                let (has_expected, mut k_ty, mut v_ty) =
                    if let Some(Ty::Map(k, v)) = &self.current_expected_ty {
                        (true, *k.clone(), *v.clone())
                    } else {
                        (false, Ty::String, Ty::Int)
                    };
                let mut evaluated_entries = Vec::new();
                for (k, v) in entries {
                    let prev = self.current_expected_ty.take();
                    if has_expected {
                        self.current_expected_ty = Some(k_ty.clone());
                    }
                    let k_local = self.build_expr(k);
                    if has_expected {
                        self.current_expected_ty = Some(v_ty.clone());
                    } else if outer_is_any {
                        self.current_expected_ty = Some(Ty::Any);
                    }
                    let v_local = self.build_expr(v);
                    self.current_expected_ty = prev;
                    evaluated_entries.push((k_local, v_local));
                }
                if !has_expected && !evaluated_entries.is_empty() {
                    k_ty = self.locals[evaluated_entries[0].0.0 as usize].clone();
                    v_ty = self.locals[evaluated_entries[0].1.0 as usize].clone();
                    for &(kl, vl) in &evaluated_entries[1..] {
                        let kt = self.locals[kl.0 as usize].clone();
                        k_ty = Self::unify_mir_literal_types(k_ty, &kt);
                        let vt = self.locals[vl.0 as usize].clone();
                        v_ty = Self::unify_mir_literal_types(v_ty, &vt);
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
            Expr::Tuple(elements, span) => {
                let expected_elems = if let Some(Ty::Struct(id)) = &self.current_expected_ty {
                    self.struct_defs.get(id).and_then(|fields| {
                        if fields.len() == elements.len()
                            && fields
                                .iter()
                                .enumerate()
                                .all(|(i, f)| f.name == format!("_{}", i))
                        {
                            Some(fields.iter().map(|f| f.ty.clone()).collect::<Vec<_>>())
                        } else {
                            None
                        }
                    })
                } else {
                    None
                };
                let mut elem_locals = Vec::with_capacity(elements.len());
                let mut elem_tys = Vec::with_capacity(elements.len());
                for (i, e) in elements.iter().enumerate() {
                    let prev = self.current_expected_ty.take();
                    if let Some(ref exp_list) = expected_elems {
                        self.current_expected_ty = Some(exp_list[i].clone());
                    }
                    let l = self.build_expr(e);
                    self.current_expected_ty = prev;
                    let final_l = if let Some(ref exp_list) = expected_elems {
                        self.coerce_to_ty(l, &exp_list[i])
                    } else {
                        l
                    };
                    elem_tys.push(self.locals[final_l.0 as usize].clone());
                    elem_locals.push(final_l);
                }
                let sig = pace_ty::TypeChecker::tuple_sig(&elem_tys);
                let Some(tuple_id) = self.named_types.get(&sig).map(|&(id, _)| id) else {
                    eprintln!("ICE: Missing tuple struct for {} at {:?}", sig, span);
                    return self.new_local(Ty::Void);
                };
                let ty = Ty::Struct(tuple_id);
                let temp = self.new_local(ty.clone());
                for (elem_local, elem_ty) in elem_locals.iter().zip(elem_tys.iter()) {
                    if self.is_owned_field_rc_ty(elem_ty) {
                        self.push_stmt(Statement::Retain(Lvalue::Local(*elem_local)));
                    }
                }
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::Instantiate(ty, elem_locals),
                ));
                temp
            }
            Expr::Index {
                target,
                index,
                span: _,
            } => {
                let obj_local = self.build_expr(target);
                let obj_ty = self.locals[obj_local.0 as usize].clone();
                if let Ty::Optional(inner_ty) = obj_ty {
                    return self.build_optional_index(obj_local, *inner_ty, index);
                }
                self.build_index_on_local(obj_local, obj_ty, index)
            }
            Expr::OptionalIndex {
                target,
                index,
                span: _,
            } => {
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
        if self.is_owned_field_rc_ty(target_ty) {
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

    pub(super) fn coerce_if_any(&mut self, local: Local, target_ty: &Ty) -> Local {
        if *target_ty == Ty::Any
            || matches!(target_ty, Ty::Optional(inner) if **inner == Ty::Any)
            || matches!(target_ty, Ty::DynTrait(_))
            || matches!(target_ty, Ty::Optional(inner) if matches!(inner.as_ref(), Ty::DynTrait(_)))
        {
            self.coerce_to_ty(local, target_ty)
        } else {
            local
        }
    }

    pub(super) fn coerce_to_ty(&mut self, local: Local, target_ty: &Ty) -> Local {
        let src_ty = self.locals[local.0 as usize].clone();
        if &src_ty == target_ty {
            return local;
        }
        let target_is_any =
            *target_ty == Ty::Any || matches!(target_ty, Ty::Optional(inner) if **inner == Ty::Any);
        let src_is_any =
            src_ty == Ty::Any || matches!(&src_ty, Ty::Optional(inner) if **inner == Ty::Any);
        let src_is_null = matches!(&src_ty, Ty::Optional(inner) if **inner == Ty::Void);

        if target_is_any && !src_is_any && !src_is_null {
            let coerced = self.new_local(target_ty.clone());
            self.push_stmt(Statement::Assign(
                Lvalue::Local(coerced),
                Rvalue::BoxAny(local),
            ));
            return coerced;
        }
        if src_ty == Ty::Any && !target_is_any {
            let coerced = self.new_local(target_ty.clone());
            self.push_stmt(Statement::Assign(
                Lvalue::Local(coerced),
                Rvalue::UnboxAny(local, target_ty.clone()),
            ));
            return coerced;
        }
        let target_dyn_id = match target_ty {
            Ty::DynTrait(id) => Some(*id),
            Ty::Optional(inner) if let Ty::DynTrait(id) = inner.as_ref() => Some(*id),
            _ => None,
        };
        if let Some(trait_id) = target_dyn_id
            && !matches!(src_ty, Ty::DynTrait(_))
            && !matches!(&src_ty, Ty::Optional(inner) if matches!(inner.as_ref(), Ty::DynTrait(_)))
            && !src_is_null
        {
            let coerced = self.new_local(target_ty.clone());
            self.push_stmt(Statement::Assign(
                Lvalue::Local(coerced),
                Rvalue::MakeDynTrait(local, src_ty, trait_id),
            ));
            return coerced;
        }
        let coerced = self.new_local(target_ty.clone());
        self.push_stmt(Statement::Assign(
            Lvalue::Local(coerced),
            Rvalue::Use(local),
        ));
        if !Self::is_fresh_boxed_optional(target_ty, &src_ty) {
            self.retain_if_rc(coerced);
        }
        coerced
    }

    fn are_if_branch_types_compatible(target_ty: &Ty, src_ty: &Ty) -> bool {
        if target_ty == src_ty {
            return true;
        }
        if matches!(target_ty, Ty::Any)
            || matches!(target_ty, Ty::Optional(inner) if **inner == Ty::Any)
            || matches!(src_ty, Ty::Any)
            || matches!(src_ty, Ty::Optional(inner) if **inner == Ty::Any)
        {
            return true;
        }
        if matches!(target_ty, Ty::DynTrait(_))
            || matches!(target_ty, Ty::Optional(inner) if matches!(inner.as_ref(), Ty::DynTrait(_)))
        {
            return true;
        }
        if matches!(src_ty, Ty::Optional(inner) if **inner == Ty::Void)
            && matches!(target_ty, Ty::Optional(_))
        {
            return true;
        }
        if let Ty::Optional(inner) = target_ty
            && inner.as_ref() == src_ty
        {
            return true;
        }
        false
    }

    fn unify_mir_literal_types(a: Ty, b: &Ty) -> Ty {
        if &a == b {
            return a;
        }
        if matches!(&a, Ty::Optional(inner) if **inner == Ty::Void)
            && !matches!(b, Ty::Optional(inner) if **inner == Ty::Void)
        {
            return match b {
                Ty::Optional(_) => b.clone(),
                other => Ty::Optional(Box::new(other.clone())),
            };
        }
        if matches!(b, Ty::Optional(inner) if **inner == Ty::Void) && !matches!(&a, Ty::Optional(_))
        {
            return Ty::Optional(Box::new(a));
        }
        if let Ty::Optional(inner) = &a
            && **inner == *b
        {
            return a;
        }
        if let Ty::Optional(inner) = b
            && **inner == a
        {
            return b.clone();
        }
        Ty::Any
    }

    fn coerce_optional_args(&mut self, param_tys: &[Ty], arg_locals: &mut [Local]) {
        for (i, pty) in param_tys.iter().enumerate() {
            if i < arg_locals.len() && self.locals[arg_locals[i].0 as usize] != *pty {
                if *pty == Ty::Any || matches!(pty, Ty::Optional(inner) if **inner == Ty::Any) {
                    arg_locals[i] = self.coerce_to_ty(arg_locals[i], pty);
                } else if matches!(pty, Ty::Optional(_)) {
                    let coerced = self.new_local(pty.clone());
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(coerced),
                        Rvalue::Use(arg_locals[i]),
                    ));
                    self.retain_if_rc(coerced);
                    arg_locals[i] = coerced;
                }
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
                    Some(prev) if matches!(&arm_ty, Ty::Optional(inner) if **inner == Ty::Void) => {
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
}
