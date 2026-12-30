use super::super::super::MirBuilder;
use crate::mir::*;
use pace_hir::Expr;
use pace_ty::Ty;

impl<'a> MirBuilder<'a> {
    pub(in super::super) fn build_builtin_call_expr(&mut self, name: &str, args: &[Expr]) -> Local {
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

    pub(in super::super) fn lookup_fn_param_info(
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

    pub(in super::super) fn build_ordered_call_args(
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

    pub(in super::super) fn build_single_call_arg(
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

    pub(in super::super) fn build_ordered_call_args_inner(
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
