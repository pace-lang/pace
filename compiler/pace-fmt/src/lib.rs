pub mod formatter;

pub use formatter::Formatter;

/// Formats a complete AST module and returns the formatted source code as a string.
pub fn format_module(module: &pace_ast::Module) -> String {
    let mut formatter = Formatter::new();
    formatter.format_module(module)
}

/// Formats a complete AST module using `source` to preserve intentional blank lines.
pub fn format_module_with_source(module: &pace_ast::Module, source: &str) -> String {
    let mut formatter = Formatter::new_with_source(source);
    formatter.format_module(module)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pace_lexer::Lexer;
    use pace_parser::Parser;
    use pace_span::SourceMap;

    fn format_source(source: &str) -> String {
        let mut sm = SourceMap::new();
        let file_id = sm.add_file("test.pace".to_string(), source.to_string());

        let lexer = Lexer::new(source, file_id);
        let mut parser = Parser::new(lexer);
        let (declarations, diags, comments) = parser.parse_program();
        if !diags.is_empty() {
            panic!("Parse errors: {:?}", diags);
        }
        let module = pace_ast::Module {
            name: pace_span::intern("test"),
            file_id,
            declarations,
            comments,
        };
        format_module_with_source(&module, source)
    }

    #[test]
    fn test_format_function() {
        let source = "fn foo(a: int) -> int { let x = 5
return a + x }";
        let expected = "fn foo(a: int) -> int {\n    let x = 5\n    return a + x\n}\n";
        assert_eq!(format_source(source), expected);
    }

    #[test]
    fn test_format_struct() {
        let source = "struct Point { x: int, y: int }";
        let expected = "struct Point {\n    let x: int\n    let y: int\n}\n";
        assert_eq!(format_source(source), expected);
    }

    #[test]
    fn test_format_async_fn_and_closures() {
        let source = "async fn fetch() -> int {
    let f = (x: int) -> int => x + 1
    let g = () => {
        return 42
    }
    return f(1)
}";
        let expected = "async fn fetch() -> int {\n    let f = (x: int) -> int => x + 1\n\n    let g = () => {\n        return 42\n    }\n\n    return f(1)\n}\n";
        assert_eq!(format_source(source), expected);
    }

    #[test]
    fn test_format_precedence_parens() {
        let source = "fn calc(o1: int?, a: int, b: int, c: int, v: Any) -> bool {
    let x = (o1 ?? 99) == 1
    let y = (a + b) * c
    let z = a - (b + c)
    let w = !(a == b) && !(v is int)
    let n = (v as? int ?? 0) + 1
    return x && w && n > 0
}";
        let expected = "fn calc(o1: int?, a: int, b: int, c: int, v: Any) -> bool {\n    let x = (o1 ?? 99) == 1\n    let y = (a + b) * c\n    let z = a - (b + c)\n    let w = !(a == b) && !(v is int)\n    let n = (v as? int ?? 0) + 1\n    return x && w && n > 0\n}\n";
        assert_eq!(format_source(source), expected);
    }

    #[test]
    fn test_format_annotation_indentation() {
        let source = "class Child with Greetable {
@inline
fn greet() -> string {
return \"hi\"
}
}";
        let expected = "class Child with Greetable {\n\n    @inline\n    fn greet() -> string {\n        return \"hi\"\n    }\n}\n";
        assert_eq!(format_source(source), expected);
    }

    #[test]
    fn test_format_trait_bounds_and_type_annotations() {
        let source = "@derive(Eq)
struct Box<T: Show + Eq> {
let v: T
}

@serializable
class Node {
let id: int
}

@isolated
actor Worker {
var count: int = 0
}

@marker
trait Show {
fn show() -> string
}

@repr
enum Kind {
Empty
Val(x: int)
}

fn id<T: Show>(x: T) -> T {
return x
}";
        let expected = "@derive(Eq)\nstruct Box<T: Show + Eq> {\n    let v: T\n}\n\n@serializable\nclass Node {\n    let id: int\n}\n\n@isolated\nactor Worker {\n    var count: int = 0\n}\n\n@marker\ntrait Show {\n    fn show() -> string\n}\n\n@repr\nenum Kind {\n    Empty\n    Val(x: int)\n}\n\nfn id<T: Show>(x: T) -> T {\n    return x\n}\n";
        assert_eq!(format_source(source), expected);
    }

    #[test]
    fn test_format_extern_fn_and_link() {
        let source = "@link(\"m\")\nextern fn cos(x: float) -> float\n";
        let formatted = format_source(source);
        assert_eq!(formatted, source);
    }

    #[test]
    fn test_format_interpolated_string_escaped_quotes_and_dollar() {
        let source = "let s = \"\\\"${x}\\\" costs \\$5 and \\$foo\"\n";
        let formatted = format_source(source);
        assert_eq!(formatted, source);
    }

    #[test]
    fn test_format_optional_closure_type() {
        let source = "class Router {\n    var onMissing: ((int) -> string)?\n}\n";
        let formatted = format_source(source);
        assert_eq!(formatted, source);
    }

    #[test]
    fn test_format_preserves_blank_lines_and_groups_consts() {
        let source = "/// Module docs.\n\nimport std.math as math\n\nlet A = 1\nlet B = 2\n\nlet C = 3\n\nfn main() {\n    let x = 1\n    let y = 2\n\n\n    let z = x + y\n    println(\"${z}\")\n}\n";
        let expected = "/// Module docs.\n\nimport std.math as math\n\nlet A = 1\nlet B = 2\n\nlet C = 3\n\nfn main() {\n    let x = 1\n    let y = 2\n\n    let z = x + y\n    println(\"${z}\")\n}\n";
        assert_eq!(format_source(source), expected);
    }

    #[test]
    fn test_format_extern_block() {
        let source = "@link(\"sqlite3\")\nextern \"C\" {\n    const SQLITE_OK: c_int\n\n    @cname(\"sqlite3_open_v2\")\n    fn open_db(filename: string) -> c_int\n}\n";
        let expected = "@link(\"sqlite3\")\nextern \"C\" {\n    const SQLITE_OK: c_int\n    @cname(\"sqlite3_open_v2\")\n    fn open_db(filename: string) -> c_int\n}\n";
        assert_eq!(format_source(source), expected);
    }

    #[test]
    fn test_format_cfg_os() {
        let source =
            "@cfg(os = \"macos\")\n@link(framework: \"Security\")\nextern fn sec_check() -> i32\n";
        assert_eq!(format_source(source), source);
    }

    #[test]
    fn test_format_brace_imports() {
        let source = "export import sqlite.database { Database }\nimport std.math { sin, cos as c }\nimport std.time { * }\n";
        assert_eq!(format_source(source), source);
    }
}
