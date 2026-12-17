use std::fs;
use std::path::Path;

use pace_lexer::Lexer;
use pace_parser::Parser;

use crate::sanitize_module_name;

pub fn format_source(source: &str, file_path: &Path) -> Result<String, String> {
    let mut source_map = pace_span::SourceMap::new();
    let file_id = source_map.add_file(file_path.display().to_string(), source.to_string());

    let lexer = Lexer::new(source, file_id);
    let mut parser = Parser::new(lexer);

    let (ast, diags, comments) = parser.parse_program();
    if !diags.is_empty() {
        let mut reporter = pace_errors::Reporter::new();
        for mut diag in diags {
            match diag.span {
                None => {
                    diag.span = Some(pace_span::Span::new(file_id, 0, 0));
                }
                Some(s) if s.file_id == pace_span::FileId::DUMMY => {
                    diag.span = Some(pace_span::Span::new(file_id, s.start, s.end));
                }
                _ => {}
            }
            reporter.report(diag);
        }
        reporter.emit_all(&source_map);
        return Err(format!("Syntax error in {}", file_path.display()));
    }

    let raw_stem = file_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown");
    let module = pace_ast::Module {
        name: pace_span::intern(&sanitize_module_name(raw_stem)),
        file_id,
        declarations: ast,
        comments,
    };

    Ok(pace_fmt::format_module_with_source(&module, source))
}

pub fn format_file(file_path: &Path, write: bool) -> Result<bool, String> {
    if !file_path.exists() {
        return Err(format!("File not found: {}", file_path.display()));
    }

    let source = fs::read_to_string(file_path)
        .map_err(|e| format!("Failed to read {}: {}", file_path.display(), e))?;
    let formatted = format_source(&source, file_path)?;
    let changed = source != formatted;

    if write {
        if changed {
            fs::write(file_path, formatted)
                .map_err(|e| format!("Failed to write {}: {}", file_path.display(), e))?;
        }
    } else {
        print!("{}", formatted);
    }

    Ok(changed)
}

