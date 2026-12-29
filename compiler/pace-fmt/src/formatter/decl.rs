use pace_ast::{Decl, GenericParam, ImportFilter, Type};

use super::Formatter;

impl Formatter {
    pub(super) fn format_decl(&mut self, decl: &Decl) {
        self.print_pending_comments_before(decl.span());
        self.write_indent();
        match decl {
            Decl::Import {
                path,
                alias,
                filter,
                is_export,
                annotations,
                ..
            } => {
                if !annotations.is_empty() {
                    self.format_annotations(annotations);
                    self.write_indent();
                }
                if *is_export {
                    self.write("export ");
                }
                self.write("import ");
                let path_str = path
                    .iter()
                    .map(|i| i.name.as_str())
                    .collect::<Vec<_>>()
                    .join(".");
                self.write(&path_str);
                if let Some(a) = alias {
                    self.write(" as ");
                    self.write(&a.name);
                }
                if let Some(f) = filter {
                    match f {
                        ImportFilter::Wildcard(_) => {
                            self.write(" { * }");
                        }
                        ImportFilter::Named(items) => {
                            let formatted: Vec<String> = items
                                .iter()
                                .map(|item| match &item.alias {
                                    Some(al) => format!("{} as {}", item.name.name, al.name),
                                    None => item.name.name.to_string(),
                                })
                                .collect();
                            let inline = formatted.join(", ");
                            if items.len() <= 4 && path_str.len() + inline.len() <= 72 {
                                self.write(" { ");
                                self.write(&inline);
                                self.write(" }");
                            } else {
                                self.write(" {\n");
                                self.indent();
                                for entry in &formatted {
                                    self.write_indent();
                                    self.write(entry);
                                    self.write(",\n");
                                }
                                self.dedent();
                                self.write_indent();
                                self.write("}");
                            }
                        }
                    }
                }
                self.newline();
            }
            Decl::Let {
                name,
                ty,
                value,
                is_private,
                ..
            } => {
                if !*is_private {
                    self.write("export ");
                }
                self.write("let ");
                self.write(&name.name);
                if let Some(t) = ty {
                    self.write(": ");
                    self.format_type(t);
                }
                if let Some(v) = value {
                    self.write(" = ");
                    self.format_expr(v);
                }
                self.newline();
            }
            Decl::Var {
                name,
                ty,
                value,
                is_private,
                ..
            } => {
                if !*is_private {
                    self.write("export ");
                }
                self.write("var ");
                self.write(&name.name);
                if let Some(t) = ty {
                    self.write(": ");
                    self.format_type(t);
                }
                if let Some(v) = value {
                    self.write(" = ");
                    self.format_expr(v);
                }
                self.newline();
            }
            Decl::Const {
                name,
                ty,
                value,
                is_private,
                ..
            } => {
                if !*is_private {
                    self.write("export ");
                }
                self.write("const ");
                self.write(&name.name);
                if let Some(t) = ty {
                    self.write(": ");
                    self.format_type(t);
                }
                self.write(" = ");
                self.format_expr(value);
                self.newline();
            }
            Decl::ExternConst {
                name,
                ty,
                is_private,
                annotations,
                ..
            } => {
                self.format_annotations(annotations);
                if !*is_private {
                    self.write("export ");
                }
                self.write("extern const ");
                self.write(&name.name);
                self.write(": ");
                self.format_type(ty);
                self.newline();
            }
            Decl::ExternBlock {
                abi,
                items,
                is_private,
                annotations,
                ..
            } => {
                self.format_annotations(annotations);
                if !*is_private {
                    self.write("export ");
                }
                self.write("extern ");
                if let Some(abi) = abi {
                    self.write("\"");
                    self.write(abi);
                    self.write("\" ");
                }
                self.write("{\n");
                self.indent();
                for item in items {
                    match item {
                        Decl::ExternConst {
                            name,
                            ty,
                            is_private: item_priv,
                            annotations: item_annots,
                            ..
                        } => {
                            self.write_indent();
                            self.format_annotations(item_annots);
                            if !*item_priv {
                                self.write("export ");
                            }
                            self.write("const ");
                            self.write(&name.name);
                            self.write(": ");
                            self.format_type(ty);
                            self.newline();
                        }
                        Decl::Function {
                            name,
                            generic_params,
                            params,
                            return_type,
                            is_private: item_priv,
                            annotations: item_annots,
                            ..
                        } => {
                            self.write_indent();
                            self.format_annotations(item_annots);
                            if !*item_priv {
                                self.write("export ");
                            }
                            self.write("fn ");
                            self.write(&name.name);
                            if let Some(gps) = generic_params {
                                self.format_generic_params(gps);
                            }
                            self.format_delimited_items(
                                "(",
                                ")",
                                params,
                                false,
                                |f, (p_name, p_ty)| {
                                    f.write(&p_name.name);
                                    f.write(": ");
                                    f.format_type(p_ty);
                                },
                            );
                            if let Some(rt) = return_type {
                                self.write(" -> ");
                                self.format_type(rt);
                            }
                            self.newline();
                        }
                        _ => {}
                    }
                }
                self.dedent();
                self.write_indent();
                self.write("}\n");
            }
            Decl::Function {
                name,
                generic_params,
                params,
                param_defaults,
                return_type,
                body,
                is_static,
                is_async,
                is_extern,
                is_unsafe,
                is_private,
                annotations,
                ..
            } => {
                self.format_annotations(annotations);
                if self.in_type_body {
                    if *is_private {
                        self.write("private ");
                    }
                } else if !*is_private {
                    self.write("export ");
                }
                if *is_static {
                    self.write("static ");
                }
                if *is_unsafe {
                    self.write("unsafe ");
                }
                if *is_async {
                    self.write("async ");
                }
                if *is_extern {
                    self.write("extern ");
                }
                self.write("fn ");
                self.write(&name.name);
                if let Some(gps) = generic_params {
                    self.format_generic_params(gps);
                }
                let param_items: Vec<_> = params
                    .iter()
                    .enumerate()
                    .map(|(i, (p_name, p_ty))| {
                        (p_name, p_ty, param_defaults.get(i).and_then(|d| d.as_ref()))
                    })
                    .collect();
                self.format_delimited_items(
                    "(",
                    ")",
                    &param_items,
                    false,
                    |f, (p_name, p_ty, def_expr)| {
                        f.write(&p_name.name);
                        f.write(": ");
                        f.format_type(p_ty);
                        if let Some(def_expr) = def_expr {
                            f.write(" = ");
                            f.format_expr(def_expr);
                        }
                    },
                );
                if let Some(rt) = return_type {
                    self.write(" -> ");
                    self.format_type(rt);
                }
                let is_bodiless = body.statements.is_empty() && body.span.start == body.span.end;
                if *is_extern || is_bodiless {
                    self.newline();
                } else {
                    self.write(" ");
                    self.format_block(body);
                    self.newline();
                }
            }
            Decl::Struct {
                name,
                generic_params,
                with,
                fields,
                static_fields,
                const_fields,
                methods,
                is_private,
                annotations,
                ..
            } => {
                self.format_annotations(annotations);
                if !*is_private {
                    self.write("export ");
                }
                self.write("struct ");
                self.write(&name.name);
                if let Some(gps) = generic_params {
                    self.format_generic_params(gps);
                }
                if !with.is_empty() {
                    self.write(" with ");
                    let traits = with
                        .iter()
                        .map(|i| i.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    self.write(&traits);
                }
                self.write(" {\n");
                self.indent();

                for pace_ast::ConstFieldDef {
                    name: c_name,
                    ty: c_ty,
                    value: c_val,
                    is_private,
                } in const_fields
                {
                    self.print_pending_comments_before(c_name.span);
                    self.write_indent();
                    if *is_private {
                        self.write("private ");
                    }
                    self.write("const ");
                    self.write(&c_name.name);
                    self.write(": ");
                    self.format_type(c_ty);
                    self.write(" = ");
                    self.format_expr(c_val);
                    self.newline();
                }
                for pace_ast::StaticFieldDef {
                    name: s_name,
                    ty: s_ty,
                    value: s_val,
                    is_private,
                } in static_fields
                {
                    self.print_pending_comments_before(s_name.span);
                    self.write_indent();
                    if *is_private {
                        self.write("private ");
                    }
                    self.write("static ");
                    self.write(&s_name.name);
                    self.write(": ");
                    self.format_type(s_ty);
                    self.write(" = ");
                    self.format_expr(s_val);
                    self.newline();
                }
                for pace_ast::FieldDef {
                    name: f_name,
                    ty: f_ty,
                    default_value: f_val,
                    is_mut,
                    is_private,
                    annotations: f_annots,
                } in fields
                {
                    for ann in f_annots {
                        self.write_indent();
                        self.write("@");
                        self.write(&ann.name.name);
                        self.newline();
                    }
                    self.print_pending_comments_before(f_name.span);
                    self.write_indent();
                    if *is_private {
                        self.write("private ");
                    }
                    if !*is_mut {
                        self.write("let ");
                    } else {
                        self.write("var ");
                    }
                    self.write(&f_name.name);
                    self.write(": ");
                    self.format_type(f_ty);
                    if let Some(v) = f_val {
                        self.write(" = ");
                        self.format_expr(v);
                    }
                    self.newline();
                }
                self.in_type_body = true;
                for m in methods {
                    self.newline(); // extra space before methods
                    self.format_decl(m);
                }
                self.in_type_body = false;

                self.dedent();
                self.write_indent();
                self.write("}\n");
            }
            Decl::Class {
                name,
                generic_params,
                with,
                fields,
                static_fields,
                const_fields,
                methods,
                is_private,
                annotations,
                ..
            } => {
                self.format_annotations(annotations);
                if !*is_private {
                    self.write("export ");
                }
                self.write("class ");
                self.write(&name.name);
                if let Some(gps) = generic_params {
                    self.format_generic_params(gps);
                }
                if !with.is_empty() {
                    self.write(" with ");
                    let traits = with
                        .iter()
                        .map(|i| i.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    self.write(&traits);
                }
                self.write(" {\n");
                self.indent();

                for pace_ast::ConstFieldDef {
                    name: c_name,
                    ty: c_ty,
                    value: c_val,
                    is_private,
                } in const_fields
                {
                    self.print_pending_comments_before(c_name.span);
                    self.write_indent();
                    if *is_private {
                        self.write("private ");
                    }
                    self.write("const ");
                    self.write(&c_name.name);
                    self.write(": ");
                    self.format_type(c_ty);
                    self.write(" = ");
                    self.format_expr(c_val);
                    self.newline();
                }
                for pace_ast::StaticFieldDef {
                    name: s_name,
                    ty: s_ty,
                    value: s_val,
                    is_private,
                } in static_fields
                {
                    self.print_pending_comments_before(s_name.span);
                    self.write_indent();
                    if *is_private {
                        self.write("private ");
                    }
                    self.write("static ");
                    self.write(&s_name.name);
                    self.write(": ");
                    self.format_type(s_ty);
                    self.write(" = ");
                    self.format_expr(s_val);
                    self.newline();
                }
                for pace_ast::FieldDef {
                    name: f_name,
                    ty: f_ty,
                    default_value: f_val,
                    is_mut,
                    is_private,
                    annotations: f_annots,
                } in fields
                {
                    for ann in f_annots {
                        self.write_indent();
                        self.write("@");
                        self.write(&ann.name.name);
                        self.newline();
                    }
                    self.print_pending_comments_before(f_name.span);
                    self.write_indent();
                    if *is_private {
                        self.write("private ");
                    }
                    if !*is_mut {
                        self.write("let ");
                    } else {
                        self.write("var ");
                    }
                    self.write(&f_name.name);
                    self.write(": ");
                    self.format_type(f_ty);
                    if let Some(v) = f_val {
                        self.write(" = ");
                        self.format_expr(v);
                    }
                    self.newline();
                }
                self.in_type_body = true;
                for m in methods {
                    self.newline();
                    self.format_decl(m);
                }
                self.in_type_body = false;

                self.dedent();
                self.write_indent();
                self.write("}\n");
            }

            Decl::Actor {
                name,
                generic_params,
                with,
                fields,
                methods,
                is_private,
                annotations,
                ..
            } => {
                self.format_annotations(annotations);
                if !*is_private {
                    self.write("export ");
                }
                self.write("actor ");
                self.write(&name.name);
                if let Some(gp) = generic_params {
                    self.format_generic_params(gp);
                }
                if !with.is_empty() {
                    self.write(" with ");
                    let traits = with
                        .iter()
                        .map(|i| i.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    self.write(&traits);
                }
                self.write(" {\n");
                self.indent();

                for pace_ast::FieldDef {
                    name: f_name,
                    ty: f_ty,
                    default_value: f_val,
                    is_mut,
                    is_private,
                    annotations: f_annots,
                } in fields
                {
                    for ann in f_annots {
                        self.write_indent();
                        self.write("@");
                        self.write(&ann.name.name);
                        self.newline();
                    }
                    self.print_pending_comments_before(f_name.span);
                    self.write_indent();
                    if *is_private {
                        self.write("private ");
                    }
                    if *is_mut {
                        self.write("var ");
                    } else {
                        self.write("let ");
                    }
                    self.write(&f_name.name);
                    self.write(": ");
                    self.format_type(f_ty);
                    if let Some(val) = f_val {
                        self.write(" = ");
                        self.format_expr(val);
                    }
                    self.newline();
                }

                if !fields.is_empty() && !methods.is_empty() {
                    self.newline();
                }

                self.in_type_body = true;
                for (i, m) in methods.iter().enumerate() {
                    self.format_decl(m);
                    if i < methods.len() - 1 {
                        self.newline();
                    }
                }
                self.in_type_body = false;

                self.dedent();
                self.write_indent();
                self.write("}\n");
            }

            Decl::Trait {
                name,
                generic_params,
                methods,
                is_private,
                annotations,
                ..
            } => {
                self.format_annotations(annotations);
                if !*is_private {
                    self.write("export ");
                }
                self.write("trait ");
                self.write(&name.name);
                if let Some(gps) = generic_params {
                    self.format_generic_params(gps);
                }
                self.write(" {\n");
                self.indent();
                self.in_type_body = true;
                for m in methods {
                    self.format_decl(m);
                }
                self.in_type_body = false;
                self.dedent();
                self.write_indent();
                self.write("}\n");
            }
            Decl::Extension {
                name,
                generic_params,
                target_type,
                with,
                methods,
                is_private,
                annotations,
                ..
            } => {
                self.format_annotations(annotations);
                if !*is_private {
                    self.write("export ");
                }
                self.write("extension");
                if let Some(ext_name) = name {
                    self.write(" ");
                    self.write(&ext_name.name);
                }
                if let Some(gps) = generic_params {
                    self.format_generic_params(gps);
                }
                self.write(" on ");
                self.format_type(target_type);
                if !with.is_empty() {
                    self.write(" with ");
                    for (i, w) in with.iter().enumerate() {
                        if i > 0 {
                            self.write(", ");
                        }
                        self.write(&w.name);
                    }
                }
                self.write(" {\n");
                self.indent();
                self.in_type_body = true;
                for m in methods {
                    self.format_decl(m);
                }
                self.in_type_body = false;
                self.dedent();
                self.write_indent();
                self.write("}\n");
            }
            Decl::Enum {
                name,
                generic_params,
                variants,
                is_private,
                annotations,
                ..
            } => {
                self.format_annotations(annotations);
                if !*is_private {
                    self.write("export ");
                }
                self.write("enum ");
                self.write(&name.name);
                if let Some(gps) = generic_params {
                    self.format_generic_params(gps);
                }
                self.write(" {\n");
                self.indent();
                for var in variants.iter() {
                    self.write_indent();
                    self.write(&var.name.name);
                    if let Some(fields) = &var.fields {
                        self.write("(");
                        for (j, (f_name, f_ty)) in fields.iter().enumerate() {
                            if j > 0 {
                                self.write(", ");
                            }
                            self.write(&f_name.name);
                            self.write(": ");
                            self.format_type(f_ty);
                        }
                        self.write(")");
                    }
                    self.newline();
                }
                self.dedent();
                self.write_indent();
                self.write("}\n");
            }
            Decl::TypeAlias {
                name,
                generic_params,
                ty,
                is_private,
                annotations,
                ..
            } => {
                self.format_annotations(annotations);
                if !*is_private {
                    self.write("export ");
                }
                self.write("type ");
                self.write(&name.name);
                if let Some(gps) = generic_params {
                    self.format_generic_params(gps);
                }
                self.write(" = ");
                self.format_type(ty);
                self.write("\n");
            }
            Decl::Expr(expr, _) => {
                self.format_expr(expr);
                self.newline();
            }
        }
    }

    fn format_annotations(&mut self, annotations: &[pace_ast::Annotation]) {
        for ann in annotations {
            self.write("@");
            self.write(&ann.name.name);
            if let Some(args) = &ann.args {
                self.write("(");
                for (i, arg) in args.iter().enumerate() {
                    if i > 0 {
                        self.write(", ");
                    }
                    if let Some(lbl) = &arg.label {
                        self.write(&lbl.name);
                        if ann.name.name.as_str() == "cfg" {
                            self.write(" = ");
                        } else {
                            self.write(": ");
                        }
                    }
                    self.format_expr(&arg.expr);
                }
                self.write(")");
            }
            self.newline();
            self.write_indent();
        }
    }

    fn format_generic_params(&mut self, params: &[GenericParam]) {
        self.write("<");
        for (i, p) in params.iter().enumerate() {
            if i > 0 {
                self.write(", ");
            }
            self.write(&p.name.name);
            if !p.trait_bounds.is_empty() {
                self.write(": ");
                for (j, bound) in p.trait_bounds.iter().enumerate() {
                    if j > 0 {
                        self.write(" + ");
                    }
                    self.format_type(bound);
                }
            }
            if let Some(def) = &p.default {
                self.write(" = ");
                self.format_type(def);
            }
        }
        self.write(">");
    }

    pub(super) fn format_type(&mut self, ty: &Type) {
        match ty {
            Type::Named(ident) => self.write(&ident.name),
            Type::Generic(base, args, _) => {
                self.format_type(base);
                self.write("<");
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        self.write(", ");
                    }
                    self.format_type(a);
                }
                self.write(">");
            }
            Type::Optional(inner, _) => {
                let needs_parens = matches!(inner.as_ref(), Type::Closure(..));
                if needs_parens {
                    self.write("(");
                }
                self.format_type(inner);
                if needs_parens {
                    self.write(")");
                }
                self.write("?");
            }
            Type::Closure(params, ret, _) => {
                self.write("(");
                for (i, p) in params.iter().enumerate() {
                    if i > 0 {
                        self.write(", ");
                    }
                    self.format_type(p);
                }
                self.write(") -> ");
                self.format_type(ret);
            }
            Type::Tuple(elems, _) => {
                self.write("(");
                for (i, e) in elems.iter().enumerate() {
                    if i > 0 {
                        self.write(", ");
                    }
                    self.format_type(e);
                }
                self.write(")");
            }
            Type::Array(elem, len, _) => {
                self.write("[");
                self.format_type(elem);
                self.write(&format!("; {}]", len));
            }
            Type::DynTrait(inner, _) => {
                self.write("dyn ");
                self.format_type(inner);
            }
        }
    }
}
