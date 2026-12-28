use pace_span::Span;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    TypeMismatch,
    NonExhaustiveReturn,
    ImmutableAssignment,
    UnusedVariable,
    SnakeCaseName,
    UninitializedVariable,
    MissingFields,
    UnknownField,
    ArityMismatch,
    InvalidArguments,
    UndefinedType,
    UnresolvedImport,
    CircularImport,
}

impl ErrorCode {
    pub fn as_str(&self) -> &'static str {
        match self {
            ErrorCode::TypeMismatch => "E001",
            ErrorCode::NonExhaustiveReturn => "E002",
            ErrorCode::ImmutableAssignment => "E003",
            ErrorCode::UninitializedVariable => "E004",
            ErrorCode::MissingFields => "E005",
            ErrorCode::UnknownField => "E006",
            ErrorCode::ArityMismatch => "E007",
            ErrorCode::InvalidArguments => "E008",
            ErrorCode::UndefinedType => "E009",
            ErrorCode::UnresolvedImport => "E010",
            ErrorCode::CircularImport => "E011",
            ErrorCode::UnusedVariable => "W001",
            ErrorCode::SnakeCaseName => "W002",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Note,
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Severity::Error => write!(f, "error"),
            Severity::Warning => write!(f, "warning"),
            Severity::Note => write!(f, "note"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixSuggestion {
    pub message: String,
    pub span: Span,
    pub replacement: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecondaryLabel {
    pub span: Span,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub severity: Severity,
    pub message: String,
    pub span: Option<Span>,
    pub hint: Option<String>,
    pub code: Option<ErrorCode>,
    pub fixes: Vec<FixSuggestion>,
    pub secondary_labels: Vec<SecondaryLabel>,
}

impl Diagnostic {
    pub fn error(msg: impl Into<String>) -> Self {
        Self {
            severity: Severity::Error,
            message: msg.into(),
            span: None,
            hint: None,
            code: None,
            fixes: Vec::new(),
            secondary_labels: Vec::new(),
        }
    }

    pub fn warning(msg: impl Into<String>) -> Self {
        Self {
            severity: Severity::Warning,
            message: msg.into(),
            span: None,
            hint: None,
            code: None,
            fixes: Vec::new(),
            secondary_labels: Vec::new(),
        }
    }

    pub fn with_span(mut self, span: Span) -> Self {
        self.span = Some(span);
        self
    }

    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn with_code(mut self, code: ErrorCode) -> Self {
        self.code = Some(code);
        self
    }

    pub fn with_fix(
        mut self,
        message: impl Into<String>,
        span: Span,
        replacement: impl Into<String>,
    ) -> Self {
        self.fixes.push(FixSuggestion {
            message: message.into(),
            span,
            replacement: replacement.into(),
        });
        self
    }

    pub fn with_secondary_label(mut self, span: Span, message: impl Into<String>) -> Self {
        self.secondary_labels.push(SecondaryLabel {
            span,
            message: message.into(),
        });
        self
    }
}

#[derive(Debug, Default)]
pub struct Reporter {
    pub diagnostics: Vec<Diagnostic>,
}

impl Reporter {
    pub fn new() -> Self {
        Self {
            diagnostics: Vec::new(),
        }
    }

    pub fn report(&mut self, diag: Diagnostic) {
        self.diagnostics.push(diag);
    }

    pub fn has_errors(&self) -> bool {
        self.diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error)
    }

    pub fn fatal(&mut self, diag: Diagnostic, source_map: &pace_span::SourceMap) -> ! {
        self.report(diag);
        self.emit_all(source_map);
        std::process::exit(1);
    }

    pub fn emit_all(&self, source_map: &pace_span::SourceMap) {
        use ariadne::{Color, Label, Report, ReportKind};

        for diag in &self.diagnostics {
            let kind = match diag.severity {
                Severity::Error => ReportKind::Error,
                Severity::Warning => ReportKind::Warning,
                Severity::Note => ReportKind::Advice,
            };

            let color = match diag.severity {
                Severity::Error => Color::Red,
                Severity::Warning => Color::Yellow,
                Severity::Note => Color::Cyan,
            };

            let file_id = diag
                .span
                .map(|s| s.file_id)
                .unwrap_or(pace_span::FileId::DUMMY);
            let file_name = source_map.get_path(file_id).unwrap_or("unknown");
            let source_text = source_map.get_source(file_id).unwrap_or("");

            let span_start = diag.span.map(|s| s.start as usize).unwrap_or(0);
            let span_end = diag.span.map(|s| s.end as usize).unwrap_or(span_start + 1);

            let mut builder = Report::build(kind, (file_name.to_string(), span_start..span_end))
                .with_message(&diag.message);

            if let Some(code) = &diag.code {
                builder = builder.with_code(code.as_str());
            }

            if let Some(span) = diag.span {
                let mut label = Label::new((
                    file_name.to_string(),
                    (span.start as usize)..(span.end as usize),
                ))
                .with_color(color);

                if let Some(hint) = &diag.hint {
                    label = label.with_message(hint);
                } else {
                    label = label.with_message("here");
                }

                builder = builder.with_label(label);
            } else if let Some(hint) = &diag.hint {
                builder = builder.with_note(hint);
            }

            let mut extra_sources: Vec<(String, String)> =
                vec![(file_name.to_string(), source_text.to_string())];
            for sec in &diag.secondary_labels {
                let sec_file = source_map.get_path(sec.span.file_id).unwrap_or("unknown");
                let sec_src = source_map.get_source(sec.span.file_id).unwrap_or("");
                if !extra_sources.iter().any(|(p, _)| p == sec_file) {
                    extra_sources.push((sec_file.to_string(), sec_src.to_string()));
                }
                let sec_start = sec.span.start as usize;
                let sec_end = (sec.span.end as usize).max(sec_start);
                builder = builder.with_label(
                    Label::new((sec_file.to_string(), sec_start..sec_end))
                        .with_color(Color::Cyan)
                        .with_message(&sec.message),
                );
            }

            for fix in &diag.fixes {
                if fix.replacement.is_empty() {
                    builder = builder.with_note(format!("fix: {}", fix.message));
                } else {
                    builder = builder.with_note(format!(
                        "fix: {} (replace with `{}`)",
                        fix.message, fix.replacement
                    ));
                }
            }

            if let Err(err) = builder.finish().eprint(ariadne::sources(extra_sources)) {
                eprintln!(
                    "{}: {} ({})",
                    match diag.severity {
                        Severity::Error => "Error",
                        Severity::Warning => "Warning",
                        Severity::Note => "Note",
                    },
                    diag.message,
                    err
                );
            }
        }
    }

    /// Formats all diagnostics as a JSON array string.
    pub fn to_json(&self, source_map: &pace_span::SourceMap) -> String {
        fn escape_json(s: &str) -> String {
            let mut out = String::with_capacity(s.len() + 2);
            for c in s.chars() {
                match c {
                    '"' => out.push_str("\\\""),
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
                    c => out.push(c),
                }
            }
            out
        }

        fn offset_to_line_col(src: &str, byte_offset: u32) -> (usize, usize) {
            let mut offset = (byte_offset as usize).min(src.len());
            while offset > 0 && !src.is_char_boundary(offset) {
                offset -= 1;
            }
            let prefix = &src[..offset];
            let line = prefix.bytes().filter(|&b| b == b'\n').count() + 1;
            let col = prefix
                .rfind('\n')
                .map(|nl| prefix.len() - nl)
                .unwrap_or(prefix.len() + 1);
            (line, col)
        }

        fn span_loc(
            source_map: &pace_span::SourceMap,
            span: Span,
        ) -> Option<(&str, usize, usize, usize, usize)> {
            let (path, src) = source_map.get_file(span.file_id)?;
            let (start_line, start_col) = offset_to_line_col(src, span.start);
            let (end_line, end_col) = offset_to_line_col(src, span.end);
            Some((path.as_str(), start_line, start_col, end_line, end_col))
        }

        let mut items = Vec::with_capacity(self.diagnostics.len());
        for diag in &self.diagnostics {
            let sev = match diag.severity {
                Severity::Error => "error",
                Severity::Warning => "warning",
                Severity::Note => "note",
            };
            let code_json = match &diag.code {
                Some(c) => format!("\"{}\"", escape_json(c.as_str())),
                None => "null".to_string(),
            };
            let hint_json = match &diag.hint {
                Some(h) => format!("\"{}\"", escape_json(h)),
                None => "null".to_string(),
            };
            let (file_json, line_json, col_json, end_line_json, end_col_json) = if let Some(span) =
                diag.span
                && let Some((path, sl, sc, el, ec)) = span_loc(source_map, span)
            {
                (
                    format!("\"{}\"", escape_json(path)),
                    sl.to_string(),
                    sc.to_string(),
                    el.to_string(),
                    ec.to_string(),
                )
            } else {
                (
                    "null".to_string(),
                    "null".to_string(),
                    "null".to_string(),
                    "null".to_string(),
                    "null".to_string(),
                )
            };

            let fixes_json: Vec<String> = diag
                .fixes
                .iter()
                .map(|fix| {
                    let (f_file, f_sl, f_sc, f_el, f_ec) =
                        if let Some((path, sl, sc, el, ec)) = span_loc(source_map, fix.span) {
                            (
                                format!("\"{}\"", escape_json(path)),
                                sl.to_string(),
                                sc.to_string(),
                                el.to_string(),
                                ec.to_string(),
                            )
                        } else {
                            (
                                "null".to_string(),
                                "null".to_string(),
                                "null".to_string(),
                                "null".to_string(),
                                "null".to_string(),
                            )
                        };
                    format!(
                        "{{\"message\":\"{}\",\"file\":{},\"start_line\":{},\"start_column\":{},\"end_line\":{},\"end_column\":{},\"replacement\":\"{}\"}}",
                        escape_json(&fix.message),
                        f_file,
                        f_sl,
                        f_sc,
                        f_el,
                        f_ec,
                        escape_json(&fix.replacement)
                    )
                })
                .collect();

            let labels_json: Vec<String> = diag
                .secondary_labels
                .iter()
                .map(|lbl| {
                    let (l_file, l_sl, l_sc, l_el, l_ec) =
                        if let Some((path, sl, sc, el, ec)) = span_loc(source_map, lbl.span) {
                            (
                                format!("\"{}\"", escape_json(path)),
                                sl.to_string(),
                                sc.to_string(),
                                el.to_string(),
                                ec.to_string(),
                            )
                        } else {
                            (
                                "null".to_string(),
                                "null".to_string(),
                                "null".to_string(),
                                "null".to_string(),
                                "null".to_string(),
                            )
                        };
                    format!(
                        "{{\"message\":\"{}\",\"file\":{},\"start_line\":{},\"start_column\":{},\"end_line\":{},\"end_column\":{}}}",
                        escape_json(&lbl.message),
                        l_file,
                        l_sl,
                        l_sc,
                        l_el,
                        l_ec,
                    )
                })
                .collect();

            items.push(format!(
                "{{\"severity\":\"{}\",\"code\":{},\"message\":\"{}\",\"file\":{},\"line\":{},\"column\":{},\"end_line\":{},\"end_column\":{},\"hint\":{},\"fixes\":[{}],\"labels\":[{}]}}",
                sev,
                code_json,
                escape_json(&diag.message),
                file_json,
                line_json,
                col_json,
                end_line_json,
                end_col_json,
                hint_json,
                fixes_json.join(","),
                labels_json.join(",")
            ));
        }
        format!("[{}]", items.join(","))
    }

    /// Applies non-overlapping machine-applicable `FixSuggestion` edits to disk deterministically.
    pub fn apply_fixes(&self, source_map: &pace_span::SourceMap) -> AppliedFixSummary {
        use std::collections::BTreeMap;
        use std::path::Path;

        let mut by_file: BTreeMap<u32, Vec<&FixSuggestion>> = BTreeMap::new();
        for diag in &self.diagnostics {
            for fix in &diag.fixes {
                if fix.span.file_id == pace_span::FileId::DUMMY {
                    continue;
                }
                by_file.entry(fix.span.file_id.0).or_default().push(fix);
            }
        }

        let mut summary = AppliedFixSummary::default();
        for (file_id_raw, mut fixes) in by_file {
            let file_id = pace_span::FileId(file_id_raw);
            let Some((path_str, orig_src)) = source_map.get_file(file_id) else {
                continue;
            };
            if path_str.starts_with("__pace_std__/") {
                continue;
            }
            let path = Path::new(path_str);
            if !path.is_file() {
                continue;
            }

            fixes.sort_by_key(|f| (f.span.start, f.span.end));

            let mut selected: Vec<(usize, usize, &str)> = Vec::new();
            let mut last_end: usize = 0;
            for fix in fixes {
                let start = fix.span.start as usize;
                let end = fix.span.end as usize;
                if start > end
                    || end > orig_src.len()
                    || !orig_src.is_char_boundary(start)
                    || !orig_src.is_char_boundary(end)
                {
                    continue;
                }
                if !selected.is_empty() && start < last_end {
                    summary.skipped_overlapping += 1;
                    continue;
                }
                selected.push((start, end, fix.replacement.as_str()));
                last_end = end;
            }

            if selected.is_empty() {
                continue;
            }

            let mut updated = orig_src.clone();
            for (start, end, replacement) in selected.into_iter().rev() {
                updated.replace_range(start..end, replacement);
                summary.fixes_applied += 1;
            }

            if updated != *orig_src && std::fs::write(path, updated).is_ok() {
                summary.files_modified += 1;
            }
        }
        summary
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct AppliedFixSummary {
    pub files_modified: usize,
    pub fixes_applied: usize,
    pub skipped_overlapping: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_fixes_handles_non_overlapping_and_skips_overlaps() {
        let dir = std::env::temp_dir().join(format!("pace_fix_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("demo.pace");
        let original = "let x = foo + bar\n";
        std::fs::write(&file, original).unwrap();

        let mut sm = pace_span::SourceMap::new();
        let fid = sm.add_file(file.to_string_lossy().to_string(), original.to_string());

        let foo_start = original.find("foo").unwrap() as u32;
        let foo_end = foo_start + 3;
        let bar_start = original.find("bar").unwrap() as u32;
        let bar_end = bar_start + 3;

        let mut reporter = Reporter::new();
        reporter.report(
            Diagnostic::warning("rename foo")
                .with_span(Span::new(fid, foo_start, foo_end))
                .with_fix("use alpha", Span::new(fid, foo_start, foo_end), "alpha"),
        );
        // Overlapping fix on `foo` should be skipped deterministically.
        reporter.report(
            Diagnostic::warning("conflicting rename foo")
                .with_span(Span::new(fid, foo_start + 1, foo_end))
                .with_fix("use z", Span::new(fid, foo_start + 1, foo_end), "z"),
        );
        reporter.report(
            Diagnostic::warning("rename bar")
                .with_span(Span::new(fid, bar_start, bar_end))
                .with_fix("use beta", Span::new(fid, bar_start, bar_end), "beta"),
        );

        let summary = reporter.apply_fixes(&sm);
        assert_eq!(summary.files_modified, 1);
        assert_eq!(summary.fixes_applied, 2);
        assert_eq!(summary.skipped_overlapping, 1);
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "let x = alpha + beta\n"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_fixes_supports_deletions_and_ignores_dummy_spans() {
        let dir = std::env::temp_dir().join(format!("pace_fix_del_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("del.pace");
        let original = "let a = 1\n";
        std::fs::write(&file, original).unwrap();

        let mut sm = pace_span::SourceMap::new();
        let fid = sm.add_file(file.to_string_lossy().to_string(), original.to_string());

        let mut reporter = Reporter::new();
        reporter.report(
            Diagnostic::warning("dummy").with_fix("ignored", Span::DUMMY, "nope"),
        );
        reporter.report(
            Diagnostic::warning("remove initializer").with_fix(
                "remove",
                Span::new(fid, 6, 9),
                "",
            ),
        );

        let summary = reporter.apply_fixes(&sm);
        assert_eq!(summary.files_modified, 1);
        assert_eq!(summary.fixes_applied, 1);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "let a \n");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
