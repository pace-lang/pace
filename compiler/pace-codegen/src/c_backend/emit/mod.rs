mod rvalue;

use pace_mir::{BasicBlock, Lvalue, MirFunction, Rvalue, Statement, Terminator};
use pace_ty::Ty;
use std::fmt::Write;

use super::CGenerator;

impl CGenerator {
    pub(super) fn generate_function(
        &mut self,
        func: &MirFunction,
        source_map: Option<&pace_span::SourceMap>,
    ) {
        self.current_fn_global_reads.clear();
        let ret_ty_str = self.emit_c_type(&func.return_type);
        let c_name = if func.name == "main" {
            "pace_main"
        } else {
            &func.name
        };

        let direct_actor_self = func.is_async
            && func.params.len() == 1
            && func.env_layout.is_none()
            && matches!(func.body.locals[func.params[0].0 as usize], Ty::Actor(_));

        if func.is_async {
            if !direct_actor_self {
                self.output
                    .push_str(&format!("struct __AsyncEnv_{} {{\n", c_name));
                for param in func.params.iter() {
                    let ty = &func.body.locals[param.0 as usize];
                    let ty_str = self.emit_c_type(ty);
                    self.output
                        .push_str(&format!("    {} _{};\n", ty_str, param.0));
                }
                if func.env_layout.is_some() {
                    self.output.push_str("    void* __env;\n");
                }
                self.output.push_str("};\n\n");
            }

            self.output.push_str(&format!(
                "void __async_body_{}(void* __env_ptr) {{\n",
                c_name
            ));
            if direct_actor_self {
                let p0 = func.params[0].0;
                let ty_str = self.emit_c_type(&func.body.locals[p0 as usize]);
                self.output.push_str(&format!(
                    "    {} _{} = ({})__env_ptr;\n",
                    ty_str, p0, ty_str
                ));
            } else {
                self.output.push_str(&format!(
                    "    struct __AsyncEnv_{}* __async_env = (struct __AsyncEnv_{}*)__env_ptr;\n",
                    c_name, c_name
                ));

                for param in func.params.iter() {
                    let ty = &func.body.locals[param.0 as usize];
                    let ty_str = self.emit_c_type(ty);
                    self.output.push_str(&format!(
                        "    {} _{} = __async_env->_{};\n",
                        ty_str, param.0, param.0
                    ));
                }
                if func.env_layout.is_some() {
                    self.output
                        .push_str("    void* __env = __async_env->__env;\n");
                }
                self.output.push_str("    pace_raw_free(__async_env);\n");
            }
        } else {
            self.output.push_str(&format!("{} {}(", ret_ty_str, c_name));
            let mut has_params = false;
            if func.env_layout.is_some() {
                self.output.push_str("void* __env");
                has_params = true;
            }
            for param in func.params.iter() {
                if has_params {
                    self.output.push_str(", ");
                }
                let ty = &func.body.locals[param.0 as usize];
                let ty_str = self.emit_c_type(ty);
                self.output.push_str(&format!("{} _{}", ty_str, param.0));
                has_params = true;
            }
            if !has_params {
                self.output.push_str("void");
            }
            self.output.push_str(") {\n");
        }

        let mut locals = Vec::new();
        for i in 0..func.body.locals.len() {
            if !func.params.iter().any(|p| p.0 == i as u32) {
                let ty = &func.body.locals[i];
                let c_type = self.emit_c_type(ty);
                if c_type != "void" {
                    locals.push(format!(
                        "    {} _{} = {};",
                        c_type,
                        i,
                        self.emit_c_default_val(ty)
                    ));
                }
            }
        }
        self.output.push_str(&locals.join("\n"));
        self.output.push_str("\n\n");

        if let Some(env_layout) = &func.env_layout {
            self.output.push_str(&format!(
                "    struct __Env_{}* __env_ptr = (struct __Env_{}*)__env;\n",
                func.name, func.name
            ));
            for (local, _) in env_layout {
                self.output
                    .push_str(&format!("    _{} = __env_ptr->_{};\n", local.0, local.0));
            }
            self.output.push('\n');
        }

        for (i, block) in func.body.blocks.iter().enumerate() {
            self.output.push_str(&format!("{}_bb_{}:\n", func.name, i));
            self.generate_block(block, &func.body.locals, source_map);
            match &block.terminator {
                Some(Terminator::Return(local)) => {
                    if func.is_async {
                        let inner_ret_ty = if let Ty::Future(inner) = &func.return_type {
                            inner.as_ref()
                        } else {
                            &func.return_type
                        };
                        let c_ret_ty = self.emit_c_type(inner_ret_ty);
                        if c_ret_ty != "void" {
                            let loc_ty = &func.body.locals[local.0 as usize];
                            let result_is_arc = if matches!(loc_ty, Ty::Optional(inner) if **inner == Ty::Void)
                                && Self::is_primitive_opt(inner_ret_ty).is_none()
                            {
                                0
                            } else if Self::is_primitive_opt(inner_ret_ty).is_some()
                                || Self::is_boxed_collection_ty(inner_ret_ty)
                                || matches!(inner_ret_ty, Ty::Float | Ty::Result(_, _))
                                || (Self::is_refcounted_ptr(inner_ret_ty)
                                    && !matches!(inner_ret_ty, Ty::Function(_, _)))
                                || matches!(
                                    inner_ret_ty,
                                    Ty::Optional(inner)
                                        if Self::is_boxed_collection_ty(inner)
                                            || (Self::is_refcounted_ptr(inner)
                                                && !matches!(inner.as_ref(), Ty::Function(_, _)))
                                )
                            {
                                1
                            } else {
                                0
                            };
                            if let Some(opt_name) = Self::is_primitive_opt(inner_ret_ty) {
                                if matches!(loc_ty, Ty::Optional(inner) if **inner == Ty::Void) {
                                    self.output.push_str(&format!(
                                        "    {{ {} __ret = {{0, 0}}; pace_fiber_set_current_result_arc(memcpy(pace_alloc(sizeof({}), NULL), &__ret, sizeof({})), {}); }}\n",
                                        opt_name, opt_name, opt_name, result_is_arc
                                    ));
                                } else if Self::is_primitive_opt(loc_ty).is_none() {
                                    self.output.push_str(&format!(
                                        "    {{ {} __ret = {{1, _{}}}; pace_fiber_set_current_result_arc(memcpy(pace_alloc(sizeof({}), NULL), &__ret, sizeof({})), {}); }}\n",
                                        opt_name, local.0, opt_name, opt_name, result_is_arc
                                    ));
                                } else {
                                    let boxed = self.emit_box_for_ptr(*local, inner_ret_ty);
                                    self.output.push_str(&format!(
                                        "    pace_fiber_set_current_result_arc({}, {});\n",
                                        boxed, result_is_arc
                                    ));
                                }
                            } else if matches!(inner_ret_ty, Ty::Optional(inner) if Self::is_boxed_collection_ty(inner))
                            {
                                if matches!(loc_ty, Ty::Optional(inner) if **inner == Ty::Void) {
                                    self.output.push_str(
                                        "    pace_fiber_set_current_result_arc(NULL, 0);\n",
                                    );
                                } else if !matches!(loc_ty, Ty::Optional(_))
                                    && Self::is_boxed_collection_ty(loc_ty)
                                {
                                    let boxed = self.emit_box_for_collection(*local, loc_ty);
                                    self.output.push_str(&format!(
                                        "    pace_fiber_set_current_result_arc({}, {});\n",
                                        boxed, result_is_arc
                                    ));
                                    if matches!(loc_ty, Ty::Struct(_) | Ty::Enum(_))
                                        && self.ty_has_rc_ownership(loc_ty)
                                    {
                                        let rel = self.emit_val_rc_op(
                                            &format!("_{}", local.0),
                                            loc_ty,
                                            false,
                                            "    ",
                                        );
                                        self.output.push_str(&rel);
                                    }
                                } else {
                                    let boxed = self.emit_box_for_ptr(*local, inner_ret_ty);
                                    self.output.push_str(&format!(
                                        "    pace_fiber_set_current_result_arc({}, {});\n",
                                        boxed, result_is_arc
                                    ));
                                }
                            } else {
                                let boxed = self.emit_box_for_ptr(*local, inner_ret_ty);
                                self.output.push_str(&format!(
                                    "    pace_fiber_set_current_result_arc({}, {});\n",
                                    boxed, result_is_arc
                                ));
                                if matches!(inner_ret_ty, Ty::Struct(_) | Ty::Enum(_))
                                    && self.ty_has_rc_ownership(inner_ret_ty)
                                {
                                    let rel = self.emit_val_rc_op(
                                        &format!("_{}", local.0),
                                        inner_ret_ty,
                                        false,
                                        "    ",
                                    );
                                    self.output.push_str(&rel);
                                }
                            }
                        }
                        if func.is_async {
                            if direct_actor_self {
                                let p0 = func.params[0].0;
                                self.output
                                    .push_str(&format!("    pace_release((void*)_{});\n", p0));
                            } else {
                                for param in func.params.iter() {
                                    let ty = &func.body.locals[param.0 as usize];
                                    if Self::is_class_deinit_release_ty(ty) {
                                        let rel_fn = Self::release_fn_for_ty(ty);
                                        self.output.push_str(&format!(
                                            "    {}((void*)_{});\n",
                                            rel_fn, param.0
                                        ));
                                    }
                                }
                                if func.env_layout.is_some() {
                                    self.output.push_str("    pace_release(__env);\n");
                                }
                            }
                        }
                        self.output.push_str("    return;\n");
                    } else {
                        if self.emit_c_type(&func.return_type) == "void" {
                            if func.is_async {
                                if direct_actor_self {
                                    let p0 = func.params[0].0;
                                    self.output
                                        .push_str(&format!("    pace_release((void*)_{});\n", p0));
                                } else {
                                    for param in func.params.iter() {
                                        let ty = &func.body.locals[param.0 as usize];
                                        if Self::is_class_deinit_release_ty(ty) {
                                            let rel_fn = Self::release_fn_for_ty(ty);
                                            self.output.push_str(&format!(
                                                "    {}((void*)_{});\n",
                                                rel_fn, param.0
                                            ));
                                        }
                                    }
                                    if func.env_layout.is_some() {
                                        self.output.push_str("    pace_release(__env);\n");
                                    }
                                }
                            }
                            self.output.push_str("    return;\n");
                        } else if let Some(opt_name) = Self::is_primitive_opt(&func.return_type) {
                            let loc_ty = &func.body.locals[local.0 as usize];
                            if matches!(loc_ty, Ty::Optional(inner) if **inner == Ty::Void) {
                                self.output
                                    .push_str(&format!("    return ({}){{0, 0}};\n", opt_name));
                            } else if Self::is_primitive_opt(loc_ty).is_none() {
                                self.output.push_str(&format!(
                                    "    return ({}){{1, _{}}};\n",
                                    opt_name, local.0
                                ));
                            } else {
                                self.output.push_str(&format!("    return _{};\n", local.0));
                            }
                        } else if matches!(&func.return_type, Ty::Optional(inner) if Self::is_boxed_collection_ty(inner))
                        {
                            let loc_ty = &func.body.locals[local.0 as usize];
                            if matches!(loc_ty, Ty::Optional(inner) if **inner == Ty::Void) {
                                let c_ret = self.emit_c_type(&func.return_type);
                                let default_val = self.emit_c_default_val(&func.return_type);
                                self.output
                                    .push_str(&format!("    return ({}){};\n", c_ret, default_val));
                            } else if !matches!(loc_ty, Ty::Optional(_))
                                && Self::is_boxed_collection_ty(loc_ty)
                            {
                                if let Some(sid) = Self::is_opt_struct(&func.return_type) {
                                    self.output.push_str(&format!(
                                        "    return (PaceOpt_struct_{}){{1, _{}}};\n",
                                        sid.0, local.0
                                    ));
                                } else {
                                    self.output.push_str(&format!("    return _{};\n", local.0));
                                }
                            } else {
                                self.output.push_str(&format!("    return _{};\n", local.0));
                            }
                        } else {
                            self.output.push_str(&format!("    return _{};\n", local.0));
                        }
                    }
                }
                Some(Terminator::Goto(bb)) => {
                    self.output
                        .push_str(&format!("    goto {}_bb_{};\n", func.name, bb.0));
                }
                Some(Terminator::Branch {
                    cond,
                    then_block,
                    else_block,
                }) => {
                    self.output.push_str(&format!(
                        "    if (_{}) goto {}_bb_{}; else goto {}_bb_{};\n",
                        cond.0, func.name, then_block.0, func.name, else_block.0
                    ));
                }
                None => {
                    if func.is_async {
                        if func.is_async {
                            if direct_actor_self {
                                let p0 = func.params[0].0;
                                self.output
                                    .push_str(&format!("    pace_release((void*)_{});\n", p0));
                            } else {
                                for param in func.params.iter() {
                                    let ty = &func.body.locals[param.0 as usize];
                                    if Self::is_class_deinit_release_ty(ty) {
                                        let rel_fn = Self::release_fn_for_ty(ty);
                                        self.output.push_str(&format!(
                                            "    {}((void*)_{});\n",
                                            rel_fn, param.0
                                        ));
                                    }
                                }
                                if func.env_layout.is_some() {
                                    self.output.push_str("    pace_release(__env);\n");
                                }
                            }
                        }
                        self.output.push_str("    return;\n");
                    } else if ret_ty_str != "void" {
                        self.output.push_str("    return 0;\n");
                    }
                }
            }
        }
        self.output.push_str("}\n\n");

        if func.is_async {
            self.output.push_str(&format!("void* {}(", c_name));
            let mut has_params = false;
            if func.env_layout.is_some() {
                self.output.push_str("void* __env");
                has_params = true;
            }
            for param in func.params.iter() {
                if has_params {
                    self.output.push_str(", ");
                }
                let ty = &func.body.locals[param.0 as usize];
                let ty_str = self.emit_c_type(ty);
                self.output.push_str(&format!("{} _{}", ty_str, param.0));
                has_params = true;
            }
            if !has_params {
                self.output.push_str("void");
            }
            self.output.push_str(") {\n");

            let mut is_actor_method = false;
            let mut actor_param = None;
            if let Some(param) = func.params.first()
                && let Ty::Actor(_) = func.body.locals[param.0 as usize]
            {
                is_actor_method = true;
                actor_param = Some(param.0);
            }

            let env_arg = if direct_actor_self && let Some(p0) = actor_param {
                self.output
                    .push_str(&format!("    pace_retain((void*)_{});\n", p0));
                format!("(void*)_{}", p0)
            } else {
                self.output.push_str(&format!("    struct __AsyncEnv_{}* __async_env = (struct __AsyncEnv_{}*)pace_raw_calloc(1, sizeof(struct __AsyncEnv_{}));\n", c_name, c_name, c_name));
                for param in func.params.iter() {
                    let ty = &func.body.locals[param.0 as usize];
                    self.output
                        .push_str(&format!("    __async_env->_{} = _{};\n", param.0, param.0));
                    if Self::is_class_deinit_release_ty(ty) {
                        self.output.push_str(&format!(
                            "    pace_retain((void*)__async_env->_{});\n",
                            param.0
                        ));
                    }
                }
                if func.env_layout.is_some() {
                    self.output.push_str("    __async_env->__env = __env;\n");
                    self.output
                        .push_str("    pace_retain(__async_env->__env);\n");
                }
                "__async_env".to_string()
            };
            if let Some(p0) = actor_param.filter(|_| is_actor_method) {
                if func.return_type == Ty::Void || func.name.ends_with("_init") {
                    self.output.push_str(&format!("    pace_send_actor_message_detached((void*)_{}, __async_body_{}, {});\n    return NULL;\n", p0, c_name, env_arg));
                } else {
                    self.output.push_str(&format!(
                        "    return pace_send_actor_message((void*)_{}, __async_body_{}, {});\n",
                        p0, c_name, env_arg
                    ));
                }
            } else {
                self.output.push_str(&format!(
                    "    return pace_spawn_fiber(__async_body_{}, {});\n",
                    c_name, env_arg
                ));
            }
            self.output.push_str("}\n");
        }
    }
    pub(super) fn generate_block(
        &mut self,
        block: &BasicBlock,
        locals: &[Ty],
        source_map: Option<&pace_span::SourceMap>,
    ) {
        for stmt in &block.statements {
            match stmt {
                Statement::Assign(lval, rval) => {
                    if let Lvalue::Local(dst) = lval {
                        match rval {
                            Rvalue::GlobalRead(name) => {
                                self.current_fn_global_reads.insert(*dst, name.clone());
                            }
                            Rvalue::Use(src) => {
                                if let Some(name) = self.current_fn_global_reads.get(src).cloned() {
                                    self.current_fn_global_reads.insert(*dst, name);
                                }
                            }
                            _ => {}
                        }
                    }
                    if let Rvalue::Instantiate(ty @ (Ty::Class(id) | Ty::Actor(id)), fields) = rval
                    {
                        let is_actor = matches!(ty, Ty::Actor(_));
                        self.output.push_str("    {\n");
                        let _ = writeln!(
                            &mut self.output,
                            "        struct pace_{}* __obj = (struct pace_{}*)pace_alloc(sizeof(struct pace_{}), pace_{}_deinit);",
                            id.0, id.0, id.0, id.0
                        );
                        if self.vtable_classes.contains(id) {
                            let _ = writeln!(
                                &mut self.output,
                                "        __obj->vtable = &pace_{}_vtable_inst;",
                                id.0
                            );
                        }
                        if is_actor {
                            self.output.push_str("#ifndef _WIN32\n        pthread_mutex_init(&__obj->__mailbox_mutex, NULL);\n#else\n        __obj->__mailbox_mutex = NULL;\n#endif\n");
                            self.output.push_str("        __obj->__mailbox_head = NULL;\n        __obj->__mailbox_tail = NULL;\n        __obj->__is_running = 0;\n");
                        }
                        if let Some(def_fields) = self.class_defs.get(id).cloned() {
                            for (field_def, arg) in def_fields.iter().zip(fields.iter()) {
                                let _ = writeln!(
                                    &mut self.output,
                                    "        __obj->{} = _{};",
                                    field_def.name, arg.0
                                );
                            }
                        }
                        self.output.push_str("        ");
                        self.generate_lvalue(lval, locals);
                        self.output.push_str(" = ");
                        if let Lvalue::Local(dst) = lval {
                            let c_dest_ty = self.emit_c_type(&locals[dst.0 as usize]);
                            if c_dest_ty != format!("struct pace_{}*", id.0) {
                                let _ = write!(&mut self.output, "({})", c_dest_ty);
                            }
                        }
                        self.output.push_str("__obj;\n    }\n");
                        continue;
                    }
                    self.output.push_str("    ");

                    let mut is_void = false;
                    if let Lvalue::Local(local) = lval
                        && self.emit_c_type(&locals[local.0 as usize]) == "void"
                    {
                        is_void = true;
                    }
                    if let Rvalue::BuiltinCall(name, _) = rval
                        && (name == "print"
                            || name == "println"
                            || name == "assert"
                            || name == "panic")
                    {
                        is_void = true;
                    }
                    if matches!(rval, Rvalue::ListSet(_, _, _) | Rvalue::MapSet(_, _, _)) {
                        is_void = true;
                    }

                    if is_void
                        && matches!(
                            rval,
                            Rvalue::Use(_)
                                | Rvalue::ResultOk(_)
                                | Rvalue::ResultErr(_)
                                | Rvalue::Constant(_)
                        )
                    {
                        self.output.push_str("/* void */;\n");
                        continue;
                    }

                    if let Rvalue::BuiltinCall(name, args) = rval
                        && (name == "print" || name == "println")
                        && args.len() == 1
                        && !Self::is_fast_primitive_print_ty(&locals[args[0].0 as usize])
                    {
                        let arg = args[0];
                        let arg_ty = locals[arg.0 as usize].clone();
                        let print_fn = if name == "print" {
                            "pace_print_string_raw"
                        } else {
                            "pace_print_string"
                        };
                        self.output.push_str("{\n");
                        self.output
                            .push_str("        PaceStringBuilder __sb_val;\n");
                        self.output.push_str("        char __sb_buf[256];\n");
                        self.output.push_str(
                            "        pace_sb_init_stack(&__sb_val, __sb_buf, sizeof(__sb_buf));\n",
                        );
                        self.output
                            .push_str("        PaceStringBuilder* __sb = &__sb_val;\n");
                        let mut fmt_counter = 0usize;
                        let arg_expr = format!("_{}", arg.0);
                        self.emit_append_value_to_sb(
                            "__sb",
                            &arg_expr,
                            &arg_ty,
                            0,
                            &mut fmt_counter,
                        );
                        self.output.push_str(
                            "        struct PaceString* __pstr = pace_sb_finish_stack(__sb);\n",
                        );
                        let _ = writeln!(&mut self.output, "        {}(__pstr);", print_fn);
                        self.output.push_str("        pace_release(__pstr);\n");
                        self.output.push_str("    }\n");
                        continue;
                    }

                    if let Rvalue::BuiltinCall(name, args) = rval
                        && name == "interpolate_string"
                    {
                        self.output.push_str("{\n");
                        self.output
                            .push_str("        PaceStringBuilder __sb_val;\n");
                        self.output.push_str("        char __sb_buf[256];\n");
                        self.output.push_str(
                            "        pace_sb_init_stack(&__sb_val, __sb_buf, sizeof(__sb_buf));\n",
                        );
                        self.output
                            .push_str("        PaceStringBuilder* __sb = &__sb_val;\n");
                        let mut fmt_counter = 0usize;
                        for arg in args {
                            let raw_ty = locals[arg.0 as usize].clone();
                            let arg_expr = format!("_{}", arg.0);
                            self.emit_append_value_to_sb(
                                "__sb",
                                &arg_expr,
                                &raw_ty,
                                0,
                                &mut fmt_counter,
                            );
                        }
                        self.output.push_str("        ");
                        self.generate_lvalue(lval, locals);
                        self.output.push_str(" = pace_sb_finish_stack(__sb);\n");
                        self.output.push_str("    }\n");
                        continue;
                    }

                    if !is_void {
                        if let Rvalue::BuiltinCall(name, _) = rval
                            && name == "pace_await_fiber"
                            && let Lvalue::Local(local) = lval
                        {
                            let dest_ty = &locals[local.0 as usize];
                            let c_dest_ty = self.emit_c_type(dest_ty);
                            if c_dest_ty.contains('*') {
                                self.generate_lvalue(lval, locals);
                                let _ = write!(&mut self.output, " = ({})", c_dest_ty);
                                self.generate_rvalue(rval, locals, None);
                                self.output.push_str(";\n");
                            } else if let Ty::Optional(inner) = dest_ty
                                && Self::is_boxed_collection_ty(inner)
                            {
                                let inner_c_ty = self.emit_c_type(inner);
                                let default_val = self.emit_c_default_val(dest_ty);
                                self.output.push_str("{ void* __aw = ");
                                self.generate_rvalue(rval, locals, None);
                                self.output.push_str("; if (__aw) { ");
                                self.generate_lvalue(lval, locals);
                                if let Some(sid) = Self::is_opt_struct(dest_ty) {
                                    let _ = writeln!(
                                        &mut self.output,
                                        " = (PaceOpt_struct_{}){{1, *({}*)__aw}};",
                                        sid.0, inner_c_ty
                                    );
                                } else {
                                    let _ =
                                        writeln!(&mut self.output, " = *({}*)__aw;", inner_c_ty);
                                }
                                if self.ty_has_rc_ownership(dest_ty) {
                                    let mut lval_expr = String::new();
                                    let prev_len = self.output.len();
                                    self.generate_lvalue(lval, locals);
                                    lval_expr.push_str(&self.output[prev_len..]);
                                    self.output.truncate(prev_len);
                                    let retain_code =
                                        self.emit_val_rc_op(&lval_expr, dest_ty, true, "    ");
                                    self.output.push_str(&retain_code);
                                }
                                self.output.push_str("    pace_release(__aw); } else { ");
                                self.generate_lvalue(lval, locals);
                                let _ = writeln!(
                                    &mut self.output,
                                    " = ({}){}; }} }}",
                                    c_dest_ty, default_val
                                );
                            } else if Self::is_boxed_collection_ty(dest_ty)
                                || Self::is_primitive_opt(dest_ty).is_some()
                                || matches!(dest_ty, Ty::Float | Ty::Result(_, _))
                            {
                                self.output.push_str("{ void* __aw = ");
                                self.generate_rvalue(rval, locals, None);
                                self.output.push_str("; ");
                                self.generate_lvalue(lval, locals);
                                let _ = writeln!(&mut self.output, " = *({}*)__aw;", c_dest_ty);
                                if matches!(dest_ty, Ty::Struct(_) | Ty::Enum(_))
                                    && self.ty_has_rc_ownership(dest_ty)
                                {
                                    let mut lval_expr = String::new();
                                    let prev_len = self.output.len();
                                    self.generate_lvalue(lval, locals);
                                    lval_expr.push_str(&self.output[prev_len..]);
                                    self.output.truncate(prev_len);
                                    let retain_code =
                                        self.emit_val_rc_op(&lval_expr, dest_ty, true, "    ");
                                    self.output.push_str(&retain_code);
                                }
                                self.output.push_str("    pace_release(__aw); }\n");
                            } else {
                                self.generate_lvalue(lval, locals);
                                let _ = write!(&mut self.output, " = ({})(intptr_t)", c_dest_ty);
                                self.generate_rvalue(rval, locals, None);
                                self.output.push_str(";\n");
                            }
                            continue;
                        }
                        if matches!(rval, Rvalue::BuiltinCall(name, _) if name == "pace_list_pop" || name == "pace_list_remove_at")
                            && let Lvalue::Local(local) = lval
                        {
                            let dest_ty = &locals[local.0 as usize];
                            if Self::is_boxed_collection_ty(dest_ty) {
                                let c_dest_ty = self.emit_c_type(dest_ty);
                                self.output.push_str("{ void* __box = ");
                                self.generate_rvalue(rval, locals, None);
                                self.output.push_str("; ");
                                self.generate_lvalue(lval, locals);
                                let _ = writeln!(
                                    &mut self.output,
                                    " = *({}*)__box; pace_release(__box); }}",
                                    c_dest_ty
                                );
                                continue;
                            } else if let Ty::Optional(inner) = dest_ty
                                && Self::is_boxed_collection_ty(inner)
                            {
                                let c_dest_ty = self.emit_c_type(dest_ty);
                                let inner_c_ty = self.emit_c_type(inner);
                                let default_val = self.emit_c_default_val(dest_ty);
                                self.output.push_str("{ void* __box = ");
                                self.generate_rvalue(rval, locals, None);
                                self.output.push_str("; if (__box) { ");
                                self.generate_lvalue(lval, locals);
                                if let Some(sid) = Self::is_opt_struct(dest_ty) {
                                    let _ = writeln!(
                                        &mut self.output,
                                        " = (PaceOpt_struct_{}){{1, *({}*)__box}};",
                                        sid.0, inner_c_ty
                                    );
                                } else {
                                    let _ =
                                        writeln!(&mut self.output, " = *({}*)__box;", inner_c_ty);
                                }
                                self.output.push_str(" pace_release(__box); } else { ");
                                self.generate_lvalue(lval, locals);
                                let _ = writeln!(
                                    &mut self.output,
                                    " = ({}){}; }} }}",
                                    c_dest_ty, default_val
                                );
                                continue;
                            }
                        }
                        let resolved_lval_ty = self.resolve_lvalue_ty(lval, locals);
                        if let Some(ref dest_ty) = resolved_lval_ty
                            && let Some(opt_name) = Self::is_primitive_opt(dest_ty)
                        {
                            let found_helper = match opt_name {
                                "PaceOptFloat" => "pace_opt_float_from_found",
                                "PaceOptBool" => "pace_opt_bool_from_found",
                                _ => "pace_opt_int_from_found",
                            };
                            let is_niche_bool = opt_name == "PaceOptBool";
                            if let Rvalue::MapGet(map_local, key_local) = rval {
                                let is_opt_if_elem = !is_niche_bool
                                    && matches!(&locals[map_local.0 as usize], Ty::Map(_, e) if Self::is_opt_int_or_float(e));
                                let is_custom =
                                    matches!(&locals[key_local.0 as usize], Ty::Struct(_));
                                let key_suffix = match &locals[key_local.0 as usize] {
                                    Ty::String => "str",
                                    Ty::Float => "float",
                                    Ty::Struct(_) => "custom",
                                    _ => "int",
                                };
                                let key_arg = if is_custom {
                                    format!("(const void*)&_{}", key_local.0)
                                } else {
                                    format!("_{}", key_local.0)
                                };
                                if is_opt_if_elem {
                                    let val_expr = if opt_name == "PaceOptFloat" {
                                        "pace_ptr_to_float(__p)"
                                    } else {
                                        "(long long)(intptr_t)__p"
                                    };
                                    let _ = write!(
                                        &mut self.output,
                                        "    {{ int __found = 0; int __has = 0; void* __p = pace_map_get_{}_opt(_{}, {}, &__found, &__has); ",
                                        key_suffix, map_local.0, key_arg
                                    );
                                    self.generate_lvalue(lval, locals);
                                    let _ = writeln!(
                                        &mut self.output,
                                        " = (__found && __has) ? ({}){{1, {}}} : ({}){{0, 0}}; }}",
                                        opt_name, val_expr, opt_name
                                    );
                                    continue;
                                }
                                let found_fn = if is_niche_bool
                                    && matches!(&locals[map_local.0 as usize], Ty::Map(_, e) if Self::is_opt_bool(e))
                                {
                                    "pace_opt_bool_from_niche_found"
                                } else {
                                    found_helper
                                };
                                let _ = write!(
                                    &mut self.output,
                                    "    {{ int __found = 0; void* __p = pace_map_get_{}(_{}, {}, &__found); ",
                                    key_suffix, map_local.0, key_arg
                                );
                                self.generate_lvalue(lval, locals);
                                let _ =
                                    writeln!(&mut self.output, " = {}(__p, __found); }}", found_fn);
                                continue;
                            } else if let Rvalue::BuiltinCall(name, args) = rval
                                && (name == "pace_list_pop" || name == "pace_list_remove_at")
                                && let Some(list_local) = args.first()
                            {
                                let is_opt_if_elem = !is_niche_bool
                                    && matches!(&locals[list_local.0 as usize], Ty::List(e) if Self::is_opt_int_or_float(e));
                                if is_opt_if_elem {
                                    let val_expr = if opt_name == "PaceOptFloat" {
                                        "pace_ptr_to_float(__p)"
                                    } else {
                                        "(long long)(intptr_t)__p"
                                    };
                                    if name == "pace_list_pop" {
                                        let _ = write!(
                                            &mut self.output,
                                            "    {{ int __has = 0; void* __p = pace_list_pop_opt(_{}, &__has); ",
                                            list_local.0
                                        );
                                    } else {
                                        let _ = write!(
                                            &mut self.output,
                                            "    {{ int __has = 0; void* __p = pace_list_remove_at_opt(_{}, _{}, &__has); ",
                                            list_local.0, args[1].0
                                        );
                                    }
                                    self.generate_lvalue(lval, locals);
                                    let _ = writeln!(
                                        &mut self.output,
                                        " = __has ? ({}){{1, {}}} : ({}){{0, 0}}; }}",
                                        opt_name, val_expr, opt_name
                                    );
                                    continue;
                                }
                                let found_fn = if is_niche_bool
                                    && matches!(&locals[list_local.0 as usize], Ty::List(e) if Self::is_opt_bool(e))
                                {
                                    "pace_opt_bool_from_niche_found"
                                } else {
                                    found_helper
                                };
                                if name == "pace_list_pop" {
                                    let _ = write!(
                                        &mut self.output,
                                        "    {{ int __has = pace_list_len(_{}) > 0; void* __p = __has ? pace_list_pop(_{}) : NULL; ",
                                        list_local.0, list_local.0
                                    );
                                    self.generate_lvalue(lval, locals);
                                    let _ = writeln!(
                                        &mut self.output,
                                        " = {}(__p, __has); }}",
                                        found_fn
                                    );
                                } else {
                                    self.generate_lvalue(lval, locals);
                                    let _ = write!(&mut self.output, " = {}(", found_fn);
                                    self.generate_rvalue(rval, locals, None);
                                    self.output.push_str(", 1);\n");
                                }
                                continue;
                            } else if let Rvalue::ListGet(list_local, idx_local) = rval
                                && !is_niche_bool
                                && matches!(&locals[list_local.0 as usize], Ty::List(e) if Self::is_opt_int_or_float(e))
                            {
                                let val_expr = if opt_name == "PaceOptFloat" {
                                    "pace_ptr_to_float(__p)"
                                } else {
                                    "(long long)(intptr_t)__p"
                                };
                                let _ = write!(
                                    &mut self.output,
                                    "    {{ int __has = 0; void* __p = pace_list_get_opt(_{}, _{}, &__has); ",
                                    list_local.0, idx_local.0
                                );
                                self.generate_lvalue(lval, locals);
                                let _ = writeln!(
                                    &mut self.output,
                                    " = __has ? ({}){{1, {}}} : ({}){{0, 0}}; }}",
                                    opt_name, val_expr, opt_name
                                );
                                continue;
                            } else if let Rvalue::BuiltinCall(name, args) = rval
                                && (name.starts_with("pace_map_remove_")
                                    || name == "pace_map_bucket_val")
                                && args.len() == 2
                                && !is_niche_bool
                                && matches!(&locals[args[0].0 as usize], Ty::Map(_, e) if Self::is_opt_int_or_float(e))
                            {
                                let val_expr = if opt_name == "PaceOptFloat" {
                                    "pace_ptr_to_float(__p)"
                                } else {
                                    "(long long)(intptr_t)__p"
                                };
                                let _ = write!(
                                    &mut self.output,
                                    "    {{ int __has = 0; void* __p = {}_opt(_{}, _{}, &__has); ",
                                    name, args[0].0, args[1].0
                                );
                                self.generate_lvalue(lval, locals);
                                let _ = writeln!(
                                    &mut self.output,
                                    " = __has ? ({}){{1, {}}} : ({}){{0, 0}}; }}",
                                    opt_name, val_expr, opt_name
                                );
                                continue;
                            }
                        }
                        self.generate_lvalue(lval, locals);
                        self.output.push_str(" = ");
                        if let Some(ref dest_ty) = resolved_lval_ty {
                            if let Some(opt_name) = Self::is_primitive_opt(dest_ty) {
                                if matches!(rval, Rvalue::ListGet(_, _) | Rvalue::MapGet(_, _))
                                    || matches!(rval, Rvalue::BuiltinCall(name, _) if name == "pace_list_pop" || name == "pace_list_remove_at" || name.starts_with("pace_map_remove_") || name == "pace_map_bucket_key" || name == "pace_map_bucket_val")
                                {
                                    let is_boxed_elem = match rval {
                                        Rvalue::ListGet(coll, _) | Rvalue::MapGet(coll, _) => {
                                            match &locals[coll.0 as usize] {
                                                Ty::List(e) | Ty::Map(_, e) => {
                                                    Self::is_primitive_opt(e).is_some()
                                                }
                                                _ => false,
                                            }
                                        }
                                        Rvalue::BuiltinCall(name, args) => args
                                            .first()
                                            .is_some_and(|coll| match &locals[coll.0 as usize] {
                                                Ty::List(e) => Self::is_primitive_opt(e).is_some(),
                                                Ty::Map(k, v) => {
                                                    if name == "pace_map_bucket_key" {
                                                        Self::is_primitive_opt(k).is_some()
                                                    } else {
                                                        Self::is_primitive_opt(v).is_some()
                                                    }
                                                }
                                                _ => false,
                                            }),
                                        _ => false,
                                    };
                                    let is_take = matches!(
                                        rval,
                                        Rvalue::BuiltinCall(name, _)
                                            if name == "pace_list_pop" || name == "pace_list_remove_at" || name.starts_with("pace_map_remove_")
                                    );
                                    let helper = match opt_name {
                                        "PaceOptFloat" => {
                                            if is_boxed_elem {
                                                if is_take {
                                                    "pace_opt_float_from_ptr_take"
                                                } else {
                                                    "pace_opt_float_from_ptr"
                                                }
                                            } else {
                                                "pace_opt_float_from_unboxed_ptr"
                                            }
                                        }
                                        "PaceOptBool" => {
                                            if is_boxed_elem {
                                                "pace_opt_bool_from_niche_ptr"
                                            } else {
                                                "pace_opt_bool_from_ptr"
                                            }
                                        }
                                        _ => {
                                            if is_boxed_elem {
                                                if is_take {
                                                    "pace_opt_int_from_boxed_ptr_take"
                                                } else {
                                                    "pace_opt_int_from_boxed_ptr"
                                                }
                                            } else {
                                                "pace_opt_int_from_ptr"
                                            }
                                        }
                                    };
                                    let _ = write!(&mut self.output, "{}(", helper);
                                    self.generate_rvalue(rval, locals, None);
                                    self.output.push_str(");\n");
                                    continue;
                                } else if let Rvalue::Use(src) = rval {
                                    let src_ty = &locals[src.0 as usize];
                                    if matches!(src_ty, Ty::Optional(inner) if **inner == Ty::Void)
                                    {
                                        let _ =
                                            writeln!(&mut self.output, "({}){{0, 0}};", opt_name);
                                        continue;
                                    } else if Self::is_primitive_opt(src_ty).is_none() {
                                        let _ = writeln!(
                                            &mut self.output,
                                            "({}){{1, _{}}};",
                                            opt_name, src.0
                                        );
                                        continue;
                                    }
                                } else if matches!(rval, Rvalue::Constant(_)) {
                                    let _ = write!(&mut self.output, "({}){{1, ", opt_name);
                                    self.generate_rvalue(rval, locals, None);
                                    self.output.push_str("};\n");
                                    continue;
                                }
                            } else if matches!(dest_ty, Ty::Optional(inner) if Self::is_boxed_collection_ty(inner))
                            {
                                if let Rvalue::Use(src) = rval {
                                    let src_ty = &locals[src.0 as usize];
                                    if matches!(src_ty, Ty::Optional(inner) if **inner == Ty::Void)
                                    {
                                        let c_dest = self.emit_c_type(dest_ty);
                                        let default_val = self.emit_c_default_val(dest_ty);
                                        let _ = writeln!(
                                            &mut self.output,
                                            "({}){};",
                                            c_dest, default_val
                                        );
                                        continue;
                                    } else if Self::is_boxed_collection_ty(src_ty) {
                                        if let Some(sid) = Self::is_opt_struct(dest_ty) {
                                            let _ = writeln!(
                                                &mut self.output,
                                                "(PaceOpt_struct_{}){{1, _{}}};",
                                                sid.0, src.0
                                            );
                                        } else {
                                            let _ = writeln!(&mut self.output, "_{};", src.0);
                                        }
                                        continue;
                                    }
                                }
                            } else if matches!(dest_ty, Ty::Int | Ty::Float | Ty::Bool)
                                && matches!(rval, Rvalue::Use(_))
                            {
                                if let Rvalue::Use(src) = rval
                                    && Self::is_primitive_opt(&locals[src.0 as usize]).is_some()
                                {
                                    let _ = writeln!(&mut self.output, "_{}.value;", src.0);
                                    continue;
                                }
                            } else if Self::is_boxed_collection_ty(dest_ty)
                                && matches!(rval, Rvalue::Use(_))
                            {
                                if let Rvalue::Use(src) = rval
                                    && let src_ty = &locals[src.0 as usize]
                                    && Self::is_unboxed_value_opt(src_ty)
                                {
                                    if Self::is_opt_struct(src_ty).is_some() {
                                        let _ = writeln!(&mut self.output, "_{}.value;", src.0);
                                    } else {
                                        let _ = writeln!(&mut self.output, "_{};", src.0);
                                    }
                                    continue;
                                }
                            } else if let Ty::Class(dest_id) = dest_ty
                                && matches!(rval, Rvalue::Use(_))
                                && let Rvalue::Use(src) = rval
                                && let Ty::Class(src_id) = &locals[src.0 as usize]
                                && src_id != dest_id
                            {
                                let c_dest_ty = self.emit_c_type(dest_ty);
                                let _ = writeln!(&mut self.output, "({}) _{};", c_dest_ty, src.0);
                                continue;
                            }
                            if matches!(rval, Rvalue::ResultOk(_) | Rvalue::ResultErr(_)) {
                                let c_dest_ty = self.emit_c_type(dest_ty);
                                if c_dest_ty.contains('*') {
                                    let _ = write!(&mut self.output, "({})", c_dest_ty);
                                } else if Self::is_boxed_collection_ty(dest_ty)
                                    || Self::is_primitive_opt(dest_ty).is_some()
                                    || matches!(dest_ty, Ty::Float | Ty::Result(_, _))
                                {
                                    let _ = write!(&mut self.output, "*({}*)", c_dest_ty);
                                } else {
                                    let _ = write!(&mut self.output, "({})(intptr_t)", c_dest_ty);
                                }
                            } else if matches!(rval, Rvalue::ListGet(_, _) | Rvalue::MapGet(_, _))
                                || matches!(rval, Rvalue::BuiltinCall(name, _) if name == "pace_list_pop" || name == "pace_list_remove_at" || name.starts_with("pace_map_remove_") || name == "pace_map_bucket_key" || name == "pace_map_bucket_val")
                            {
                                let c_dest_ty = self.emit_c_type(dest_ty);
                                if matches!(dest_ty, Ty::Float) {
                                    self.output.push_str("pace_ptr_to_float(");
                                    self.generate_rvalue(rval, locals, Some(dest_ty));
                                    self.output.push_str(");\n");
                                    continue;
                                } else if Self::is_boxed_collection_ty(dest_ty) {
                                    let _ = write!(&mut self.output, "*({}*)", c_dest_ty);
                                } else if let Ty::Optional(inner) = dest_ty
                                    && Self::is_boxed_collection_ty(inner)
                                {
                                    let inner_c_ty = self.emit_c_type(inner);
                                    let default_val = self.emit_c_default_val(dest_ty);
                                    let is_take = matches!(
                                        rval,
                                        Rvalue::BuiltinCall(name, _)
                                            if name == "pace_list_pop"
                                                || name == "pace_list_remove_at"
                                                || name.starts_with("pace_map_remove_")
                                    );
                                    self.output.push_str("({ void* __opt_p = ");
                                    self.generate_rvalue(rval, locals, None);
                                    if let Some(sid) = Self::is_opt_struct(dest_ty) {
                                        let _ = write!(
                                            &mut self.output,
                                            "; {} __opt_r = __opt_p ? (PaceOpt_struct_{}){{1, *({}*)__opt_p}} : ({}){};",
                                            c_dest_ty, sid.0, inner_c_ty, c_dest_ty, default_val
                                        );
                                    } else {
                                        let _ = write!(
                                            &mut self.output,
                                            "; {} __opt_r = __opt_p ? *({}*)__opt_p : ({}){};",
                                            c_dest_ty, inner_c_ty, c_dest_ty, default_val
                                        );
                                    }
                                    if is_take {
                                        self.output
                                            .push_str(" if (__opt_p) pace_release(__opt_p);");
                                    }
                                    self.output.push_str(" __opt_r; });\n");
                                    continue;
                                } else if !c_dest_ty.contains('*') {
                                    let _ = write!(&mut self.output, "({})(intptr_t)", c_dest_ty);
                                } else {
                                    let _ = write!(&mut self.output, "({})", c_dest_ty);
                                }
                            }
                        }
                    }

                    let dest_ty = self.resolve_lvalue_ty(lval, locals);
                    self.generate_rvalue(rval, locals, dest_ty.as_ref());
                    self.output.push_str(";\n");
                }
                Statement::Retain(lval) => match self.resolve_lvalue_ty(lval, locals) {
                    Some(Ty::Struct(id)) => {
                        if self.ty_has_rc_ownership(&Ty::Struct(id)) {
                            let _ =
                                write!(&mut self.output, "    pace_struct_{}_retain_val(", id.0);
                            self.generate_lvalue(lval, locals);
                            self.output.push_str(");\n");
                        }
                    }
                    Some(Ty::Enum(id)) => {
                        if self.ty_has_rc_ownership(&Ty::Enum(id)) {
                            let _ = write!(&mut self.output, "    pace_enum_{}_retain_val(", id.0);
                            self.generate_lvalue(lval, locals);
                            self.output.push_str(");\n");
                        }
                    }
                    Some(Ty::Result(ok, err)) => {
                        if Self::is_result_payload_arc_ptr(&ok)
                            || Self::is_result_payload_arc_ptr(&err)
                        {
                            self.emit_result_rc_op(lval, locals, &ok, &err, true);
                        }
                    }
                    Some(ref ty) if Self::is_unboxed_value_opt(ty) => {
                        if self.ty_has_rc_ownership(ty) {
                            let mut expr = String::new();
                            let prev_len = self.output.len();
                            self.generate_lvalue(lval, locals);
                            expr.push_str(&self.output[prev_len..]);
                            self.output.truncate(prev_len);
                            let code = self.emit_val_rc_op(&expr, ty, true, "    ");
                            self.output.push_str(&code);
                        }
                    }
                    Some(Ty::Weak(_)) => {
                        self.output.push_str("    pace_weak_retain(");
                        self.generate_lvalue(lval, locals);
                        self.output.push_str(");\n");
                    }
                    _ => {
                        let use_local = self.program_is_single_threaded
                            || matches!(
                                lval,
                                Lvalue::Local(l) if self.current_fn_thread_local.contains(l)
                            );
                        if use_local {
                            self.output.push_str("    pace_retain_local(");
                        } else {
                            self.output.push_str("    pace_retain(");
                        }
                        self.generate_lvalue(lval, locals);
                        self.output.push_str(");\n");
                    }
                },
                Statement::Release(lval) => match self.resolve_lvalue_ty(lval, locals) {
                    Some(Ty::Struct(id)) => {
                        if self.ty_has_rc_ownership(&Ty::Struct(id)) {
                            let _ =
                                write!(&mut self.output, "    pace_struct_{}_release_val(", id.0);
                            self.generate_lvalue(lval, locals);
                            self.output.push_str(");\n");
                        }
                    }
                    Some(Ty::Enum(id)) => {
                        if self.ty_has_rc_ownership(&Ty::Enum(id)) {
                            let _ = write!(&mut self.output, "    pace_enum_{}_release_val(", id.0);
                            self.generate_lvalue(lval, locals);
                            self.output.push_str(");\n");
                        }
                    }
                    Some(Ty::Result(ok, err)) => {
                        if Self::is_result_payload_arc_ptr(&ok)
                            || Self::is_result_payload_arc_ptr(&err)
                        {
                            self.emit_result_rc_op(lval, locals, &ok, &err, false);
                        }
                    }
                    Some(ref ty) if Self::is_unboxed_value_opt(ty) => {
                        if self.ty_has_rc_ownership(ty) {
                            let mut expr = String::new();
                            let prev_len = self.output.len();
                            self.generate_lvalue(lval, locals);
                            expr.push_str(&self.output[prev_len..]);
                            self.output.truncate(prev_len);
                            let code = self.emit_val_rc_op(&expr, ty, false, "    ");
                            self.output.push_str(&code);
                        }
                    }
                    Some(Ty::Weak(_)) => {
                        self.output.push_str("    pace_weak_release(");
                        self.generate_lvalue(lval, locals);
                        self.output.push_str(");\n");
                    }
                    _ => {
                        let use_local = self.program_is_single_threaded
                            || matches!(
                                lval,
                                Lvalue::Local(l) if self.current_fn_thread_local.contains(l)
                            );
                        if use_local {
                            self.output.push_str("    pace_release_local(");
                        } else {
                            self.output.push_str("    pace_release(");
                        }
                        self.generate_lvalue(lval, locals);
                        self.output.push_str(");\n");
                    }
                },
                Statement::GlobalWrite(name, local) => {
                    let val_ty = &locals[local.0 as usize];
                    if Self::is_class_deinit_release_ty(val_ty) {
                        let rel_fn = Self::release_fn_for_ty(val_ty);
                        let _ = writeln!(&mut self.output, "    {}({});", rel_fn, name);
                    }
                    let _ = writeln!(&mut self.output, "    {} = _{};", name, local.0);
                }
                Statement::BoxSet(cell, val) => {
                    let val_ty = &locals[val.0 as usize];
                    let c_ty = self.emit_c_type(val_ty);
                    if Self::is_class_deinit_release_ty(val_ty) {
                        let rel_fn = Self::release_fn_for_ty(val_ty);
                        let _ = writeln!(&mut self.output, "    {}(*(void**)_{});", rel_fn, cell.0);
                    }
                    let _ = writeln!(
                        &mut self.output,
                        "    *({}*)_{} = _{};",
                        c_ty, cell.0, val.0
                    );
                }
                Statement::Line(span) => {
                    self.emit_line_directive(*span, source_map);
                }
            }
        }
    }

    fn emit_result_rc_op(
        &mut self,
        lval: &Lvalue,
        locals: &[Ty],
        ok: &Ty,
        err: &Ty,
        is_retain: bool,
    ) {
        let ok_rc = Self::is_result_payload_arc_ptr(ok);
        let err_rc = Self::is_result_payload_arc_ptr(err);
        let op = if is_retain {
            "pace_retain"
        } else {
            "pace_release"
        };
        self.output.push_str("    { PaceResult __r = ");
        self.generate_lvalue(lval, locals);
        self.output.push_str("; ");
        if ok_rc && err_rc {
            let _ = writeln!(
                &mut self.output,
                "if (__r.is_ok == 1) {{ {}(__r.value); }} else if (__r.is_ok == 0) {{ {}(__r.error); }} }}",
                op, op
            );
        } else if ok_rc {
            let _ = writeln!(
                &mut self.output,
                "if (__r.is_ok == 1) {{ {}(__r.value); }} }}",
                op
            );
        } else {
            let _ = writeln!(
                &mut self.output,
                "if (__r.is_ok == 0) {{ {}(__r.error); }} }}",
                op
            );
        }
    }

    fn resolve_lvalue_ty(&self, lval: &Lvalue, locals: &[Ty]) -> Option<Ty> {
        match lval {
            Lvalue::Local(local) => Some(locals[local.0 as usize].clone()),
            Lvalue::FieldAccess(obj, field) => {
                let fields = match &locals[obj.0 as usize] {
                    Ty::Struct(id) => self.struct_defs.get(id),
                    Ty::Class(id) | Ty::Actor(id) => self.class_defs.get(id),
                    _ => None,
                };
                fields.and_then(|fs| fs.iter().find(|f| &f.name == field).map(|f| f.ty.clone()))
            }
            Lvalue::EnumFieldAccess(_, _, _) => None,
        }
    }

    fn generate_lvalue(&mut self, lval: &Lvalue, locals: &[Ty]) {
        match lval {
            Lvalue::Local(local) => {
                let _ = write!(&mut self.output, "_{}", local.0);
            }
            Lvalue::FieldAccess(obj, field) => {
                let is_ptr = matches!(locals[obj.0 as usize], Ty::Class(_) | Ty::Actor(_));
                if is_ptr {
                    let _ = write!(&mut self.output, "_{}->{}", obj.0, field);
                } else {
                    let _ = write!(&mut self.output, "_{}.{}", obj.0, field);
                }
            }
            Lvalue::EnumFieldAccess(obj, variant_name, field) => {
                let _ = write!(
                    &mut self.output,
                    "_{}.payload.{}.{}",
                    obj.0, variant_name, field
                );
            }
        }
    }
}

#[cfg(test)]
mod literal_tests {
    use super::rvalue::format_c_int_literal;

    #[test]
    fn test_format_c_int_literal() {
        assert_eq!(format_c_int_literal("1_000_000"), "1000000");
        assert_eq!(format_c_int_literal("0xFF_00"), "0xFF00");
        assert_eq!(format_c_int_literal("0b1010_0101"), "165");
        assert_eq!(format_c_int_literal("-0b1010"), "-10");
        assert_eq!(format_c_int_literal("0o755"), "493");
        assert_eq!(format_c_int_literal("-0o10"), "-8");
    }
}
