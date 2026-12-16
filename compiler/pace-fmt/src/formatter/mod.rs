mod decl;
mod expr;
mod stmt;

use pace_ast::{Decl, Module};

pub struct Formatter {
    indent_level: usize,
    output: String,
    comments: Vec<(pace_span::Span, String)>,
    comment_index: usize,
    line_starts: Vec<u32>,
    last_emitted_end: Option<u32>,
    in_type_body: bool,
}

impl Default for Formatter {
    fn default() -> Self {
        Self::new()
    }
}

impl Formatter {
    pub fn new() -> Self {
        Self {
            indent_level: 0,
            output: String::new(),
            comments: Vec::new(),
            comment_index: 0,
            line_starts: Vec::new(),
            last_emitted_end: None,
            in_type_body: false,
        }
    }

    pub fn new_with_source(source: &str) -> Self {
        let mut line_starts = vec![0u32];
        for (idx, b) in source.bytes().enumerate() {
            if b == b'\n'
                && let Ok(pos) = u32::try_from(idx + 1)
            {
                line_starts.push(pos);
            }
        }
        Self {
            indent_level: 0,
            output: String::new(),
            comments: Vec::new(),
            comment_index: 0,
            line_starts,
            last_emitted_end: None,
            in_type_body: false,
        }
    }

    fn line_of(&self, byte_pos: u32) -> Option<usize> {
        if self.line_starts.is_empty() {
            return None;
        }
        Some(
            self.line_starts
                .partition_point(|&start| start <= byte_pos)
                .saturating_sub(1),
        )
    }

    pub(super) fn emit_blank_line(&mut self) {
        if !self.output.is_empty() && !self.output.ends_with("\n\n") {
            self.output.push('\n');
        }
    }

    pub(super) fn maybe_preserve_blank_line(&mut self, next_start: u32) {
        let Some(prev_end) = self.last_emitted_end else {
            return;
        };
        let (Some(prev_line), Some(next_line)) = (self.line_of(prev_end), self.line_of(next_start))
        else {
            return;
        };
        if next_line >= prev_line + 2 {
            self.emit_blank_line();
        }
    }

    pub(super) fn indent(&mut self) {
        self.indent_level += 1;
    }

    pub(super) fn dedent(&mut self) {
        if self.indent_level > 0 {
            self.indent_level -= 1;
        }
    }

    pub(super) fn write_indent(&mut self) {
        for _ in 0..self.indent_level {
            self.output.push_str("    ");
        }
    }

    pub(super) fn write(&mut self, s: &str) {
        self.output.push_str(s);
    }

    pub(super) fn newline(&mut self) {
        self.output.push('\n');
    }

    pub(super) fn print_pending_comments_before(&mut self, span: pace_span::Span) {
        self.print_pending_comments_before_impl(span, false);
    }

    pub(super) fn print_pending_comments_before_in_block(
        &mut self,
        span: pace_span::Span,
        has_prev_stmt: bool,
    ) -> bool {
        self.print_pending_comments_before_impl(span, has_prev_stmt)
    }

    fn print_pending_comments_before_impl(
        &mut self,
        span: pace_span::Span,
        blank_before_first: bool,
    ) -> bool {
        let mut printed_any = false;
        while self.comment_index < self.comments.len() {
            let comment_span = self.comments[self.comment_index].0;
            if comment_span.start < span.start {
                if !printed_any && blank_before_first {
                    self.emit_blank_line();
                } else {
                    self.maybe_preserve_blank_line(comment_span.start);
                }
                let text = self.comments[self.comment_index].1.clone();
                self.write_indent();
                self.write(&text);
                self.newline();
                self.last_emitted_end = Some(comment_span.end);
                self.comment_index += 1;
                printed_any = true;
            } else {
                break;
            }
        }
        printed_any
    }

    fn print_remaining_comments(&mut self) {
        while self.comment_index < self.comments.len() {
            let text = &self.comments[self.comment_index].1.clone();
            self.write_indent();
            self.write(text);
            self.newline();
            self.comment_index += 1;
        }
    }

    pub fn format_module(&mut self, module: &Module) -> String {
        self.comments = module.comments.clone();
        self.comment_index = 0;

        let mut imports = Vec::new();
        let mut others = Vec::new();

        for decl in &module.declarations {
            if let Decl::Import { .. } = decl {
                imports.push(decl);
            } else {
                others.push(decl);
            }
        }

        imports.sort_by(|a, b| {
            let path_a = match a {
                Decl::Import { path, .. } => path
                    .iter()
                    .map(|i| i.name.as_str())
                    .collect::<Vec<_>>()
                    .join("."),
                _ => String::new(),
            };
            let path_b = match b {
                Decl::Import { path, .. } => path
                    .iter()
                    .map(|i| i.name.as_str())
                    .collect::<Vec<_>>()
                    .join("."),
                _ => String::new(),
            };
            path_a.cmp(&path_b)
        });

        for (idx, import) in imports.iter().enumerate() {
            if idx == 0 {
                self.print_pending_comments_before(import.span());
                self.maybe_preserve_blank_line(import.span().start);
            }
            self.format_decl(import);
            self.last_emitted_end = Some(import.span().end);
        }

        if !self.output.is_empty() && !others.is_empty() {
            self.emit_blank_line();
        }

        let is_var_or_const = |d: &Decl| {
            matches!(
                d,
                Decl::Let { .. } | Decl::Var { .. } | Decl::Const { .. } | Decl::ExternConst { .. }
            )
        };

        for (idx, decl) in others.iter().enumerate() {
            if idx > 0 {
                let prev = others[idx - 1];
                if is_var_or_const(prev) && is_var_or_const(decl) {
                    self.maybe_preserve_blank_line(decl.span().start);
                } else {
                    self.emit_blank_line();
                }
            }
            self.format_decl(decl);
            self.last_emitted_end = Some(decl.span().end);
        }

        self.print_remaining_comments();
        self.output.trim().to_string() + "\n"
    }
}
