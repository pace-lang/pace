use pace_ast::{BinaryOp, Expr, MatchArm, Pattern};

use super::Formatter;

impl Formatter {
    pub(super) fn format_expr(&mut self, expr: &Expr) {
        match expr {
            Expr::IntLiteral(val, _) => self.write(val),
            Expr::FloatLiteral(val, _) => self.write(val),
            Expr::StringLiteral(val, _) => {
                self.write(val);
            }
            Expr::InterpolatedString(exprs, _) => {
                self.write("\"");
                for expr in exprs {
                    if let Expr::StringLiteral(val, _) = expr {
                        let inner = val
                            .strip_prefix('"')
                            .and_then(|s| s.strip_suffix('"'))
                            .unwrap_or(val);
                        self.write(&inner.replace('$', "\\$"));
                    } else {
                        self.write("${");
                        self.format_expr(expr);
                        self.write("}");
                    }
                }
                self.write("\"");
            }
            Expr::Null(_) => self.write("null"),
            Expr::Ident(ident, generic_args) => {
                self.write(&ident.name);
                if let Some(args) = generic_args {
                    self.write("<");
                    for (i, a) in args.iter().enumerate() {
                        if i > 0 {
                            self.write(", ");
                        }
                        self.format_type(a);
                    }
                    self.write(">");
                }
            }
            Expr::Binary {
                left, op, right, ..
            } => {
                let prec = Self::binary_precedence(*op);
                let left_paren = match left.as_ref() {
                    Expr::Binary { op: lop, .. } => Self::binary_precedence(*lop) < prec,
                    Expr::Is { .. } | Expr::AsOpt { .. } => 8 < prec,
                    Expr::Catch { .. } => 3 < prec,
                    Expr::Assign { .. } | Expr::Closure { .. } => true,
                    _ => false,
                };
                let right_paren = match right.as_ref() {
                    Expr::Binary { op: rop, .. } => {
                        let rp = Self::binary_precedence(*rop);
                        rp < prec
                            || (rp == prec
                                && !matches!(
                                    op,
                                    BinaryOp::Add | BinaryOp::Mul | BinaryOp::And | BinaryOp::Or
                                ))
                    }
                    Expr::Is { .. } | Expr::AsOpt { .. } => 8 <= prec,
                    Expr::Catch { .. } => 3 <= prec,
                    Expr::Assign { .. } | Expr::Closure { .. } => true,
                    _ => false,
                };
                self.format_expr_paren(left, left_paren);
                self.write(" ");
                self.write(match op {
                    BinaryOp::Add => "+",
                    BinaryOp::Sub => "-",
                    BinaryOp::Mul => "*",
                    BinaryOp::Div => "/",
                    BinaryOp::Mod => "%",
                    BinaryOp::EqEq => "==",
                    BinaryOp::NotEq => "!=",
                    BinaryOp::Gt => ">",
                    BinaryOp::Lt => "<",
                    BinaryOp::GtEq => ">=",
                    BinaryOp::LtEq => "<=",
                    BinaryOp::NullCoalesce => "??",
                    BinaryOp::And => "&&",
                    BinaryOp::Or => "||",
                    BinaryOp::BitAnd => "&",
                    BinaryOp::BitOr => "|",
                    BinaryOp::BitXor => "^",
                    BinaryOp::Shl => "<<",
                    BinaryOp::Shr => ">>",
                });
                self.write(" ");
                self.format_expr_paren(right, right_paren);
            }
            Expr::Unary { op, expr, .. } => {
                self.write(match op {
                    pace_ast::UnaryOp::Neg => "-",
                    pace_ast::UnaryOp::Not => "!",
                });
                let needs_paren = matches!(
                    expr.as_ref(),
                    Expr::Binary { .. }
                        | Expr::Assign { .. }
                        | Expr::Closure { .. }
                        | Expr::Is { .. }
                        | Expr::AsOpt { .. }
                        | Expr::Catch { .. }
                );
                self.format_expr_paren(expr, needs_paren);
            }
            Expr::MemberAccess { object, member, .. } => {
                self.format_expr_paren(object, Self::is_low_prec_expr(object));
                self.write(".");
                let name = member.name.as_str();
                if let Some(idx) = name.strip_prefix('_')
                    && !idx.is_empty()
                    && idx.bytes().all(|b| b.is_ascii_digit())
                {
                    self.write(idx);
                } else {
                    self.write(name);
                }
            }
            Expr::OptionalMemberAccess { object, member, .. } => {
                self.format_expr_paren(object, Self::is_low_prec_expr(object));
                self.write("?.");
                let name = member.name.as_str();
                if let Some(idx) = name.strip_prefix('_')
                    && !idx.is_empty()
                    && idx.bytes().all(|b| b.is_ascii_digit())
                {
                    self.write(idx);
                } else {
                    self.write(name);
                }
            }
            Expr::Call { callee, args, .. } => {
                if self.try_format_method_chain(expr) {
                    return;
                }
                self.format_expr_paren(callee, Self::is_low_prec_expr(callee));
                self.format_call_args(args);
            }
            Expr::If {
                cond,
                then_block,
                else_block,
                ..
            } => {
                self.write("if ");
                self.format_expr(cond);
                self.write(" ");
                self.format_block(then_block);
                if let Some(el) = else_block {
                    self.write(" else ");
                    self.format_block(el);
                }
            }
            Expr::While { cond, body, .. } => {
                self.write("while ");
                self.format_expr(cond);
                self.write(" ");
                self.format_block(body);
            }
            Expr::Unsafe { block, .. } => {
                self.write("unsafe ");
                self.format_block(block);
            }
            Expr::Assign { target, value, .. } => {
                self.format_expr(target);
                self.write(" = ");
                self.format_expr(value);
            }
            Expr::CompoundAssign {
                target, op, value, ..
            } => {
                self.format_expr(target);
                let op_str = match op {
                    BinaryOp::Add => " += ",
                    BinaryOp::Sub => " -= ",
                    BinaryOp::Mul => " *= ",
                    BinaryOp::Div => " /= ",
                    BinaryOp::Mod => " %= ",
                    BinaryOp::BitAnd => " &= ",
                    BinaryOp::BitOr => " |= ",
                    BinaryOp::BitXor => " ^= ",
                    BinaryOp::Shl => " <<= ",
                    BinaryOp::Shr => " >>= ",
                    _ => " = ",
                };
                self.write(op_str);
                self.format_expr(value);
            }
            Expr::Range {
                start,
                end,
                inclusive,
                ..
            } => {
                self.format_expr(start);
                self.write(if *inclusive { "..=" } else { ".." });
                self.format_expr(end);
            }
            Expr::Match { subject, arms, .. } => {
                self.write("match ");
                self.format_expr(subject);
                self.write(" {\n");
                self.indent();
                for arm in arms {
                    self.format_match_arm(arm);
                }
                self.dedent();
                self.write_indent();
                self.write("}");
            }
            Expr::Closure {
                params,
                return_type,
                body,
                ..
            } => {
                self.format_delimited_items("(", ")", params, false, |f, param| {
                    f.write(&param.name.name);
                    if let Some(ty) = &param.ty {
                        f.write(": ");
                        f.format_type(ty);
                    }
                });
                if let Some(ty) = return_type {
                    self.write(" -> ");
                    self.format_type(ty);
                }
                self.write(" => ");
                match body {
                    pace_ast::ClosureBody::Expr(e) => self.format_expr(e),
                    pace_ast::ClosureBody::Block(b) => self.format_block(b),
                }
            }
            Expr::Await(inner, _) => {
                self.write("await ");
                self.format_expr(inner);
            }
            Expr::Try(inner, _) => {
                self.format_expr_paren(inner, Self::is_low_prec_expr(inner));
                self.write("?");
            }
            Expr::ForceUnwrap(inner, _) => {
                self.format_expr_paren(inner, Self::is_low_prec_expr(inner));
                self.write("!");
            }
            Expr::Is { expr, ty, .. } => self.format_type_op(expr, " is ", ty),
            Expr::AsOpt { expr, ty, .. } => self.format_type_op(expr, " as? ", ty),
            Expr::Catch {
                expr,
                err_binding,
                body,
                ..
            } => {
                let needs_paren = match expr.as_ref() {
                    Expr::Binary { op, .. } => Self::binary_precedence(*op) < 3,
                    Expr::Assign { .. } | Expr::Closure { .. } => true,
                    _ => false,
                };
                self.format_expr_paren(expr, needs_paren);
                self.write(" catch ");
                if let Some(err) = err_binding {
                    self.write(&err.name);
                    self.write(" ");
                }
                match body {
                    pace_ast::CatchBody::Expr(e) => {
                        self.write("=> ");
                        self.format_expr(e);
                    }
                    pace_ast::CatchBody::Block(b) => self.format_block(b),
                }
            }
            Expr::ListLiteral(elements, _) => {
                self.format_delimited_items("[", "]", elements, false, |f, elem| {
                    f.format_expr(elem);
                });
            }
            Expr::MapLiteral(entries, _) => {
                self.format_delimited_items("{", "}", entries, false, |f, (k, v)| {
                    f.format_expr(k);
                    f.write(": ");
                    f.format_expr(v);
                });
            }
            Expr::SetLiteral(elements, _) => {
                self.format_delimited_items("{", "}", elements, false, |f, elem| {
                    f.format_expr(elem);
                });
            }
            Expr::Tuple(elements, _) => {
                self.format_delimited_items("(", ")", elements, false, |f, elem| {
                    f.format_expr(elem);
                });
            }
            Expr::Index { target, index, .. } => {
                self.format_expr_paren(target, Self::is_low_prec_expr(target));
                self.write("[");
                self.format_expr(index);
                self.write("]");
            }
            Expr::OptionalIndex { target, index, .. } => {
                self.format_expr_paren(target, Self::is_low_prec_expr(target));
                self.write("?[");
                self.format_expr(index);
                self.write("]");
            }
        }
    }

    fn format_call_args(&mut self, args: &[pace_ast::CallArg]) {
        self.format_delimited_items(
            "(",
            ")",
            args,
            true,
            |f,
             pace_ast::CallArg {
                 label: name,
                 expr: arg_expr,
             }| {
                if let Some(n) = name {
                    f.write(&n.name);
                    f.write(": ");
                }
                f.format_expr(arg_expr);
            },
        );
    }

    fn format_member_name(&mut self, member: &pace_ast::Ident) {
        let name = member.name.as_str();
        if let Some(idx) = name.strip_prefix('_')
            && !idx.is_empty()
            && idx.bytes().all(|b| b.is_ascii_digit())
        {
            self.write(idx);
        } else {
            self.write(name);
        }
    }

    fn try_format_method_chain(&mut self, expr: &Expr) -> bool {
        struct ChainStep<'a> {
            optional: bool,
            member: &'a pace_ast::Ident,
            args: Option<&'a [pace_ast::CallArg]>,
        }

        let mut steps = Vec::new();
        let mut curr = expr;
        loop {
            match curr {
                Expr::Call { callee, args, .. } => match callee.as_ref() {
                    Expr::MemberAccess { object, member, .. } => {
                        steps.push(ChainStep {
                            optional: false,
                            member,
                            args: Some(args),
                        });
                        curr = object;
                    }
                    Expr::OptionalMemberAccess { object, member, .. } => {
                        steps.push(ChainStep {
                            optional: true,
                            member,
                            args: Some(args),
                        });
                        curr = object;
                    }
                    _ => break,
                },
                Expr::MemberAccess { object, member, .. } => {
                    steps.push(ChainStep {
                        optional: false,
                        member,
                        args: None,
                    });
                    curr = object;
                }
                Expr::OptionalMemberAccess { object, member, .. } => {
                    steps.push(ChainStep {
                        optional: true,
                        member,
                        args: None,
                    });
                    curr = object;
                }
                _ => break,
            }
        }

        if steps.len() < 2 {
            return false;
        }
        steps.reverse();

        // Check whether the single-line chain fits within `max_line_width`.
        let mut inline_len = self.current_line_len();
        let base_inline =
            self.render_to_string(|f| f.format_expr_paren(curr, Self::is_low_prec_expr(curr)));
        if base_inline.contains('\n') {
            return false;
        }
        inline_len += base_inline.chars().count();
        let mut fits = true;
        for (idx, step) in steps.iter().enumerate() {
            inline_len += if step.optional { 2 } else { 1 };
            let name_rendered = self.render_to_string(|f| f.format_member_name(step.member));
            inline_len += name_rendered.chars().count();
            if let Some(args) = step.args {
                let args_rendered = self.render_to_string(|f| f.format_call_args(args));
                if let Some(nl_idx) = args_rendered.find('\n') {
                    if idx + 1 == steps.len() {
                        inline_len += args_rendered[..nl_idx].chars().count();
                    } else {
                        fits = false;
                        break;
                    }
                } else {
                    inline_len += args_rendered.chars().count();
                }
            }
            if inline_len > self.max_line_width {
                fits = false;
                break;
            }
        }

        if fits {
            return false;
        }

        self.format_expr_paren(curr, Self::is_low_prec_expr(curr));
        self.indent();
        for step in steps {
            self.newline();
            self.write_indent();
            self.write(if step.optional { "?." } else { "." });
            self.format_member_name(step.member);
            if let Some(args) = step.args {
                self.format_call_args(args);
            }
        }
        self.dedent();
        true
    }

    fn binary_precedence(op: BinaryOp) -> u8 {
        match op {
            BinaryOp::Or => 1,
            BinaryOp::And => 2,
            BinaryOp::NullCoalesce => 3,
            BinaryOp::BitOr => 4,
            BinaryOp::BitXor => 5,
            BinaryOp::BitAnd => 6,
            BinaryOp::EqEq | BinaryOp::NotEq => 7,
            BinaryOp::Gt | BinaryOp::Lt | BinaryOp::GtEq | BinaryOp::LtEq => 8,
            BinaryOp::Shl | BinaryOp::Shr => 9,
            BinaryOp::Add | BinaryOp::Sub => 10,
            BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod => 11,
        }
    }

    fn is_low_prec_expr(expr: &Expr) -> bool {
        matches!(
            expr,
            Expr::Binary { .. }
                | Expr::Unary { .. }
                | Expr::Assign { .. }
                | Expr::Closure { .. }
                | Expr::Await(_, _)
                | Expr::Is { .. }
                | Expr::AsOpt { .. }
                | Expr::Catch { .. }
        )
    }

    fn format_type_op(&mut self, expr: &Expr, op: &str, ty: &pace_ast::Type) {
        let needs_paren = match expr {
            Expr::Binary { op: bop, .. } => Self::binary_precedence(*bop) < 8,
            Expr::Catch { .. } | Expr::Assign { .. } | Expr::Closure { .. } => true,
            _ => false,
        };
        self.format_expr_paren(expr, needs_paren);
        self.write(op);
        self.format_type(ty);
    }

    fn format_expr_paren(&mut self, expr: &Expr, needs_paren: bool) {
        if needs_paren {
            self.write("(");
            self.format_expr(expr);
            self.write(")");
        } else {
            self.format_expr(expr);
        }
    }

    fn format_pattern(&mut self, pat: &Pattern) {
        match pat {
            Pattern::Ident(ident) => self.write(&ident.name),
            Pattern::Variant { name, fields, .. } => {
                self.write(&name.name);
                if let Some(fs) = fields {
                    self.write("(");
                    for (i, f) in fs.iter().enumerate() {
                        if i > 0 {
                            self.write(", ");
                        }
                        self.write(&f.name);
                    }
                    self.write(")");
                }
            }
            Pattern::Tuple(pats, _) => {
                self.write("(");
                for (i, p) in pats.iter().enumerate() {
                    if i > 0 {
                        self.write(", ");
                    }
                    self.format_pattern(p);
                }
                self.write(")");
            }
            Pattern::Range {
                start,
                end,
                inclusive,
                ..
            } => {
                self.write(start);
                self.write(if *inclusive { "..=" } else { ".." });
                self.write(end);
            }
            Pattern::IntLiteral(v, _) => self.write(v),
            Pattern::BoolLiteral(b, _) => self.write(if *b { "true" } else { "false" }),
            Pattern::StringLiteral(s, _) => self.write(s),
            Pattern::Null(_) => self.write("null"),
            Pattern::Or(pats, _) => {
                for (i, p) in pats.iter().enumerate() {
                    if i > 0 {
                        self.write(" | ");
                    }
                    self.format_pattern(p);
                }
            }
            Pattern::CatchAll(_) => self.write("_"),
        }
    }

    fn format_match_arm(&mut self, arm: &MatchArm) {
        self.write_indent();
        self.format_pattern(&arm.pattern);
        if let Some(guard) = &arm.guard {
            self.write(" if ");
            self.format_expr(guard);
        }
        self.write(" => ");
        match &arm.body {
            pace_ast::MatchBody::Expr(e) => self.format_expr(e),
            pace_ast::MatchBody::Block(b) => {
                self.write("{\n");
                self.indent();
                for stmt in &b.statements {
                    self.format_stmt(stmt);
                }
                self.dedent();
                self.write_indent();
                self.write("}");
            }
        }
        self.newline();
    }
}
