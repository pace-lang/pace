use pace_ast::{Block, DestructureTarget, Stmt};

use super::Formatter;

impl Formatter {
    pub(super) fn format_block(&mut self, block: &Block) {
        self.write("{\n");
        self.indent();
        let prev_end = self.last_emitted_end;
        self.last_emitted_end = None;
        let mut prev_was_multiline = false;
        for (idx, stmt) in block.statements.iter().enumerate() {
            let curr_is_multiline = self.format_stmt_in_block(stmt, idx > 0, prev_was_multiline);
            prev_was_multiline = curr_is_multiline;
        }
        self.last_emitted_end = prev_end;
        self.dedent();
        self.write_indent();
        self.write("}");
    }

    fn format_destructure_tuple(&mut self, targets: &[DestructureTarget]) {
        self.write("(");
        for (i, t) in targets.iter().enumerate() {
            if i > 0 {
                self.write(", ");
            }
            match t {
                DestructureTarget::Ident(n) => self.write(&n.name),
                DestructureTarget::Tuple(nested, _) => self.format_destructure_tuple(nested),
            }
        }
        self.write(")");
    }

    pub(super) fn format_stmt(&mut self, stmt: &Stmt) {
        let _ = self.format_stmt_in_block(stmt, false, false);
    }

    fn format_stmt_in_block(
        &mut self,
        stmt: &Stmt,
        has_prev_stmt: bool,
        prev_was_multiline: bool,
    ) -> bool {
        let stmt_span = stmt.span();
        let printed_comment = self.print_pending_comments_before_in_block(stmt_span, has_prev_stmt);
        if !printed_comment && has_prev_stmt {
            if prev_was_multiline {
                self.emit_blank_line();
            } else {
                self.maybe_preserve_blank_line(stmt_span.start);
            }
        }
        let stmt_start = self.output.len();
        self.write_indent();
        match stmt {
            Stmt::Let {
                name, ty, value, ..
            } => {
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
            Stmt::Var {
                name, ty, value, ..
            } => {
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
            Stmt::TupleDestructure {
                targets,
                is_mut,
                value,
                ..
            } => {
                self.write(if *is_mut { "var " } else { "let " });
                self.format_destructure_tuple(targets);
                self.write(" = ");
                self.format_expr(value);
                self.newline();
            }
            Stmt::ExprStmt(expr, _) => {
                self.format_expr(expr);
                self.newline();
            }
            Stmt::Return(expr, _) => {
                self.write("return");
                if let Some(e) = expr {
                    self.write(" ");
                    self.format_expr(e);
                }
                self.newline();
            }
            Stmt::Break(_) => {
                self.write("break");
                self.newline();
            }
            Stmt::Continue(_) => {
                self.write("continue");
                self.newline();
            }
            Stmt::Defer(body, _) => {
                self.write("defer ");
                self.format_block(body);
                self.newline();
            }
            Stmt::For {
                var, iter, body, ..
            } => {
                self.write("for ");
                self.write(&var.name);
                self.write(" in ");
                self.format_expr(iter);
                self.write(" ");
                self.format_block(body);
                self.newline();
            }
        }
        self.last_emitted_end = Some(stmt_span.end);
        let stmt_end = self.output.len();
        let body_slice = &self.output[stmt_start..stmt_end.saturating_sub(1)];
        let is_multiline = body_slice.contains('\n');
        if is_multiline
            && has_prev_stmt
            && !printed_comment
            && !self.output[..stmt_start].ends_with("\n\n")
        {
            self.output.insert(stmt_start, '\n');
        }
        is_multiline
    }
}
