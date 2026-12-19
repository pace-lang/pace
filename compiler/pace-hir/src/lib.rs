mod derive;
pub mod hir;
pub mod lowering;

pub use hir::*;
pub use lowering::LoweringContext;

#[cfg(test)]
mod tests {
    use super::*;
    use pace_lexer::Lexer;
    use pace_parser::Parser;
    use pace_span::SourceMap;

    fn parse_and_lower(source: &str) -> Result<Program, String> {
        let mut sm = SourceMap::new();
        let file_id = sm.add_file("test.pace".to_string(), source.to_string());

        let lexer = Lexer::new(source, file_id);
        let mut parser = Parser::new(lexer);
        let (declarations, diags, comments) = parser.parse_program();
        if !diags.is_empty() {
            panic!("Parse errors: {:?}", diags);
        }

        let module_name = pace_span::intern("test");
        let mut modules = std::collections::BTreeMap::new();
        modules.insert(
            module_name,
            pace_ast::Module {
                name: module_name,
                file_id,
                declarations,
                comments,
            },
        );

        let ast_program = pace_ast::Program {
            modules,
            module_order: vec![module_name],
            span: pace_span::Span::DUMMY,
        };

        let mut lowerer = lowering::LoweringContext::new();
        lowerer.lower_program(ast_program)
    }

    #[test]
    fn test_lower_function() {
        let source = "fn identity(a: int) -> int { return a }";
        let hir_program = parse_and_lower(source).expect("Lowering failed");

        let module = hir_program.modules.get(&pace_span::intern("test")).unwrap();
        assert_eq!(module.declarations.len(), 1);

        match &module.declarations[0] {
            Decl::Function {
                name, params, body, ..
            } => {
                assert_eq!(name.as_str(), "identity");
                assert_eq!(params.len(), 1);
                assert_eq!(params[0].1.as_str(), "a");

                assert_eq!(body.statements.len(), 1);
                match &body.statements[0] {
                    Stmt::Return(Some(Expr::Ident(_, id, _, _)), _) => {
                        assert_eq!(id.as_str(), "a");
                    }
                    _ => panic!("Expected return statement with identifier"),
                }
            }
            _ => panic!("Expected a function"),
        }
    }

    #[test]
    fn test_lower_struct() {
        let source = "struct Point { var x: int, var y: int }";
        let hir_program = parse_and_lower(source).expect("Lowering failed");

        let module = hir_program.modules.get(&pace_span::intern("test")).unwrap();
        assert_eq!(module.declarations.len(), 1);

        match &module.declarations[0] {
            Decl::Struct { name, fields, .. } => {
                assert_eq!(name.as_str(), "Point");
                assert_eq!(fields.len(), 2);
                assert_eq!(fields[0].name.as_str(), "x");
                assert_eq!(fields[1].name.as_str(), "y");
            }
            _ => panic!("Expected a struct"),
        }
    }

    #[test]
    fn test_nested_block_shadowing() {
        let source = "fn test_scope() -> int { let x = 1 if true { let x = 2 } return x }";
        let hir_program = parse_and_lower(source).expect("Lowering failed");

        let module = hir_program.modules.get(&pace_span::intern("test")).unwrap();
        assert_eq!(module.declarations.len(), 1);

        match &module.declarations[0] {
            Decl::Function { body, .. } => {
                assert_eq!(body.statements.len(), 3);
                let outer_id = match &body.statements[0] {
                    Stmt::Let { id, .. } => *id,
                    _ => panic!("Expected outer let"),
                };
                match &body.statements[2] {
                    Stmt::Return(Some(Expr::Ident(ret_id, name, _, _)), _) => {
                        assert_eq!(name.as_str(), "x");
                        assert_eq!(
                            *ret_id, outer_id,
                            "Return should resolve to outer x, not inner shadowed x"
                        );
                    }
                    _ => panic!("Expected return with ident"),
                }
            }
            _ => panic!("Expected a function"),
        }
    }

    #[test]
    fn test_cfg_os_filtering() {
        let source = r#"
@cfg(os = "macos")
@link(framework: "Security")
extern fn mac_only() -> i32

@cfg(os = "linux")
@link("crypto")
extern fn linux_only() -> i32

fn always() {}
"#;
        let mut sm = pace_span::SourceMap::new();
        let fid = sm.add_file("test_cfg.pace".to_string(), source.to_string());
        let mut parser = Parser::new(Lexer::new(source, fid));
        let (decls, _, _) = parser.parse_program();
        let mut modules = std::collections::BTreeMap::new();
        modules.insert(
            pace_span::intern("test"),
            pace_ast::Module {
                name: pace_span::intern("test"),
                file_id: fid,
                declarations: decls,
                comments: vec![],
            },
        );
        let ast_prog = pace_ast::Program {
            modules,
            module_order: vec![pace_span::intern("test")],
            span: pace_span::Span::DUMMY,
        };

        let hir_linux = LoweringContext::with_target_os("linux")
            .lower_program(ast_prog.clone())
            .expect("linux lowering failed");
        let linux_decls = &hir_linux
            .modules
            .get(&pace_span::intern("test"))
            .unwrap()
            .declarations;
        assert_eq!(linux_decls.len(), 2);
        assert!(
            matches!(&linux_decls[0], Decl::Function { name, .. } if name.as_str() == "linux_only")
        );
        assert!(
            matches!(&linux_decls[1], Decl::Function { name, .. } if name.as_str() == "always")
        );

        let hir_macos = LoweringContext::with_target_os("macos")
            .lower_program(ast_prog)
            .expect("macos lowering failed");
        let macos_decls = &hir_macos
            .modules
            .get(&pace_span::intern("test"))
            .unwrap()
            .declarations;
        assert_eq!(macos_decls.len(), 2);
        assert!(
            matches!(&macos_decls[0], Decl::Function { name, .. } if name.as_str() == "mac_only")
        );
        assert!(
            matches!(&macos_decls[1], Decl::Function { name, .. } if name.as_str() == "always")
        );
    }

    #[test]
    fn test_derive_eq_and_to_string_on_struct_and_enum() {
        let source = r#"
@derive(Eq, ToString)
struct Point {
    x: int
    y: int
}

@derive(Eq, ToString)
struct Custom {
    x: int
    fn toString() -> string {
        return "custom"
    }
}

@derive(Eq, ToString)
enum Status {
    Ok
    Err(code: int, msg: string)
}
"#;
        let hir = parse_and_lower(source).expect("Lowering with @derive failed");
        let decls = &hir
            .modules
            .get(&pace_span::intern("test"))
            .unwrap()
            .declarations;

        // Point should have synthesized Point_equals and Point_toString
        match &decls[0] {
            Decl::Struct { methods, .. } => {
                let names: Vec<_> = methods
                    .iter()
                    .filter_map(|m| match m {
                        Decl::Function { name, .. } => Some(name.as_str()),
                        _ => None,
                    })
                    .collect();
                assert_eq!(names, vec!["Point_equals", "Point_toString"]);
            }
            _ => panic!("Expected struct Point"),
        }

        // Custom keeps manual toString and only synthesizes Custom_equals
        match &decls[1] {
            Decl::Struct { methods, .. } => {
                let names: Vec<_> = methods
                    .iter()
                    .filter_map(|m| match m {
                        Decl::Function { name, .. } => Some(name.as_str()),
                        _ => None,
                    })
                    .collect();
                assert_eq!(names, vec!["Custom_toString", "Custom_equals"]);
            }
            _ => panic!("Expected struct Custom"),
        }

        // Status enum gets a companion Extension with equals & toString
        assert_eq!(decls.len(), 4);
        match &decls[3] {
            Decl::Extension { id, methods, .. } => {
                let prefix = format!("__ext_{}_", id.0);
                let names: Vec<_> = methods
                    .iter()
                    .filter_map(|m| match m {
                        Decl::Function { name, .. } => Some(name.trim_prefix(&prefix)),
                        _ => None,
                    })
                    .collect();
                assert_eq!(names, vec!["equals", "toString"]);
            }
            _ => panic!("Expected companion extension for Status"),
        }
    }

    #[test]
    fn test_derive_unknown_rejected() {
        let source = "@derive(Ord)\nstruct A { x: int }";
        let err = parse_and_lower(source).unwrap_err();
        assert!(err.contains("Unknown derive 'Ord'"), "got: {}", err);
    }
}
