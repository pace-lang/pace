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

#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub severity: Severity,
    pub message: String,
    pub span: Option<Span>,
    pub hint: Option<String>,
    pub code: Option<ErrorCode>,
    pub fixes: Vec<FixSuggestion>,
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
        use ariadne::{Color, Label, Report, ReportKind, Source};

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

            let mut builder =
                Report::build(kind, (file_name, span_start..span_end)).with_message(&diag.message);

            if let Some(code) = &diag.code {
                builder = builder.with_code(code.as_str());
            }

            if let Some(span) = diag.span {
                let mut label = Label::new((file_name, (span.start as usize)..(span.end as usize)))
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

            if let Err(err) = builder
                .finish()
                .eprint((file_name, Source::from(source_text)))
            {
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

            items.push(format!(
                "{{\"severity\":\"{}\",\"code\":{},\"message\":\"{}\",\"file\":{},\"line\":{},\"column\":{},\"end_line\":{},\"end_column\":{},\"hint\":{},\"fixes\":[{}]}}",
                sev,
                code_json,
                escape_json(&diag.message),
                file_json,
                line_json,
                col_json,
                end_line_json,
                end_col_json,
                hint_json,
                fixes_json.join(",")
            ));
        }
        format!("[{}]", items.join(","))
    }
}
