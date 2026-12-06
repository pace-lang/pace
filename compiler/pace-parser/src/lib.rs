pub mod parser;

pub use parser::Parser;

#[cfg(test)]
mod tests {
    use super::*;
    use pace_ast::{Decl, Expr, Stmt, Type};
    use pace_lexer::Lexer;

    #[test]
    fn test_parse_let_binding() {
        let source = "let answer = 42";
        let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
        let mut parser = Parser::new(lexer);

        let (declarations, diags, _comments) = parser.parse_program();
        assert!(diags.is_empty(), "Expected no errors");
        assert_eq!(declarations.len(), 1);

        match &declarations[0] {
            Decl::Let { name, value, .. } => {
                assert_eq!(name.name, "answer");
                match value {
                    Some(Expr::IntLiteral(val, _)) => assert_eq!(val, "42"),
                    _ => panic!("Expected IntLiteral"),
                }
            }
            _ => panic!("Expected Let declaration"),
        }
    }

    #[test]
    fn test_parse_function() {
        let source = "fn identity(a: int) -> int { return a }";
        let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
        let mut parser = Parser::new(lexer);

        let (declarations, diags, _comments) = parser.parse_program();
        assert!(diags.is_empty(), "Expected no errors");
        assert_eq!(declarations.len(), 1);

        match &declarations[0] {
            Decl::Function {
                name,
                params,
                return_type,
                body,
                ..
            } => {
                assert_eq!(name.name, "identity");
                assert_eq!(params.len(), 1);
                assert_eq!(params[0].0.name, "a");
                match &params[0].1 {
                    Type::Named(id) => assert_eq!(id.name, "int"),
                    _ => panic!("Expected Named type"),
                }
                match return_type.as_ref().unwrap() {
                    Type::Named(id) => assert_eq!(id.name, "int"),
                    _ => panic!("Expected Named return type"),
                }
                assert_eq!(body.statements.len(), 1);
                match &body.statements[0] {
                    Stmt::Return(Some(Expr::Ident(id, _)), _) => assert_eq!(id.name, "a"),
                    _ => panic!("Expected Return statement with Ident"),
                }
            }
            _ => panic!("Expected Function declaration"),
        }
    }

    #[test]
    fn test_parse_class() {
        let source = "class User { name: string }";
        let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
        let mut parser = Parser::new(lexer);

        let (declarations, diags, _comments) = parser.parse_program();
        assert!(diags.is_empty(), "Expected no errors");
        assert_eq!(declarations.len(), 1);

        match &declarations[0] {
            Decl::Class {
                name,
                fields,
                methods,
                ..
            } => {
                assert_eq!(name.name, "User");
                assert_eq!(fields.len(), 1);
                assert_eq!(fields[0].name.name, "name");
                assert_eq!(methods.len(), 0);
            }
            _ => panic!("Expected Class declaration"),
        }
    }

    #[test]
    fn test_parser_synchronization() {
        let source = "let = 42\nactor Worker {}\nimport math";
        let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
        let mut parser = Parser::new(lexer);

        let (declarations, diags, _) = parser.parse_program();
        assert!(!diags.is_empty(), "Expected syntax error on broken let");
        assert_eq!(declarations.len(), 2, "Expected actor and import to recover and parse");
    }

    #[test]
    fn test_string_interpolation_diagnostics() {
        let source = r#"let s = "hello ${let = 5} world""#;
        let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
        let mut parser = Parser::new(lexer);

        let (_declarations, diags, _) = parser.parse_program();
        assert!(!diags.is_empty(), "Expected error from invalid syntax inside string interpolation");
    }

    #[test]
    fn test_parse_mod_operator() {
        let source = "let rem = 10 % 3";
        let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
        let mut parser = Parser::new(lexer);

        let (declarations, diags, _) = parser.parse_program();
        assert!(diags.is_empty());
        assert_eq!(declarations.len(), 1);
        if let Decl::Let {
            value: Some(Expr::Binary { op, .. }),
            ..
        } = &declarations[0]
        {
            assert_eq!(*op, pace_ast::BinaryOp::Mod);
        } else {
            panic!("Expected binary mod expression");
        }
    }

    #[test]
    fn test_unrecognized_token_diagnostic() {
        let source = "let x = #123";
        let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
        let mut parser = Parser::new(lexer);

        let (_declarations, diags, _) = parser.parse_program();
        assert!(
            diags.iter().any(|d| d.message.contains("Unrecognized token")),
            "Expected Unrecognized token diagnostic"
        );
    }

    #[test]
    fn test_parse_break_and_continue() {
        let source = "fn loop_test() -> void { while true { break continue } }";
        let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
        let mut parser = Parser::new(lexer);

        let (declarations, diags, _) = parser.parse_program();
        assert!(diags.is_empty(), "Parse errors: {:?}", diags);
        assert_eq!(declarations.len(), 1);
        if let Decl::Function { body: block, .. } = &declarations[0] {
            assert_eq!(block.statements.len(), 1);
            if let Stmt::ExprStmt(Expr::While { body, .. }, _) = &block.statements[0] {
                assert_eq!(body.statements.len(), 2);
                assert!(matches!(body.statements[0], Stmt::Break(_)));
                assert!(matches!(body.statements[1], Stmt::Continue(_)));
            } else {
                panic!("Expected while loop statement");
            }
        } else {
            panic!("Expected function declaration");
        }
    }

    #[test]
    fn test_try_catch_disallowed_diagnostic() {
        let source = "fn run() -> void { try { let x = 1 } catch { } }";
        let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
        let mut parser = Parser::new(lexer);

        let (_declarations, diags, _) = parser.parse_program();
        assert!(
            diags.iter().any(|d| d.message.contains("Traditional 'try/catch' exceptions are not supported")),
            "Expected try/catch unsupported diagnostic, got: {:?}",
            diags.iter().map(|d| &d.message).collect::<Vec<_>>()
        );
    }

    #[test]
    fn test_throw_disallowed_diagnostic() {
        let source = "fn run() -> void { throw 42 }";
        let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
        let mut parser = Parser::new(lexer);

        let (_declarations, diags, _) = parser.parse_program();
        assert!(
            diags.iter().any(|d| d.message.contains("'throw' exceptions are not supported")),
            "Expected throw unsupported diagnostic, got: {:?}",
            diags.iter().map(|d| &d.message).collect::<Vec<_>>()
        );
    }

    #[test]
    fn test_parse_try_operator() {
        let source = "fn run() -> void { let x = foo()? }";
        let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
        let mut parser = Parser::new(lexer);

        let (declarations, diags, _) = parser.parse_program();
        assert!(diags.is_empty(), "Parse errors: {:?}", diags);
        assert_eq!(declarations.len(), 1);
        if let Decl::Function { body: block, .. } = &declarations[0] {
            assert_eq!(block.statements.len(), 1);
            if let Stmt::Let { value: Some(expr), .. } = &block.statements[0] {
                assert!(matches!(expr, Expr::Try(..)));
            } else {
                panic!("Expected let statement with initializer");
            }
        } else {
            panic!("Expected function declaration");
        }
    }

    #[test]
    fn test_parse_await_postfix_and_opt_index() {
        let source = r#"
async fn run() -> void {
    let a = await svc.fetch()?
    let b = await svc.fetch()!
    let c = await (svc.fetch()?)
    let d = xs?[0]
}
"#;
        let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
        let mut parser = Parser::new(lexer);
        let (declarations, diags, _) = parser.parse_program();
        assert!(diags.is_empty(), "Parse errors: {:?}", diags);
        if let Decl::Function { body, .. } = &declarations[0] {
            if let Stmt::Let { value: Some(e), .. } = &body.statements[0] {
                assert!(matches!(e, Expr::Try(inner, _) if matches!(&**inner, Expr::Await(..))));
            } else {
                panic!("Expected a");
            }
            if let Stmt::Let { value: Some(e), .. } = &body.statements[1] {
                assert!(matches!(e, Expr::ForceUnwrap(inner, _) if matches!(&**inner, Expr::Await(..))));
            } else {
                panic!("Expected b");
            }
            if let Stmt::Let { value: Some(e), .. } = &body.statements[2] {
                assert!(matches!(e, Expr::Await(inner, _) if matches!(&**inner, Expr::Try(..))));
            } else {
                panic!("Expected c");
            }
            if let Stmt::Let { value: Some(e), .. } = &body.statements[3] {
                assert!(matches!(e, Expr::OptionalIndex { .. }));
            } else {
                panic!("Expected d");
            }
        } else {
            panic!("Expected function");
        }
    }

    #[test]
    fn test_parser_doc_comment_else_if_fn_opt_generic_cmp_and_escaped_dollar() {
        let source = r#"
fn run(cb: ((int) -> string)?) -> int {
    /// doc inside block
    if false {
        return 1
    } else if true {
        let ok = pair(1 < 2, 4 > 3)
        let s = "price: \$10 and \$x"
        return 2
    } else {
        return 3
    }
}
"#;
        let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
        let mut parser = Parser::new(lexer);
        let (decls, diags, _) = parser.parse_program();
        assert!(diags.is_empty(), "Unexpected parse errors: {:?}", diags);
        assert_eq!(decls.len(), 1);
    }

    #[test]
    fn test_parse_inline_catch_and_reserved_errors() {
        let source = r#"
fn run() -> int {
    let a = fetch() catch err {
        return -1
    }
    let b = fetch() catch { 0 }
    let c = fetch() catch err => err.len
    let d = fetch() catch => 42
    return a + b + c + d
}
"#;
        let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
        let mut parser = Parser::new(lexer);
        let (decls, diags, _) = parser.parse_program();
        assert!(diags.is_empty(), "Unexpected parse errors: {:?}", diags);
        assert_eq!(decls.len(), 1);

        let bad_catch = "fn main() {\n    catch { }\n}\n";
        let (_, catch_diags, _) = Parser::new(Lexer::new(bad_catch, pace_span::FileId::DUMMY)).parse_program();
        assert!(
            catch_diags.iter().any(|d| d.message.contains("'catch' must follow an expression")),
            "Expected catch hint, got: {:?}",
            catch_diags
        );
    }

    #[test]
    fn test_parse_match_upgrades() {
        let source = r#"
fn classify(x: int?, b: bool, r: Result<int, string>) -> int {
    let a = match x {
        null => 0,
        1 | 2 | -1 => 10,
        v if v > 5 => {
            let y = v * 2
            y
        },
        _ => 1
    }
    let c = match b {
        true => 1,
        false => 0
    }
    let d = match r {
        ok(v) => v,
        error(e) => e.len
    }
    return a + c + d
}
"#;
        let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
        let mut parser = Parser::new(lexer);
        let (decls, diags, _) = parser.parse_program();
        assert!(diags.is_empty(), "Unexpected parse errors: {:?}", diags);
        assert_eq!(decls.len(), 1);
    }

    #[test]
    fn test_parse_compound_assign_range_and_set_literal() {
        let source = r#"
fn main() {
    var x = 10
    x += 5
    x -= 2
    x *= 3
    x /= 3
    x %= 4
    let s = {1, 2, 3}
    let m = {"a": 1}
    for i in 0..5 {
        x += i
    }
    for j in 1..=3 {
        x += j
    }
}
"#;
        let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
        let mut parser = Parser::new(lexer);
        let (decls, diags, _) = parser.parse_program();
        assert!(diags.is_empty(), "Unexpected parse errors: {:?}", diags);
        assert_eq!(decls.len(), 1);
    }

    #[test]
    fn test_parse_extern_fn_and_link() {
        let source = r#"
@link("sqlite3")
extern fn sqlite3_open(filename: string, db: Ptr) -> int
extern fn c_noop()
"#;
        let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
        let mut parser = Parser::new(lexer);
        let (decls, diags, _) = parser.parse_program();
        assert!(diags.is_empty(), "Unexpected parse errors: {:?}", diags);
        assert_eq!(decls.len(), 2);

        match &decls[0] {
            Decl::Function {
                name,
                is_extern,
                annotations,
                params,
                return_type,
                ..
            } => {
                assert_eq!(name.name, "sqlite3_open");
                assert!(*is_extern);
                assert_eq!(annotations.len(), 1);
                assert_eq!(annotations[0].name.name, "link");
                assert_eq!(params.len(), 2);
                assert!(return_type.is_some());
            }
            _ => panic!("Expected Function"),
        }

        // extern fn with a body must be rejected
        let bad = "extern fn bad() -> int { return 0 }";
        let mut bad_parser = Parser::new(Lexer::new(bad, pace_span::FileId::DUMMY));
        let (_, bad_diags, _) = bad_parser.parse_program();
        assert!(!bad_diags.is_empty());
    }

    #[test]
    fn test_parse_bitwise_and_nested_generics() {
        let source = r#"
fn bits(a: int, b: int, nested: List<List<int>>) -> int {
    var x = (a & b) | (a ^ b)
    x = (x << 2) >> 1
    x &= 255
    x |= 1
    x ^= 2
    x <<= 1
    x >>= 1
    return x + nested.len
}
"#;
        let mut parser = Parser::new(Lexer::new(source, pace_span::FileId::DUMMY));
        let (decls, diags, _) = parser.parse_program();
        assert!(diags.is_empty(), "Unexpected parse errors: {:?}", diags);
        assert_eq!(decls.len(), 1);
    }

    #[test]
    fn test_interpolated_string_empty_non_expr_and_spans() {
        // Empty ${}
        let mut p1 = Parser::new(Lexer::new(r#"let a = "${}""#, pace_span::FileId::DUMMY));
        let (_, d1, _) = p1.parse_program();
        assert!(!d1.is_empty(), "Expected error for empty ${{}}");

        // Non-expression ${let x = 1}
        let mut p2 = Parser::new(Lexer::new(r#"let b = "${let x = 1}""#, pace_span::FileId::DUMMY));
        let (_, d2, _) = p2.parse_program();
        assert!(!d2.is_empty(), "Expected error for statement inside ${{...}}");

        // Unterminated ${x
        let mut p3 = Parser::new(Lexer::new(r#"let c = "${x""#, pace_span::FileId::DUMMY));
        let (_, d3, _) = p3.parse_program();
        assert!(!d3.is_empty(), "Expected error for unterminated ${{...}}");

        // Segment spans with escaped \$
        let src = r#"let d = "\$5 ${x}""#;
        let mut p4 = Parser::new(Lexer::new(src, pace_span::FileId::DUMMY));
        let (decls, d4, _) = p4.parse_program();
        assert!(d4.is_empty(), "Unexpected diags: {:?}", d4);
        if let Decl::Let {
            value: Some(pace_ast::Expr::InterpolatedString(parts, _)),
            ..
        } = &decls[0]
        {
            if let pace_ast::Expr::StringLiteral(_, span) = &parts[0] {
                assert_eq!(&src[span.start as usize..span.end as usize], r#"\$5 "#);
            } else {
                panic!("Expected StringLiteral segment");
            }
        } else {
            panic!("Expected InterpolatedString");
        }
    }

    #[test]
    fn test_trailing_commas_brace_errors_recovery_and_bodiless_fn() {
        // 1. Trailing commas in ListLiteral, Call args, Closure params, import show/hide, and with
        let good_src = r#"
import std.io show println,
import std.math hide sin, cos,
trait A { fn a() }
trait B { fn b() }
class Box with A, B, {
    fn a() {}
    fn b() {}
}
fn main() {
    let xs = [1, 2, 3,]
    let f = (a: int, b: int,) => a + b
    let res = f(1, 2,)
    println(res,)
}
"#;
        let mut p_good = Parser::new(Lexer::new(good_src, pace_span::FileId::DUMMY));
        let (decls, diags, _) = p_good.parse_program();
        assert!(diags.is_empty(), "Unexpected diags: {:?}", diags);
        assert_eq!(decls.len(), 6);

        // 2. Inner { ... } error surfaces real diagnostic instead of LBrace
        let bad_map = "let m = { \"a\": }";
        let mut p_map = Parser::new(Lexer::new(bad_map, pace_span::FileId::DUMMY));
        let (_, map_diags, _) = p_map.parse_program();
        assert!(!map_diags.is_empty());
        assert!(
            !map_diags[0].message.contains("LBrace"),
            "Expected inner parse error, got: {:?}",
            map_diags[0]
        );

        // 3. Bodiless non-trait fn must error
        let bodiless_fn = "fn foo(x: int) -> int";
        let mut p_fn = Parser::new(Lexer::new(bodiless_fn, pace_span::FileId::DUMMY));
        let (_, fn_diags, _) = p_fn.parse_program();
        assert!(!fn_diags.is_empty(), "Expected error on bodiless non-trait fn");

        // 4. Recovery inside parse_block, type decls, and match
        let recover_src = r#"
struct S {
    let bad =
    let ok: int
}
fn test_rec(x: int) -> int {
    let a =
    let b = 10
    let m = match x {
        1 =>
        2 => 20
    }
    return b
}
"#;
        let mut p_rec = Parser::new(Lexer::new(recover_src, pace_span::FileId::DUMMY));
        let (rec_decls, rec_diags, _) = p_rec.parse_program();
        assert!(!rec_diags.is_empty());
        assert_eq!(rec_decls.len(), 2, "Should recover both S and test_rec");
    }
}
