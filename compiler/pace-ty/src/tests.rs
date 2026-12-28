use super::*;
use pace_hir::LoweringContext;
use pace_lexer::Lexer;
use pace_parser::Parser;

#[test]
fn test_typechecker_success() {
    let source = "let x = 42 let y = x + 1";
    let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
    let mut parser = Parser::new(lexer);
    let (ast, diags, _comments) = parser.parse_program();
    assert!(diags.is_empty(), "Parse errors");

    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("main"),
        pace_ast::Module {
            name: pace_span::intern("main"),
            file_id: pace_span::FileId::DUMMY,
            declarations: ast,
            comments: vec![],
        },
    );
    let program = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("main")],
        span: pace_span::Span::DUMMY,
    };

    let mut lowerer = LoweringContext::new();
    let hir = lowerer.lower_program(program).expect("HIR lowering failed");

    let mut tc = TypeChecker::new();
    tc.check_program(&hir).expect("Typecheck failed");
}

#[test]
fn test_typechecker_failure() {
    let source = "let x = \"hello\" let y = x + 1";
    let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
    let mut parser = Parser::new(lexer);
    let (ast, diags, _comments) = parser.parse_program();
    assert!(diags.is_empty(), "Parse errors");

    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("main"),
        pace_ast::Module {
            name: pace_span::intern("main"),
            file_id: pace_span::FileId::DUMMY,
            declarations: ast,
            comments: vec![],
        },
    );
    let program = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("main")],
        span: pace_span::Span::DUMMY,
    };

    let mut lowerer = LoweringContext::new();
    let hir = lowerer.lower_program(program).expect("HIR lowering failed");

    let mut tc = TypeChecker::new();
    let result = tc.check_program(&hir);

    assert!(result.is_err());
    assert!(
        result
            .unwrap_err()
            .contains("Type mismatch in binary operation: string and int")
    );
}

#[test]
fn test_user_facing_type_diagnostics() {
    let source = "class User {} let u: User = 123";
    let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
    let mut parser = Parser::new(lexer);
    let (ast, diags, _) = parser.parse_program();
    assert!(diags.is_empty(), "Parse errors");

    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("main"),
        pace_ast::Module {
            name: pace_span::intern("main"),
            file_id: pace_span::FileId::DUMMY,
            declarations: ast,
            comments: vec![],
        },
    );
    let program = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("main")],
        span: pace_span::Span::DUMMY,
    };

    let mut lowerer = LoweringContext::new();
    let hir = lowerer.lower_program(program).expect("HIR lowering failed");

    let mut tc = TypeChecker::new();
    let result = tc.check_program(&hir);
    assert!(result.is_err());
    let errs = &tc.reporter.diagnostics;
    assert!(!errs.is_empty());
    assert!(
        errs.iter()
            .any(|d| d.message.contains("Type mismatch: expected User, got int")),
        "Expected 'Type mismatch: expected User, got int' in diagnostics: {:?}",
        errs.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
}

#[test]
fn test_unknown_type_error() {
    let source = "class Service { fn process(user: NonExistentType) -> void {} }";
    let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
    let mut parser = Parser::new(lexer);
    let (ast, diags, _) = parser.parse_program();
    assert!(diags.is_empty(), "Parse errors");

    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("main"),
        pace_ast::Module {
            name: pace_span::intern("main"),
            file_id: pace_span::FileId::DUMMY,
            declarations: ast,
            comments: vec![],
        },
    );
    let program = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("main")],
        span: pace_span::Span::DUMMY,
    };

    let mut lowerer = LoweringContext::new();
    let hir = lowerer.lower_program(program).expect("HIR lowering failed");

    let mut tc = TypeChecker::new();
    let result = tc.check_program(&hir);

    assert!(
        result.is_err(),
        "Expected type checker error on unknown type"
    );
    assert!(
        result.unwrap_err().contains("Type resolution failed"),
        "Expected type resolution failure"
    );
}

#[test]
fn test_loop_break_continue_success() {
    let source = "fn run() -> void { while true { if true { break } else { continue } } }";
    let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
    let mut parser = Parser::new(lexer);
    let (ast, diags, _) = parser.parse_program();
    assert!(diags.is_empty(), "Parse errors: {:?}", diags);

    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("main"),
        pace_ast::Module {
            name: pace_span::intern("main"),
            file_id: pace_span::FileId::DUMMY,
            declarations: ast,
            comments: vec![],
        },
    );
    let program = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("main")],
        span: pace_span::Span::DUMMY,
    };

    let mut lowerer = LoweringContext::new();
    let hir = lowerer.lower_program(program).expect("HIR lowering failed");

    let mut tc = TypeChecker::new();
    tc.check_program(&hir)
        .expect("Typecheck failed for valid break/continue");
}

#[test]
fn test_break_outside_loop_diagnostic() {
    let source = "fn run() -> void { break }";
    let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
    let mut parser = Parser::new(lexer);
    let (ast, diags, _) = parser.parse_program();
    assert!(diags.is_empty(), "Parse errors: {:?}", diags);

    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("main"),
        pace_ast::Module {
            name: pace_span::intern("main"),
            file_id: pace_span::FileId::DUMMY,
            declarations: ast,
            comments: vec![],
        },
    );
    let program = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("main")],
        span: pace_span::Span::DUMMY,
    };

    let mut lowerer = LoweringContext::new();
    let hir = lowerer.lower_program(program).expect("HIR lowering failed");

    let mut tc = TypeChecker::new();
    let result = tc.check_program(&hir);
    assert!(result.is_err(), "Expected error for break outside loop");
    assert!(
        tc.reporter
            .diagnostics
            .iter()
            .any(|d| d.message.contains("Cannot 'break' outside of a loop")),
        "Expected \"Cannot 'break' outside of a loop\" error: {:?}",
        tc.reporter
            .diagnostics
            .iter()
            .map(|d| &d.message)
            .collect::<Vec<_>>()
    );
}

#[test]
fn test_continue_outside_loop_diagnostic() {
    let source = "fn run() -> void { continue }";
    let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
    let mut parser = Parser::new(lexer);
    let (ast, diags, _) = parser.parse_program();
    assert!(diags.is_empty(), "Parse errors: {:?}", diags);

    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("main"),
        pace_ast::Module {
            name: pace_span::intern("main"),
            file_id: pace_span::FileId::DUMMY,
            declarations: ast,
            comments: vec![],
        },
    );
    let program = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("main")],
        span: pace_span::Span::DUMMY,
    };

    let mut lowerer = LoweringContext::new();
    let hir = lowerer.lower_program(program).expect("HIR lowering failed");

    let mut tc = TypeChecker::new();
    let result = tc.check_program(&hir);
    assert!(result.is_err(), "Expected error for continue outside loop");
    assert!(
        tc.reporter
            .diagnostics
            .iter()
            .any(|d| d.message.contains("Cannot 'continue' outside of a loop")),
        "Expected \"Cannot 'continue' outside of a loop\" error: {:?}",
        tc.reporter
            .diagnostics
            .iter()
            .map(|d| &d.message)
            .collect::<Vec<_>>()
    );
}

#[test]
fn test_trait_method_resolution() {
    let source = "trait Printable { fn toString() -> string } struct Item with Printable { fn toString() -> string { return \"item\" } } fn main() -> void {}";
    let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
    let mut parser = Parser::new(lexer);
    let (ast, diags, _) = parser.parse_program();
    assert!(diags.is_empty(), "Parse errors: {:?}", diags);

    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("main"),
        pace_ast::Module {
            name: pace_span::intern("main"),
            file_id: pace_span::FileId::DUMMY,
            declarations: ast,
            comments: vec![],
        },
    );
    let program = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("main")],
        span: pace_span::Span::DUMMY,
    };

    let mut lowerer = LoweringContext::new();
    let mut hir = lowerer.lower_program(program).expect("HIR lowering failed");

    let mut tc = TypeChecker::new();
    hir.resolve_traits(&mut tc.reporter);
    assert!(
        tc.reporter.diagnostics.is_empty(),
        "Expected no trait resolution errors, got: {:?}",
        tc.reporter
            .diagnostics
            .iter()
            .map(|d| &d.message)
            .collect::<Vec<_>>()
    );
    tc.check_program(&hir)
        .expect("Typecheck failed for trait method");
}

#[test]
fn test_trait_missing_method_diagnostic() {
    let source = "trait Printable { fn toString() -> string } struct Item with Printable {} fn main() -> void {}";
    let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
    let mut parser = Parser::new(lexer);
    let (ast, diags, _) = parser.parse_program();
    assert!(diags.is_empty(), "Parse errors: {:?}", diags);

    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("main"),
        pace_ast::Module {
            name: pace_span::intern("main"),
            file_id: pace_span::FileId::DUMMY,
            declarations: ast,
            comments: vec![],
        },
    );
    let program = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("main")],
        span: pace_span::Span::DUMMY,
    };

    let mut lowerer = LoweringContext::new();
    let mut hir = lowerer.lower_program(program).expect("HIR lowering failed");

    let mut tc = TypeChecker::new();
    hir.resolve_traits(&mut tc.reporter);
    assert!(
        tc.reporter
            .diagnostics
            .iter()
            .any(|d| d.message.contains("required method 'toString'")),
        "Expected diagnostic mentioning 'toString', got: {:?}",
        tc.reporter
            .diagnostics
            .iter()
            .map(|d| &d.message)
            .collect::<Vec<_>>()
    );
}

#[test]
fn test_option_generic_type() {
    let source = "let a: Option<int> = null let b: int? = a";
    let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
    let mut parser = Parser::new(lexer);
    let (ast, diags, _) = parser.parse_program();
    assert!(diags.is_empty(), "Parse errors: {:?}", diags);

    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("main"),
        pace_ast::Module {
            name: pace_span::intern("main"),
            file_id: pace_span::FileId::DUMMY,
            declarations: ast,
            comments: vec![],
        },
    );
    let program = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("main")],
        span: pace_span::Span::DUMMY,
    };

    let mut lowerer = LoweringContext::new();
    let hir = lowerer.lower_program(program).expect("HIR lowering failed");

    let mut tc = TypeChecker::new();
    tc.check_program(&hir)
        .expect("Typecheck failed for Option<int>");
}

#[test]
fn test_result_generic_and_try_operator_success() {
    let source =
        "fn helper(r: Result<int, string>) -> Result<int, string> { let x: int = r? return r }";
    let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
    let mut parser = Parser::new(lexer);
    let (ast, diags, _) = parser.parse_program();
    assert!(diags.is_empty(), "Parse errors: {:?}", diags);

    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("main"),
        pace_ast::Module {
            name: pace_span::intern("main"),
            file_id: pace_span::FileId::DUMMY,
            declarations: ast,
            comments: vec![],
        },
    );
    let program = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("main")],
        span: pace_span::Span::DUMMY,
    };

    let mut lowerer = LoweringContext::new();
    let hir = lowerer.lower_program(program).expect("HIR lowering failed");

    let mut tc = TypeChecker::new();
    tc.check_program(&hir)
        .expect("Typecheck failed for Result and ?");
}

#[test]
fn test_try_operator_in_non_result_function_diagnostic() {
    let source = "fn helper(r: Result<int, string>) -> void { let x = r? }";
    let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
    let mut parser = Parser::new(lexer);
    let (ast, diags, _) = parser.parse_program();
    assert!(diags.is_empty(), "Parse errors: {:?}", diags);

    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("main"),
        pace_ast::Module {
            name: pace_span::intern("main"),
            file_id: pace_span::FileId::DUMMY,
            declarations: ast,
            comments: vec![],
        },
    );
    let program = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("main")],
        span: pace_span::Span::DUMMY,
    };

    let mut lowerer = LoweringContext::new();
    let hir = lowerer.lower_program(program).expect("HIR lowering failed");

    let mut tc = TypeChecker::new();
    let result = tc.check_program(&hir);
    assert!(
        result.is_err(),
        "Expected error for ? in non-Result function"
    );
    assert!(
        tc.reporter.diagnostics.iter().any(|d| d
            .message
            .contains("The '?' operator can only be used in a function that returns 'Result'")),
        "Expected non-Result function error: {:?}",
        tc.reporter
            .diagnostics
            .iter()
            .map(|d| &d.message)
            .collect::<Vec<_>>()
    );
}

#[test]
fn test_try_operator_error_type_mismatch_diagnostic() {
    let source = "fn helper(r: Result<int, string>, res: Result<int, int>) -> Result<int, int> { let x = r? return res }";
    let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
    let mut parser = Parser::new(lexer);
    let (ast, diags, _) = parser.parse_program();
    assert!(diags.is_empty(), "Parse errors: {:?}", diags);

    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("main"),
        pace_ast::Module {
            name: pace_span::intern("main"),
            file_id: pace_span::FileId::DUMMY,
            declarations: ast,
            comments: vec![],
        },
    );
    let program = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("main")],
        span: pace_span::Span::DUMMY,
    };

    let mut lowerer = LoweringContext::new();
    let hir = lowerer.lower_program(program).expect("HIR lowering failed");

    let mut tc = TypeChecker::new();
    let result = tc.check_program(&hir);
    assert!(
        result.is_err(),
        "Expected error for ? with mismatched error type"
    );
    assert!(
        tc.reporter.diagnostics.iter().any(|d| d.message.contains(
            "cannot propagate error type 'string' from function returning error type 'int'"
        )),
        "Expected error type mismatch error: {:?}",
        tc.reporter
            .diagnostics
            .iter()
            .map(|d| &d.message)
            .collect::<Vec<_>>()
    );
}

#[test]
fn test_try_operator_optional_success() {
    let source = "fn helper(opt: int?) -> int? { let x: int = opt? return opt }";
    let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
    let mut parser = Parser::new(lexer);
    let (ast, diags, _) = parser.parse_program();
    assert!(diags.is_empty(), "Parse errors: {:?}", diags);

    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("main"),
        pace_ast::Module {
            name: pace_span::intern("main"),
            file_id: pace_span::FileId::DUMMY,
            declarations: ast,
            comments: vec![],
        },
    );
    let program = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("main")],
        span: pace_span::Span::DUMMY,
    };

    let mut lowerer = LoweringContext::new();
    let hir = lowerer.lower_program(program).expect("HIR lowering failed");

    let mut tc = TypeChecker::new();
    tc.check_program(&hir)
        .expect("Typecheck failed for ? on optional");
}

fn check_two_modules(secret_src: &str, main_src: &str) -> Result<(), Vec<String>> {
    let mut modules = std::collections::BTreeMap::new();
    for (name, src) in [("secret", secret_src), ("main", main_src)] {
        let lexer = Lexer::new(src, pace_span::FileId::DUMMY);
        let mut parser = Parser::new(lexer);
        let (ast, diags, _) = parser.parse_program();
        assert!(diags.is_empty(), "Parse errors in {}: {:?}", name, diags);
        modules.insert(
            pace_span::intern(name),
            pace_ast::Module {
                name: pace_span::intern(name),
                file_id: pace_span::FileId::DUMMY,
                declarations: ast,
                comments: vec![],
            },
        );
    }
    let program = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("secret"), pace_span::intern("main")],
        span: pace_span::Span::DUMMY,
    };
    let mut lowerer = LoweringContext::new();
    let hir = lowerer.lower_program(program).expect("HIR lowering failed");
    let mut tc = TypeChecker::new();
    match tc.check_program(&hir) {
        Ok(()) => Ok(()),
        Err(e) => {
            let mut msgs: Vec<String> = tc
                .reporter
                .diagnostics
                .iter()
                .map(|d| d.message.clone())
                .collect();
            msgs.push(e);
            Err(msgs)
        }
    }
}

#[test]
fn test_top_level_private_wildcard_import_blocked() {
    let secret =
        "fn hiddenFn() -> int { return 1 }\nexport fn publicFn() -> int { return hiddenFn() }";
    let main = "import secret { * }\nfn main() { let x = hiddenFn() }";
    let res = check_two_modules(secret, main);
    assert!(
        res.is_err(),
        "Expected private symbol to be inaccessible via wildcard import"
    );

    let main_ok = "import secret { * }\nfn main() { let x = publicFn() }";
    assert!(
        check_two_modules(secret, main_ok).is_ok(),
        "Public symbol should be accessible"
    );
}

#[test]
fn test_top_level_private_alias_import_blocked() {
    let secret = "fn hiddenFn() -> int { return 1 }\nstruct HiddenData { x: int }";
    let main = "import secret as s\nfn main() { let x = s.hiddenFn() }";
    let err = check_two_modules(secret, main).expect_err("Expected private symbol error");
    assert!(
        err.iter()
            .any(|m| m.contains("is private in module 'secret'")),
        "Expected private diagnostic, got: {:?}",
        err
    );
}

#[test]
fn test_enum_match_non_exhaustive_diagnostic() {
    let source = "
        enum Status { ok, pending, failed }
        fn check(s: Status) -> int {
            match s {
                ok => 1
                pending => 2
            }
        }
        fn main() {}
    ";
    let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
    let mut parser = Parser::new(lexer);
    let (ast, diags, _) = parser.parse_program();
    assert!(diags.is_empty(), "Parse errors: {:?}", diags);

    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("main"),
        pace_ast::Module {
            name: pace_span::intern("main"),
            file_id: pace_span::FileId::DUMMY,
            declarations: ast,
            comments: vec![],
        },
    );
    let program = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("main")],
        span: pace_span::Span::DUMMY,
    };
    let mut lowerer = LoweringContext::new();
    let hir = lowerer.lower_program(program).expect("HIR lowering failed");
    let mut tc = TypeChecker::new();
    let res = tc.check_program(&hir);
    assert!(res.is_err(), "Expected non-exhaustive match error");
    assert!(
        tc.reporter.diagnostics.iter().any(|d| d
            .message
            .contains("Non-exhaustive match: missing variant 'failed'")),
        "Expected missing variant 'failed', got: {:?}",
        tc.reporter
            .diagnostics
            .iter()
            .map(|d| &d.message)
            .collect::<Vec<_>>()
    );
}

#[test]
fn test_enum_match_exhaustive_and_catchall_success() {
    let source = "
        enum Status { ok, pending, failed }
        fn checkAll(s: Status) -> int {
            match s {
                ok => 1
                pending => 2
                failed => 3
            }
        }
        fn checkCatchAll(s: Status) -> int {
            match s {
                ok => 1
                _ => 0
            }
        }
        fn main() {}
    ";
    let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
    let mut parser = Parser::new(lexer);
    let (ast, diags, _) = parser.parse_program();
    assert!(diags.is_empty(), "Parse errors: {:?}", diags);

    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("main"),
        pace_ast::Module {
            name: pace_span::intern("main"),
            file_id: pace_span::FileId::DUMMY,
            declarations: ast,
            comments: vec![],
        },
    );
    let program = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("main")],
        span: pace_span::Span::DUMMY,
    };
    let mut lowerer = LoweringContext::new();
    let hir = lowerer.lower_program(program).expect("HIR lowering failed");
    let mut tc = TypeChecker::new();
    tc.check_program(&hir)
        .expect("Exhaustive match should typecheck");
}

#[test]
fn test_unit_and_never_types() {
    let source = "
        fn logMsg(msg: string) -> Unit {
            println(msg)
        }
        fn failForever() -> Never {
            while true {}
        }
        fn main() {
            logMsg(\"hi\")
        }
    ";
    let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
    let mut parser = Parser::new(lexer);
    let (ast, diags, _) = parser.parse_program();
    assert!(diags.is_empty(), "Parse errors: {:?}", diags);

    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("main"),
        pace_ast::Module {
            name: pace_span::intern("main"),
            file_id: pace_span::FileId::DUMMY,
            declarations: ast,
            comments: vec![],
        },
    );
    let program = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("main")],
        span: pace_span::Span::DUMMY,
    };
    let mut lowerer = LoweringContext::new();
    let hir = lowerer.lower_program(program).expect("HIR lowering failed");
    let mut tc = TypeChecker::new();
    tc.check_program(&hir)
        .expect("Unit and Never should typecheck");
}

#[test]
fn test_closure_inferred_return_null_then_value() {
    let source = "
        fn main() {
            let f = (cond: bool) => {
                if cond {
                    return null
                }
                return 42
            }
            let g: int = f(false) ?? -1
            println(g)
        }
    ";
    let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
    let mut parser = Parser::new(lexer);
    let (ast, diags, _) = parser.parse_program();
    assert!(diags.is_empty(), "Parse errors: {:?}", diags);

    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("main"),
        pace_ast::Module {
            name: pace_span::intern("main"),
            file_id: pace_span::FileId::DUMMY,
            declarations: ast,
            comments: vec![],
        },
    );
    let program = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("main")],
        span: pace_span::Span::DUMMY,
    };
    let mut lowerer = LoweringContext::new();
    let hir = lowerer.lower_program(program).expect("HIR lowering failed");
    let mut tc = TypeChecker::new();
    tc.check_program(&hir)
        .expect("Unannotated closure returning null then int should typecheck");
}

#[test]
fn test_optional_collection_literal_promotion() {
    let source = "
        fn main() {
            let xs: List<int?> = [0, 1]
            var bs: List<bool?> = [false, true]
            let m: Map<string, int?> = {\"z\": 0}
            println(xs.len + bs.len + m.len)
        }
    ";
    let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
    let mut parser = Parser::new(lexer);
    let (ast, diags, _) = parser.parse_program();
    assert!(diags.is_empty(), "Parse errors: {:?}", diags);

    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("main"),
        pace_ast::Module {
            name: pace_span::intern("main"),
            file_id: pace_span::FileId::DUMMY,
            declarations: ast,
            comments: vec![],
        },
    );
    let program = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("main")],
        span: pace_span::Span::DUMMY,
    };
    let mut lowerer = LoweringContext::new();
    let hir = lowerer.lower_program(program).expect("HIR lowering failed");
    let mut tc = TypeChecker::new();
    tc.check_program(&hir)
        .expect("Non-empty List<T?> and Map<K, T?> literals should promote T to T?");
}

#[test]
fn test_init_definite_assignment_and_static_override_errors() {
    let check = |source: &str| {
        let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
        let mut parser = Parser::new(lexer);
        let (ast, diags, _) = parser.parse_program();
        assert!(diags.is_empty(), "Parse errors: {:?}", diags);
        let mut modules = std::collections::BTreeMap::new();
        modules.insert(
            pace_span::intern("main"),
            pace_ast::Module {
                name: pace_span::intern("main"),
                file_id: pace_span::FileId::DUMMY,
                declarations: ast,
                comments: vec![],
            },
        );
        let program = pace_ast::Program {
            modules,
            module_order: vec![pace_span::intern("main")],
            span: pace_span::Span::DUMMY,
        };
        let mut lowerer = LoweringContext::new();
        let hir = lowerer.lower_program(program).expect("HIR lowering failed");
        let mut tc = TypeChecker::new();
        tc.check_program(&hir)
    };

    let init_err = check("class Bad { x: int y: int fn init() { self.x = 1 } } fn main() {}")
        .expect_err("Missing field in init should fail");
    assert!(
        init_err.contains("Definite assignment error"),
        "got: {init_err}"
    );

    let trait_sig_err = check("trait Greeter { fn greet(name: string) -> string } class BadUser with Greeter { fn greet(x: int) -> string { return \"hi\" } } fn main() {}")
        .expect_err("Mismatched trait method signature should fail");
    assert!(
        trait_sig_err.contains("does not match signature in trait"),
        "got: {trait_sig_err}"
    );
}

#[test]
fn test_call_op_cond_and_wildcard_type_checks() {
    let check = |source: &str| {
        let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
        let mut parser = Parser::new(lexer);
        let (ast, diags, _) = parser.parse_program();
        assert!(diags.is_empty(), "Parse errors: {:?}", diags);
        let mut modules = std::collections::BTreeMap::new();
        modules.insert(
            pace_span::intern("main"),
            pace_ast::Module {
                name: pace_span::intern("main"),
                file_id: pace_span::FileId::DUMMY,
                declarations: ast,
                comments: vec![],
            },
        );
        let program = pace_ast::Program {
            modules,
            module_order: vec![pace_span::intern("main")],
            span: pace_span::Span::DUMMY,
        };
        let mut lowerer = LoweringContext::new();
        let hir = lowerer.lower_program(program).expect("HIR lowering failed");
        let mut tc = TypeChecker::new();
        tc.check_program(&hir)
    };

    assert!(check("fn f(x: int) -> int { return x } fn main() { f(\"bad\") }").is_err());
    assert!(check("fn main() { let x = \"a\" == 1 }").is_err());
    assert!(check("fn main() { let x = 1 && true }").is_err());
    assert!(check("fn main() { if 42 {} }").is_err());
    assert!(check("fn main() { while \"no\" {} }").is_err());
    check(
        "fn main() { let m: Map<string, int?> = {\"a\": 1} let v: int? = m[\"a\"] let x = v ?? 0 }",
    )
    .expect("Map<string, int?> indexing should not double-wrap into int??");

    // Wildcard-imported type used in function signature
    let lexer_b = Lexer::new("export struct Foo { x: int }", pace_span::FileId::DUMMY);
    let (ast_b, _, _) = Parser::new(lexer_b).parse_program();
    let lexer_a = Lexer::new(
        "import mod_b { * } fn make(f: Foo) -> int { return f.x } fn main() {}",
        pace_span::FileId::DUMMY,
    );
    let (ast_a, _, _) = Parser::new(lexer_a).parse_program();
    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("mod_b"),
        pace_ast::Module {
            name: pace_span::intern("mod_b"),
            file_id: pace_span::FileId::DUMMY,
            declarations: ast_b,
            comments: vec![],
        },
    );
    modules.insert(
        pace_span::intern("mod_a"),
        pace_ast::Module {
            name: pace_span::intern("mod_a"),
            file_id: pace_span::FileId::DUMMY,
            declarations: ast_a,
            comments: vec![],
        },
    );
    let program = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("mod_b"), pace_span::intern("mod_a")],
        span: pace_span::Span::DUMMY,
    };
    let hir = LoweringContext::new().lower_program(program).unwrap();
    TypeChecker::new()
        .check_program(&hir)
        .expect("Wildcard-imported type should be visible in function signatures");
}

#[test]
fn test_unused_and_naming_diagnostic_exact_name_spans() {
    let src = concat!(
        "async fn testActor() -> Unit {}\n",
        "async fn bad_name(UnusedParam: int) {}\n",
        "fn main() {\n",
        "    let Unused_Let = 1\n",
        "    var Unused_Var = 2\n",
        "}\n",
    );
    let lexer = Lexer::new(src, pace_span::FileId::DUMMY);
    let (ast, _, _) = Parser::new(lexer).parse_program();
    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("main"),
        pace_ast::Module {
            name: pace_span::intern("main"),
            file_id: pace_span::FileId::DUMMY,
            declarations: ast,
            comments: vec![],
        },
    );
    let program = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("main")],
        span: pace_span::Span::DUMMY,
    };
    let hir = LoweringContext::new().lower_program(program).unwrap();
    let mut tc = TypeChecker::new();
    tc.check_program(&hir).expect("typecheck should succeed");

    let slice = |d: &pace_errors::Diagnostic| -> &str {
        let sp = d.span.expect("diagnostic should have span");
        &src[sp.start as usize..sp.end as usize]
    };

    let unused_actor = tc
        .reporter
        .diagnostics
        .iter()
        .find(|d| d.message.contains("`testActor`"))
        .expect("expected unused warning for testActor");
    assert_eq!(slice(unused_actor), "testActor");

    let bad_name_snake = tc
        .reporter
        .diagnostics
        .iter()
        .find(|d| {
            d.code == Some(pace_errors::ErrorCode::SnakeCaseName)
                && d.message.contains("'bad_name'")
        })
        .expect("expected snake_case warning for bad_name");
    assert_eq!(slice(bad_name_snake), "bad_name");

    let bad_name_unused = tc
        .reporter
        .diagnostics
        .iter()
        .find(|d| d.message.contains("`bad_name`"))
        .expect("expected unused warning for bad_name");
    assert_eq!(slice(bad_name_unused), "bad_name");

    let unused_param = tc
        .reporter
        .diagnostics
        .iter()
        .find(|d| d.message.contains("`UnusedParam`"))
        .expect("expected unused warning for UnusedParam");
    assert_eq!(slice(unused_param), "UnusedParam");

    let unused_let = tc
        .reporter
        .diagnostics
        .iter()
        .find(|d| d.message.contains("`Unused_Let`"))
        .expect("expected unused warning for Unused_Let");
    assert_eq!(slice(unused_let), "Unused_Let");

    let unused_var = tc
        .reporter
        .diagnostics
        .iter()
        .find(|d| d.message.contains("`Unused_Var`"))
        .expect("expected unused warning for Unused_Var");
    assert_eq!(slice(unused_var), "Unused_Var");
}

#[test]
fn test_library_exports_exempt_but_private_and_locals_still_warn() {
    let src = concat!(
        "export fn add(a: int, b: int) -> int { return a + b }\n",
        "export fn greet(unused_param: int) {\n",
        "    let dead_local = 1\n",
        "}\n",
        "fn unused_priv() {}\n",
    );
    let lexer = Lexer::new(src, pace_span::FileId::DUMMY);
    let (ast, _, _) = Parser::new(lexer).parse_program();
    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("lib"),
        pace_ast::Module {
            name: pace_span::intern("lib"),
            file_id: pace_span::FileId::DUMMY,
            declarations: ast,
            comments: vec![],
        },
    );
    let program = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("lib")],
        span: pace_span::Span::DUMMY,
    };
    let hir = LoweringContext::new().lower_program(program).unwrap();
    let mut tc = TypeChecker::new();
    tc.is_lib = true;
    tc.check_program(&hir)
        .expect("library typecheck should succeed");

    let unused_msgs: Vec<&str> = tc
        .reporter
        .diagnostics
        .iter()
        .filter(|d| d.code == Some(pace_errors::ErrorCode::UnusedVariable))
        .map(|d| d.message.as_str())
        .collect();
    assert!(
        !unused_msgs
            .iter()
            .any(|m| m.contains("`add`") || m.contains("`greet`")),
        "exported library functions must not warn unused: {:?}",
        unused_msgs
    );
    assert!(
        unused_msgs.iter().any(|m| m.contains("`unused_priv`")),
        "private helper in library should still warn: {:?}",
        unused_msgs
    );
    assert!(
        unused_msgs.iter().any(|m| m.contains("`unused_param`")),
        "unused param in library should still warn: {:?}",
        unused_msgs
    );
    assert!(
        unused_msgs.iter().any(|m| m.contains("`dead_local`")),
        "unused local in library should still warn: {:?}",
        unused_msgs
    );
}

#[test]
fn test_cross_module_generic_and_normal_calls_not_unused() {
    let helpers_src = concat!(
        "export fn identity<T>(x: T) -> T { return x }\n",
        "export fn greet() -> int { return 7 }\n",
        "fn actually_unused() {}\n",
    );
    let main_src = concat!(
        "import helpers\n",
        "fn main() {\n",
        "    let a = identity<int>(1)\n",
        "    let b = identity(2)\n",
        "    let c = greet()\n",
        "    println(a + b + c)\n",
        "}\n",
    );
    let (ast_h, _, _) =
        Parser::new(Lexer::new(helpers_src, pace_span::FileId::DUMMY)).parse_program();
    let (ast_m, _, _) = Parser::new(Lexer::new(main_src, pace_span::FileId::DUMMY)).parse_program();
    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("helpers"),
        pace_ast::Module {
            name: pace_span::intern("helpers"),
            file_id: pace_span::FileId::DUMMY,
            declarations: ast_h,
            comments: vec![],
        },
    );
    modules.insert(
        pace_span::intern("main"),
        pace_ast::Module {
            name: pace_span::intern("main"),
            file_id: pace_span::FileId::DUMMY,
            declarations: ast_m,
            comments: vec![],
        },
    );
    let program = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("helpers"), pace_span::intern("main")],
        span: pace_span::Span::DUMMY,
    };
    let hir = LoweringContext::new().lower_program(program).unwrap();
    let mut tc = TypeChecker::new();
    tc.check_program(&hir).expect("typecheck should succeed");

    let unused_msgs: Vec<&str> = tc
        .reporter
        .diagnostics
        .iter()
        .filter(|d| d.code == Some(pace_errors::ErrorCode::UnusedVariable))
        .map(|d| d.message.as_str())
        .collect();
    assert!(
        !unused_msgs
            .iter()
            .any(|m| m.contains("identity") || m.contains("`greet`")),
        "cross-module called functions must not warn unused: {:?}",
        unused_msgs
    );
    assert!(
        unused_msgs.iter().any(|m| m.contains("`actually_unused`")),
        "uncalled function should still warn unused: {:?}",
        unused_msgs
    );
}

#[test]
fn test_collection_abi_constructor_and_closure_checks() {
    let check_src = |source: &str| -> Result<(), String> {
        let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
        let mut parser = Parser::new(lexer);
        let (ast, diags, _) = parser.parse_program();
        assert!(diags.is_empty(), "Parse errors: {:?}", diags);
        let mut modules = std::collections::BTreeMap::new();
        modules.insert(
            pace_span::intern("main"),
            pace_ast::Module {
                name: pace_span::intern("main"),
                file_id: pace_span::FileId::DUMMY,
                declarations: ast,
                comments: vec![],
            },
        );
        let program = pace_ast::Program {
            modules,
            module_order: vec![pace_span::intern("main")],
            span: pace_span::Span::DUMMY,
        };
        let mut lowerer = LoweringContext::new();
        let hir = lowerer.lower_program(program).unwrap();
        let mut tc = TypeChecker::new();
        tc.check_program(&hir)
    };

    // Valid collection uses
    assert!(
        check_src(
            "fn main() {\n    let xs: List<string> = [\"a\", \"b\"]\n    let _ = xs.join(\",\")\n    let _ = [1, 2].map((x: int) -> int => x + 1)\n    let _ = [1, 2].reduce(0, (acc: int, x: int) -> int => acc + x)\n}\n"
        )
        .is_ok()
    );

    // Restricted List.join(sep)
    assert!(check_src("fn main() {\n    let _ = [1, 2].join(\",\")\n}\n").is_err());

    // Unsupported Map/Set/List key & element types
    assert!(
        check_src(
            "struct Pt { x: int }\nfn main() {\n    let _: Map<Pt, int> = Map<Pt, int>()\n}\n"
        )
        .is_err()
    );
    assert!(check_src("fn main() {\n    let _: Set<bool> = Set<bool>()\n}\n").is_ok());
    assert!(
        check_src("struct Pt { x: int }\nfn main() {\n    let xs: List<Pt> = [Pt(x: 1)]\n    let _ = xs.contains(Pt(x: 1))\n}\n").is_err()
    );

    // Constructor argument validation
    assert!(check_src("fn main() {\n    let _ = List<int>(1)\n}\n").is_err());
    assert!(check_src("fn main() {\n    let _ = Map<string, int>(1)\n}\n").is_err());
    assert!(check_src("fn main() {\n    let _ = Set<int>(1)\n}\n").is_err());
    assert!(check_src("fn main() {\n    let _ = StringBuilder(\"abc\")\n}\n").is_err());

    // Closure parameter / return checks on map & reduce
    assert!(
        check_src("fn main() {\n    let _ = [1, 2].map((s: string) -> string => s)\n}\n").is_err()
    );
    assert!(
        check_src(
            "fn main() {\n    let _ = [1, 2].reduce(0, (acc: string, x: int) -> int => x)\n}\n"
        )
        .is_err()
    );
}

#[test]
fn test_catch_must_use_result_and_ok_error_inference() {
    let check_with_diags = |src: &str| {
        let lexer = Lexer::new(src, pace_span::FileId::DUMMY);
        let mut parser = Parser::new(lexer);
        let (ast, parse_diags, _) = parser.parse_program();
        assert!(parse_diags.is_empty(), "Parse errors: {:?}", parse_diags);
        let mut modules = std::collections::BTreeMap::new();
        modules.insert(
            pace_span::intern("main"),
            pace_ast::Module {
                name: pace_span::intern("main"),
                file_id: pace_span::FileId::DUMMY,
                declarations: ast,
                comments: vec![],
            },
        );
        let program = pace_ast::Program {
            modules,
            module_order: vec![pace_span::intern("main")],
            span: pace_span::Span::DUMMY,
        };
        let mut lowerer = LoweringContext::new();
        let hir = lowerer.lower_program(program).unwrap();
        let mut tc = TypeChecker::new();
        let res = tc.check_program(&hir);
        let diags = tc.reporter.diagnostics.clone();
        (res, diags)
    };

    // Must-use Result hard error when discarded unhandled
    let (res, diags) = check_with_diags(
        "fn work() -> Result<int, string> { return ok(1) }\nfn main() {\n    work()\n}\n",
    );
    assert!(res.is_err());
    assert!(
        diags.iter().any(|d| {
            d.severity == pace_errors::Severity::Error
                && d.message.contains("Unused 'Result' value")
        }),
        "Expected unused Result error, got: {:?}",
        diags
    );

    // No warning when handled via catch or let _
    let (res2, diags2) = check_with_diags(
        "fn work() -> Result<int, string> { return ok(1) }\nfn main() {\n    let _ = work()\n    let x = work() catch => 0\n    let _ = x\n}\n",
    );
    assert!(res2.is_ok());
    assert!(
        !diags2
            .iter()
            .any(|d| d.message.contains("Unused 'Result' value")),
        "Unexpected unused Result warning: {:?}",
        diags2
    );

    // Error binding on optional T? is rejected
    let (res3, _) =
        check_with_diags("fn main() {\n    let o: int? = null\n    let _ = o catch err => 0\n}\n");
    assert!(res3.is_err());

    // Non-diverging catch block without trailing T value is rejected
    let (res4, _) = check_with_diags(
        "fn work() -> Result<int, string> { return ok(1) }\nfn main() {\n    let _ = work() catch err { let y = err }\n}\n",
    );
    assert!(res4.is_err());

    // ok(...) and error(...) inference across collections, if/else, closures, and Future<Result<...>>
    let (res5, _) = check_with_diags(
        r#"
async fn asyncWork(flag: bool) -> Future<Result<int, string>> {
if flag {
    return ok(10)
}
return error("bad")
}
fn main() {
let xs: List<Result<int, string>> = [ok(1), error("no")]
let m: Map<string, Result<int, string>> = {"a": ok(2), "b": error("nope")}
let f = (flag: bool) -> Result<int, string> => {
    if flag {
        return ok(3)
    }
    return error("fail")
}
let _ = xs
let _ = m
let _ = f(true)
}
"#,
    );
    assert!(
        res5.is_ok(),
        "Expected ok/error inference to succeed: {:?}",
        res5
    );
}

#[test]
fn test_smart_flow_narrowing_and_match_exhaustiveness() {
    let check = |src: &str| {
        let lexer = Lexer::new(src, pace_span::FileId::DUMMY);
        let mut parser = Parser::new(lexer);
        let (ast, parse_diags, _) = parser.parse_program();
        assert!(parse_diags.is_empty(), "Parse errors: {:?}", parse_diags);
        let mut modules = std::collections::BTreeMap::new();
        modules.insert(
            pace_span::intern("main"),
            pace_ast::Module {
                name: pace_span::intern("main"),
                file_id: pace_span::FileId::DUMMY,
                declarations: ast,
                comments: vec![],
            },
        );
        let program = pace_ast::Program {
            modules,
            module_order: vec![pace_span::intern("main")],
            span: pace_span::Span::DUMMY,
        };
        let mut lowerer = LoweringContext::new();
        let hir = lowerer.lower_program(program).unwrap();
        let mut tc = TypeChecker::new();
        tc.check_program(&hir)
    };

    // Valid smart narrowing patterns
    assert!(
        check(
            r#"
fn testNarrow(x: int?, s: string?, s2: string?) -> int {
if x == null {
    return 0
}
let a = x + 1
assert(s != null)
let b = s.len
let okCond = s2 != null && s2.len > 0
let orCond = s2 == null || s2.len == 0
let _ = okCond
let _ = orCond
return a + b
}
fn main() {}
"#
        )
        .is_ok()
    );

    // Reject unsafe narrowing of captured var
    assert!(
        check(
            r#"
fn main() {
var x: int? = 1
let f = () -> int => {
    x = null
    return 0
}
let _ = f()
if x != null {
    let _ = x + 1
}
}
"#
        )
        .is_err()
    );

    // Reject unsafe narrowing after var reassigned to null inside if
    assert!(
        check(
            r#"
fn main() {
var x: int? = 1
if x != null {
    x = null
    let _ = x + 1
}
}
"#
        )
        .is_err()
    );

    // Non-exhaustive Result / bool / T? / guarded match errors
    assert!(
        check(
            "fn f(r: Result<int, string>) -> int { return match r { ok(v) => v } }\nfn main() {}"
        )
        .is_err()
    );
    assert!(check("fn f(b: bool) -> int { return match b { true => 1 } }\nfn main() {}").is_err());
    assert!(check("fn f(x: int?) -> int { return match x { null => 0 } }\nfn main() {}").is_err());
    assert!(
        check("fn f(b: bool) -> int { return match b { true => 1, false if false => 0 } }\nfn main() {}")
            .is_err()
    );

    // Exhaustive match return-path analysis without trailing return
    assert!(
        check(
            r#"
fn f(b: bool) -> int {
match b {
    true => {
        return 1
    },
    false => {
        return 0
    }
}
}
fn main() {}
"#
        )
        .is_ok()
    );
}

#[test]
fn test_extern_fn_and_link_validation() {
    let check = |src: &str| {
        let lexer = Lexer::new(src, pace_span::FileId::DUMMY);
        let mut parser = Parser::new(lexer);
        let (ast, parse_diags, _) = parser.parse_program();
        assert!(parse_diags.is_empty(), "Parse errors: {:?}", parse_diags);
        let mut modules = std::collections::BTreeMap::new();
        modules.insert(
            pace_span::intern("main"),
            pace_ast::Module {
                name: pace_span::intern("main"),
                file_id: pace_span::FileId::DUMMY,
                declarations: ast,
                comments: vec![],
            },
        );
        let program = pace_ast::Program {
            modules,
            module_order: vec![pace_span::intern("main")],
            span: pace_span::Span::DUMMY,
        };
        let mut lowerer = LoweringContext::new();
        let hir = lowerer.lower_program(program).unwrap();
        let mut tc = TypeChecker::new();
        tc.check_program(&hir)
    };

    // Valid FFI types: int, float, bool, string, Ptr, FFI-safe struct, Unit return
    assert!(
        check(
            r#"
@repr(C)
struct Point {
let x: float
let y: float
}

@link("m")
extern fn c_hypot(p: Point) -> float

@link("sqlite3")
extern fn sqlite3_open(filename: string, db: Ptr) -> int

extern fn c_log(msg: string, flag: bool)

fn main() {
let p = Point(x: 3.0, y: 4.0)
unsafe {
let _d = c_hypot(p)
c_log("hi", true)
}
}
"#
        )
        .is_ok()
    );

    // Reject extern fn, unsafe fn, and Ptr.readPtr outside unsafe context
    assert!(check("extern fn c_log(msg: string)\nfn main() { c_log(\"hi\") }").is_err());
    assert!(
        check("unsafe fn danger() -> int { return 1 }\nfn main() { let _ = danger() }").is_err()
    );
    assert!(check("unsafe fn danger() -> int { return 1 }\nunsafe fn caller() -> int { return danger() }\nfn main() { let _ = unsafe { caller() } }").is_ok());
    assert!(check("fn main() { let p = Ptr.zero()\nlet _ = p.readPtr() }").is_err());

    // Typed Ptr<T>, extern const, and @repr(C)
    assert!(check("extern const C_VERSION: int\n@repr(C)\nstruct Vec2 { let x: float\nlet y: float }\nfn main() {\nlet _v = C_VERSION\nlet p = Ptr<Vec2>.zero()\nassert(p.isNull())\n}").is_ok());
    assert!(check("extern const BAD: List<int>\nfn main() {}").is_err());
    assert!(check("@repr(C)\nstruct BadRepr { let s: string }\nfn main() {}").is_err());
    assert!(check("@repr(C)\nclass BadClass { let x: int = 1 }\nfn main() {}").is_err());
    assert!(check("fn main() { let _ = Ptr<int>.alloc(1) }").is_err());
    assert!(check("fn main() { let p = Ptr<int>.zero()\nlet _ = p.read() }").is_err());
    assert!(check("fn main() { let b = Bytes()\nlet _ = b.asPtr() }").is_err());
    assert!(check("fn main() { let p = Ptr<uint8>.zero()\nlet _ = Bytes.fromPtr(p, 0) }").is_err());
    assert!(check("fn main() { let cs = \"hi\".asCStr()\nlet _ = cs.toString() }").is_err());

    // Reject non-FFI-safe parameter/return types
    assert!(check("extern fn bad_list(xs: List<int>) -> int\nfn main() {}").is_err());
    assert!(check("extern fn bad_opt(x: int?) -> int\nfn main() {}").is_err());
    assert!(
        check("class Obj { let a: int = 1 }\nextern fn bad_cls(o: Obj)\nfn main() {}").is_err()
    );
    assert!(check("extern fn bad_void_param(v: Unit)\nfn main() {}").is_err());
    assert!(check("extern fn bad_generic<T>(x: T) -> T\nfn main() {}").is_err());
    assert!(
        check("struct Named { name: string }\nextern fn bad_struct_str(n: Named)\nfn main() {}")
            .is_err()
    );

    // Reject structs without @repr(C) in extern fn or nested inside @repr(C)
    assert!(check("struct Plain { x: int }\nextern fn bad_plain(p: Plain)\nfn main() {}").is_err());
    assert!(
        check("struct Inner { x: int }\n@repr(C)\nstruct Outer { inner: Inner }\nfn main() {}")
            .is_err()
    );

    // Reject Ptr<Unit> (void*) dereference/write/offset
    assert!(check("fn main() { unsafe { let p = Ptr.zero()\nlet _ = p.read() } }").is_err());
    assert!(
        check("fn main() { unsafe { let p: Ptr<Unit> = Ptr.zero()\np.write(unit) } }").is_err()
    );
    assert!(check("fn main() { unsafe { let p = Ptr.zero()\nlet _ = p.offset(1) } }").is_err());

    // Reject FFI callbacks returning string (UAF), allow CStr return
    assert!(check("extern fn bad_cb(cb: () -> string)\nfn main() {}").is_err());
    assert!(check("extern fn ok_cb(cb: () -> CStr)\nfn main() {}").is_ok());

    // C ABI scalar types
    assert!(
        check(
            r#"
@repr(C)
struct CSigs {
    var a: c_int
    var b: c_uint
    var c: c_short
    var d: c_ushort
    var e: c_char
    var f: c_size
    var g: c_ssize
}
extern fn c_open(path: CStr, flags: c_int, mode: c_uint, sz: c_size) -> c_int
fn main() {
    let _rc: c_int = unsafe { c_open("test".asCStr(), 0, 0, 16) }
}
"#
        )
        .is_ok()
    );

    // Reject invalid @link annotations
    assert!(check("@link\nextern fn bad_link1()\nfn main() {}").is_err());
    assert!(check("@link(123)\nextern fn bad_link2()\nfn main() {}").is_err());
    assert!(check("@link(\"\")\nextern fn bad_link3()\nfn main() {}").is_err());
    assert!(check("@link(lib: \"m\")\nextern fn bad_link4()\nfn main() {}").is_err());

    // @header validation
    assert!(check("@header(\"math.h\")\nextern fn cos(x: float) -> float\nfn main() {}").is_ok());
    assert!(check("@header\nextern fn bad_hdr1()\nfn main() {}").is_err());
    assert!(check("@header(\"\")\nextern fn bad_hdr2()\nfn main() {}").is_err());
    assert!(check("@header(\"foo.h\")\nfn not_extern() {}\nfn main() {}").is_err());

    // unsafe-only addr() validation
    assert!(check("fn main() { var x = 10\nlet _p = x.addr() }").is_err());
    assert!(check("fn main() { let x = 10\nunsafe { let _p = x.addr() } }").is_err());
    assert!(check("fn main() { unsafe { let _p = (1 + 2).addr() } }").is_err());
    assert!(check("fn main() { var x = 10\nunsafe { let p: Ptr<int> = x.addr()\np.write(42) }\nassert(x == 42) }").is_ok());

    // Non-capturing C function-pointer callbacks
    assert_eq!(
        check(
            r#"
extern fn c_apply(x: int, cb: (int) -> int) -> int
fn doubleIt(n: int) -> int => n * 2
fn main() {
unsafe {
let _a = c_apply(5, doubleIt)
let _b = c_apply(5, (n: int) => n + 1)
}
}
"#
        ),
        Ok(())
    );
    // Reject capturing closure, closure variable, or non-FFI-safe callback signature
    assert!(
        check(
            r#"
extern fn c_apply(x: int, cb: (int) -> int) -> int
fn main() {
let k = 10
let _a = c_apply(5, (n: int) => n + k)
}
"#
        )
        .is_err()
    );
    assert!(
        check(
            r#"
extern fn c_apply(x: int, cb: (int) -> int) -> int
fn main() {
let f = (n: int) => n + 1
let _a = c_apply(5, f)
}
"#
        )
        .is_err()
    );
    assert!(check("extern fn bad_cb(cb: (List<int>) -> int)\nfn main() {}").is_err());
}

#[test]
fn test_type_aliases() {
    let check = |src: &str| -> Result<(), String> {
        let mut sm = pace_span::SourceMap::new();
        let fid = sm.add_file("test.pace".to_string(), src.to_string());
        let mut parser = pace_parser::Parser::new(pace_lexer::Lexer::new(src, fid));
        let (decls, diags, _) = parser.parse_program();
        if !diags.is_empty() {
            return Err("parse error".to_string());
        }
        let mut modules = std::collections::BTreeMap::new();
        let mod_name = pace_span::intern("main");
        modules.insert(
            mod_name,
            pace_ast::Module {
                name: mod_name,
                file_id: fid,
                declarations: decls,
                comments: vec![],
            },
        );
        let prog = pace_ast::Program {
            modules,
            module_order: vec![mod_name],
            span: pace_span::Span::DUMMY,
        };
        let hir = LoweringContext::new().lower_program(prog)?;
        let mut tc = TypeChecker::new();
        tc.check_program(&hir)
    };

    assert!(
        check(
            r#"
type UserId = int
type JsonMap = Map<string, Any>
type StringMap<V> = Map<string, V>
type Handler<T> = (T) -> string

fn formatId(id: UserId, h: Handler<UserId>) -> string {
return h(id)
}

fn main() {
let id: UserId = 42
let m: JsonMap = {"a": 1}
let sm: StringMap<int> = {"k": id}
let _s = formatId(sm["k"] ?? 0, (x: int) => "${x}")
let _x = m["a"]
}
"#
        )
        .is_ok()
    );

    // Cyclic alias must fail
    assert!(check("type A = B\ntype B = A\nfn main() { let _x: A = 1 }").is_err());
    // Missing generic args must fail
    assert!(check("type Boxed<T> = List<T>\nfn main() { let _x: Boxed = [] }").is_err());
    // Too many generic args must fail
    assert!(check("type UserId = int\nfn main() { let _x: UserId<int> = 1 }").is_err());
}

#[test]
fn test_module_and_import_hygiene() {
    let mut sm = pace_span::SourceMap::new();
    let used_src = "export fn usedFn() -> int => 7\nfn hiddenFn() -> int => 9";
    let unused_src = "fn neverCalled() -> int => 1";
    let main_src = r#"
import used_mod as u { usedFn }
import used_mod { usedFn as aliasedUsedFn }
import unused_mod

fn main() {
let _x = u.usedFn()
let _y = aliasedUsedFn()
}
"#;
    let f_used = sm.add_file("used_mod.pace".to_string(), used_src.to_string());
    let f_unused = sm.add_file("unused_mod.pace".to_string(), unused_src.to_string());
    let f_main = sm.add_file("main.pace".to_string(), main_src.to_string());

    let parse_mod = |name: &str, src: &str, fid: pace_span::FileId| {
        let mut p = pace_parser::Parser::new(pace_lexer::Lexer::new(src, fid));
        let (decls, diags, _) = p.parse_program();
        assert!(diags.is_empty(), "parse error in {}: {:?}", name, diags);
        pace_ast::Module {
            name: pace_span::intern(name),
            file_id: fid,
            declarations: decls,
            comments: vec![],
        }
    };

    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("used_mod"),
        parse_mod("used_mod", used_src, f_used),
    );
    modules.insert(
        pace_span::intern("unused_mod"),
        parse_mod("unused_mod", unused_src, f_unused),
    );
    modules.insert(
        pace_span::intern("main"),
        parse_mod("main", main_src, f_main),
    );
    let prog = pace_ast::Program {
        modules,
        module_order: vec![
            pace_span::intern("used_mod"),
            pace_span::intern("unused_mod"),
            pace_span::intern("main"),
        ],
        span: pace_span::Span::DUMMY,
    };
    let hir = LoweringContext::new().lower_program(prog).unwrap();
    let mut tc = TypeChecker::new();
    tc.check_program(&hir).expect("typecheck should succeed");

    assert!(
        tc.reporter
            .diagnostics
            .iter()
            .any(|d| d.code == Some(pace_errors::ErrorCode::UnusedVariable)
                && d.message.contains("unused import: `unused_mod`")),
        "expected unused import warning for unused_mod, got: {:?}",
        tc.reporter.diagnostics
    );
    assert!(
        !tc.reporter
            .diagnostics
            .iter()
            .any(|d| d.message.contains("unused import: `used_mod`")),
        "did not expect unused import warning for used_mod"
    );

    // Imperative top-level Decl::Expr in an imported library module must be rejected
    let mut sm2 = pace_span::SourceMap::new();
    let bad_lib = "println(\"side effect\")\nfn helper() -> int => 1";
    let ok_main = "import bad_lib\nfn main() { let _x = helper() }";
    let f_bad = sm2.add_file("bad_lib.pace".to_string(), bad_lib.to_string());
    let f_ok = sm2.add_file("main.pace".to_string(), ok_main.to_string());
    let mut modules2 = std::collections::BTreeMap::new();
    modules2.insert(
        pace_span::intern("bad_lib"),
        parse_mod("bad_lib", bad_lib, f_bad),
    );
    modules2.insert(pace_span::intern("main"), parse_mod("main", ok_main, f_ok));
    let prog2 = pace_ast::Program {
        modules: modules2,
        module_order: vec![pace_span::intern("bad_lib"), pace_span::intern("main")],
        span: pace_span::Span::DUMMY,
    };
    let hir2 = LoweringContext::new().lower_program(prog2).unwrap();
    let mut tc2 = TypeChecker::new();
    let _ = tc2.check_program(&hir2);
    assert!(tc2.reporter.has_errors());
    assert!(tc2.reporter.diagnostics.iter().any(|d| {
        d.message
            .contains("Top-level executable statements are not allowed")
    }));
}

#[test]
fn test_error_codes_spans_and_smart_hints() {
    let check_src = |src: &str| {
        let mut sm = pace_span::SourceMap::new();
        let fid = sm.add_file("main.pace".to_string(), src.to_string());
        let mut p = pace_parser::Parser::new(pace_lexer::Lexer::new(src, fid));
        let (decls, diags, _) = p.parse_program();
        assert!(diags.is_empty(), "parse error: {:?}", diags);
        let mut modules = std::collections::BTreeMap::new();
        modules.insert(
            pace_span::intern("main"),
            pace_ast::Module {
                name: pace_span::intern("main"),
                file_id: fid,
                declarations: decls,
                comments: vec![],
            },
        );
        let prog = pace_ast::Program {
            modules,
            module_order: vec![pace_span::intern("main")],
            span: pace_span::Span::DUMMY,
        };
        let hir = LoweringContext::new().lower_program(prog).unwrap();
        let mut tc = TypeChecker::new();
        let _ = tc.check_program(&hir);
        tc.reporter.diagnostics
    };

    // 1. Field typo suggestion ("Did you mean '...") and UnknownField (E006) + span
    let src_field = r#"
struct Point {
name: string
count: int
}
fn main() {
let p = Point(name: "a", count: 1)
let _ = p.counts
}
"#;
    let diags1 = check_src(src_field);
    let errs1: Vec<_> = diags1
        .iter()
        .filter(|d| d.severity == pace_errors::Severity::Error)
        .collect();
    assert!(!errs1.is_empty());
    assert!(
        errs1.iter().all(|d| d.span.is_some() && d.code.is_some()),
        "expected span & code on all errors: {:?}",
        errs1
    );
    assert!(
        errs1.iter().any(|d| {
            d.code == Some(pace_errors::ErrorCode::UnknownField)
                && d.hint
                    .as_deref()
                    .is_some_and(|h| h.contains("Did you mean 'count'?"))
        }),
        "expected field typo hint in {:?}",
        errs1
    );

    // 2. Smart type-mismatch hints for Result, Optional, Future
    let diags_res = check_src(
        r#"
fn getResult() -> Result<int, string> {
return ok(1)
}
fn main() {
let _a: int = getResult()
}
"#,
    );
    let errs_res: Vec<_> = diags_res
        .iter()
        .filter(|d| d.severity == pace_errors::Severity::Error)
        .collect();
    assert!(
        errs_res
            .iter()
            .all(|d| d.span.is_some() && d.code.is_some())
    );
    assert!(
        errs_res.iter().any(|d| {
            d.code == Some(pace_errors::ErrorCode::TypeMismatch)
                && d.hint
                    .as_deref()
                    .is_some_and(|h| h.contains("Use '?' to propagate the Result"))
        }),
        "expected Result hint in {:?}",
        errs_res
    );

    let diags_fut = check_src(
        r#"
async fn getFuture() -> Future<int> {
return 42
}
fn main() {
let _b: int = getFuture()
}
"#,
    );
    let errs_fut: Vec<_> = diags_fut
        .iter()
        .filter(|d| d.severity == pace_errors::Severity::Error)
        .collect();
    assert!(
        errs_fut
            .iter()
            .all(|d| d.span.is_some() && d.code.is_some())
    );
    assert!(
        errs_fut.iter().any(|d| {
            d.code == Some(pace_errors::ErrorCode::TypeMismatch)
                && d.hint
                    .as_deref()
                    .is_some_and(|h| h.contains("Use 'await' to unwrap the Future"))
        }),
        "expected Future hint in {:?}",
        errs_fut
    );

    let diags_opt = check_src(
        r#"
fn testOpt(opt: int?) {
let _c: int = opt
}
"#,
    );
    let errs_opt: Vec<_> = diags_opt
        .iter()
        .filter(|d| d.severity == pace_errors::Severity::Error)
        .collect();
    assert!(
        errs_opt
            .iter()
            .all(|d| d.span.is_some() && d.code.is_some())
    );
    assert!(
        errs_opt.iter().any(|d| {
            d.code == Some(pace_errors::ErrorCode::TypeMismatch)
                && d.hint
                    .as_deref()
                    .is_some_and(|h| h.contains("Use '?? <default>'"))
        }),
        "expected Optional hint in {:?}",
        errs_opt
    );

    // 3. UndefinedType (E009) with span
    let diags3 = check_src("fn badFn(x: NoSuchType) {}");
    let errs3: Vec<_> = diags3
        .iter()
        .filter(|d| d.severity == pace_errors::Severity::Error)
        .collect();
    assert!(!errs3.is_empty());
    assert!(errs3.iter().all(|d| d.span.is_some() && d.code.is_some()));
    assert!(
        errs3
            .iter()
            .any(|d| d.code == Some(pace_errors::ErrorCode::UndefinedType)),
        "expected UndefinedType (E009) in {:?}",
        errs3
    );
}

#[test]
fn test_reports_errors_across_multiple_functions_and_methods() {
    let src = r#"
class Worker {
    fn first() -> int {
        return "bad"
    }
    fn second() -> int {
        return true
    }
}

fn standalone() -> int {
    return "also_bad"
}

fn main() {}
"#;
    let mut sm = pace_span::SourceMap::new();
    let fid = sm.add_file("test.pace".to_string(), src.to_string());
    let mut p = Parser::new(Lexer::new(src, fid));
    let (decls, pdiags, _) = p.parse_program();
    assert!(pdiags.is_empty(), "parse error: {:?}", pdiags);
    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("main"),
        pace_ast::Module {
            name: pace_span::intern("main"),
            file_id: fid,
            declarations: decls,
            comments: vec![],
        },
    );
    let prog = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("main")],
        span: pace_span::Span::DUMMY,
    };
    let hir = LoweringContext::new().lower_program(prog).unwrap();
    let mut tc = TypeChecker::new();
    let _ = tc.check_program(&hir);
    let diags = tc.reporter.diagnostics;
    let type_errs: Vec<_> = diags
        .iter()
        .filter(|d| {
            d.severity == pace_errors::Severity::Error
                && d.code == Some(pace_errors::ErrorCode::TypeMismatch)
        })
        .collect();
    assert!(
        type_errs.len() >= 3,
        "expected errors from both class methods and standalone fn, got: {:?}",
        diags
    );
}

#[test]
fn test_rejects_mutating_immutable_struct_bindings_and_params() {
    let check_src = |src: &str| {
        let mut sm = pace_span::SourceMap::new();
        let fid = sm.add_file("test.pace".to_string(), src.to_string());
        let mut p = Parser::new(Lexer::new(src, fid));
        let (decls, pdiags, _) = p.parse_program();
        assert!(pdiags.is_empty(), "parse error: {:?}", pdiags);
        let mut modules = std::collections::BTreeMap::new();
        modules.insert(
            pace_span::intern("main"),
            pace_ast::Module {
                name: pace_span::intern("main"),
                file_id: fid,
                declarations: decls,
                comments: vec![],
            },
        );
        let prog = pace_ast::Program {
            modules,
            module_order: vec![pace_span::intern("main")],
            span: pace_span::Span::DUMMY,
        };
        let hir = LoweringContext::new().lower_program(prog).unwrap();
        let mut tc = TypeChecker::new();
        let res = tc.check_program(&hir);
        (res, tc.reporter.diagnostics)
    };

    // 1. Immutable function parameter struct field mutation
    let (res1, diags1) =
        check_src("struct Point { var x: int }\nfn f(p: Point) { p.x = 10 }\nfn main() {}\n");
    assert!(
        res1.is_err()
            || diags1
                .iter()
                .any(|d| d.code == Some(pace_errors::ErrorCode::ImmutableAssignment))
    );
    assert!(
        diags1
            .iter()
            .any(|d| d.code == Some(pace_errors::ErrorCode::ImmutableAssignment))
    );

    // 2. Nested field mutation on `let` struct binding
    let (_, diags2) = check_src(
        "struct Inner { var x: int }\nstruct Outer { var inner: Inner }\nfn main() { let o = Outer(inner: Inner(x: 1))\no.inner.x = 2 }\n",
    );
    assert!(
        diags2
            .iter()
            .any(|d| d.code == Some(pace_errors::ErrorCode::ImmutableAssignment))
    );

    // 3. Compound assignment on `let` struct binding
    let (_, diags3) =
        check_src("struct Point { var x: int }\nfn main() { let p = Point(x: 1)\np.x += 1 }\n");
    assert!(
        diags3
            .iter()
            .any(|d| d.code == Some(pace_errors::ErrorCode::ImmutableAssignment))
    );

    // 4. Mutable `var` struct binding works
    let (res4, diags4) = check_src(
        "struct Point { var x: int }\nfn main() { var p = Point(x: 1)\np.x = 2\np.x += 3 }\n",
    );
    assert!(res4.is_ok(), "unexpected error: {:?}", diags4);

    // 5. Bare struct field defaults to immutable `let`
    let (_, diags5) =
        check_src("struct BareImmut { x: int }\nfn main() { var b = BareImmut(x: 1)\nb.x = 2 }\n");
    assert!(
        diags5
            .iter()
            .any(|d| d.code == Some(pace_errors::ErrorCode::ImmutableAssignment))
    );
}

#[test]
fn test_actor_sendable_isolation() {
    let check_src = |src: &str| {
        let mut sm = pace_span::SourceMap::new();
        let fid = sm.add_file("test.pace".to_string(), src.to_string());
        let mut p = Parser::new(Lexer::new(src, fid));
        let (decls, pdiags, _) = p.parse_program();
        assert!(pdiags.is_empty(), "parse error: {:?}", pdiags);
        let mut modules = std::collections::BTreeMap::new();
        modules.insert(
            pace_span::intern("main"),
            pace_ast::Module {
                name: pace_span::intern("main"),
                file_id: fid,
                declarations: decls,
                comments: vec![],
            },
        );
        let prog = pace_ast::Program {
            modules,
            module_order: vec![pace_span::intern("main")],
            span: pace_span::Span::DUMMY,
        };
        let hir = LoweringContext::new().lower_program(prog).unwrap();
        let mut tc = TypeChecker::new();
        let res = tc.check_program(&hir);
        (res, tc.reporter.diagnostics)
    };

    // 1. Valid Sendable types: primitives, string, Sendable struct/enum, Optional, Result, actor
    let (res_ok, diags_ok) = check_src(
        r#"
struct Msg { id: int, label: string }
enum Status { Ok, Err(code: int) }
actor Peer { fn ping() -> int { return 1 } }
actor Worker {
    fn handle(m: Msg, s: Status, peer: Peer, opt: int?) -> Result<Msg, string> {
        return ok(m)
    }
}
fn main() {}
"#,
    );
    assert!(
        res_ok.is_ok(),
        "expected Sendable actor to pass, got {:?}",
        diags_ok
    );

    // 2. Reject Class parameter on actor method
    let (res_cls, diags_cls) = check_src(
        r#"
class Boxed { val: int }
actor Worker {
    fn take(b: Boxed) {}
}
fn main() {}
"#,
    );
    assert!(res_cls.is_err());
    assert!(diags_cls.iter().any(|d| d.message.contains("non-Sendable")));

    // 3. Reject List return on actor method
    let (res_list, diags_list) = check_src(
        r#"
actor Worker {
    fn items() -> List<string> { return [] }
}
fn main() {}
"#,
    );
    assert!(res_list.is_err());
    assert!(
        diags_list
            .iter()
            .any(|d| d.message.contains("non-Sendable"))
    );

    // 4. Reject Struct containing a Class on actor boundary
    let (res_nested, diags_nested) = check_src(
        r#"
class Inner { x: int }
struct Wrapper { inner: Inner }
actor Worker {
    fn take(w: Wrapper) {}
}
fn main() {}
"#,
    );
    assert!(res_nested.is_err());
    assert!(
        diags_nested
            .iter()
            .any(|d| d.message.contains("non-Sendable"))
    );

    // 5. Reject Closure parameter on actor method
    let (res_fn, diags_fn) = check_src(
        r#"
actor Worker {
    fn run(cb: (int) -> int) -> int { return cb(1) }
}
fn main() {}
"#,
    );
    assert!(res_fn.is_err());
    assert!(diags_fn.iter().any(|d| d.message.contains("non-Sendable")));

    // 6. Reject non-Sendable fields on actor (Class and List)
    let (res_field, diags_field) = check_src(
        r#"
class Bag { let x: int = 1 }
actor Worker {
    var bag: Bag
    var items: List<int> = []
}
fn main() {}
"#,
    );
    assert!(res_field.is_err());
    assert!(diags_field.iter().any(|d| {
        d.message
            .contains("Actor field 'bag' has non-Sendable type")
    }));
    assert!(diags_field.iter().any(|d| {
        d.message
            .contains("Actor field 'items' has non-Sendable type")
    }));

    // 7. Allow calling Sendable async fn from actor method
    let (res_async_ok, diags_async_ok) = check_src(
        r#"
async fn fetch(id: int) -> Future<string> { return "ok" }
actor Worker {
    fn work() -> string {
        return await fetch(1)
    }
}
fn main() {}
"#,
    );
    assert!(
        res_async_ok.is_ok(),
        "expected Sendable async call in actor to pass, got {:?}",
        diags_async_ok
    );

    // 8. Reject calling async fn with non-Sendable arg or return from actor method (and closure inside actor)
    let (res_async_arg, diags_async_arg) = check_src(
        r#"
class Bag { var x: int }
async fn takeBag(b: Bag) -> Future<int> { return b.x }
actor Worker {
    fn work() -> int {
        let b = Bag(x: 5)
        return await takeBag(b)
    }
}
fn main() {}
"#,
    );
    assert!(res_async_arg.is_err());
    assert!(
        diags_async_arg
            .iter()
            .any(|d| d.message.contains("non-Sendable"))
    );

    let (res_async_ret, diags_async_ret) = check_src(
        r#"
async fn makeList() -> Future<List<int>> { return [1, 2] }
actor Worker {
    fn work() -> int {
        let cb = () => {
            let xs = await makeList()
            return xs.length()
        }
        return cb()
    }
}
fn main() {}
"#,
    );
    assert!(res_async_ret.is_err());
    assert!(
        diags_async_ret
            .iter()
            .any(|d| d.message.contains("non-Sendable"))
    );
}

#[test]
fn test_duplicate_method_diagnostic() {
    let mut sm = pace_span::SourceMap::new();
    let src = r#"
class Foo {
    fn bar() -> int { return 1 }
    fn bar() -> int { return 2 }
}
fn main() {}
"#;
    let fid = sm.add_file("test.pace".to_string(), src.to_string());
    let mut p = Parser::new(Lexer::new(src, fid));
    let (decls, pdiags, _) = p.parse_program();
    assert!(pdiags.is_empty(), "parse error: {:?}", pdiags);
    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("main"),
        pace_ast::Module {
            name: pace_span::intern("main"),
            file_id: fid,
            declarations: decls,
            comments: vec![],
        },
    );
    let prog = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("main")],
        span: pace_span::Span::DUMMY,
    };
    let hir = LoweringContext::new().lower_program(prog).unwrap();
    let mut tc = TypeChecker::new();
    let res = tc.check_program(&hir);
    assert!(res.is_err());
    assert!(
        tc.reporter
            .diagnostics
            .iter()
            .any(|d| d.message.contains("Duplicate method 'bar'")),
        "expected duplicate method diagnostic, got {:?}",
        tc.reporter.diagnostics
    );
    assert!(
        !tc.reporter
            .diagnostics
            .iter()
            .any(|d| d.message.contains("shadows a parent method")),
        "should not report parent shadowing diagnostic: {:?}",
        tc.reporter.diagnostics
    );
}

#[test]
fn test_unused_export_and_trait_generic_import_false_positives() {
    let mut sm = pace_span::SourceMap::new();
    let traits_src = concat!(
        "export trait Printable {\n",
        "    fn show() -> string\n",
        "}\n",
        "export trait Byteable {\n",
        "    fn size() -> int\n",
        "}\n",
    );
    let helpers_src = concat!(
        "export fn unusedLibExport() -> int { return 42 }\n",
        "fn unusedLibPrivate() -> int { return 1 }\n",
    );
    let main_src = concat!(
        "import traits { Printable, Byteable }\n",
        "import helpers\n",
        "class Foo with Printable {\n",
        "    fn show() -> string { return \"foo\" }\n",
        "}\n",
        "fn wrap<T: Byteable>(x: T) -> T { return x }\n",
        "fn main() {\n",
        "    let f = Foo()\n",
        "    println(f.show())\n",
        "}\n",
    );
    let fid_t = sm.add_file("traits.pace".to_string(), traits_src.to_string());
    let fid_h = sm.add_file("helpers.pace".to_string(), helpers_src.to_string());
    let fid_m = sm.add_file("main.pace".to_string(), main_src.to_string());

    let (ast_t, _, _) = Parser::new(Lexer::new(traits_src, fid_t)).parse_program();
    let (ast_h, _, _) = Parser::new(Lexer::new(helpers_src, fid_h)).parse_program();
    let (ast_m, _, _) = Parser::new(Lexer::new(main_src, fid_m)).parse_program();

    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("traits"),
        pace_ast::Module {
            name: pace_span::intern("traits"),
            file_id: fid_t,
            declarations: ast_t,
            comments: vec![],
        },
    );
    modules.insert(
        pace_span::intern("helpers"),
        pace_ast::Module {
            name: pace_span::intern("helpers"),
            file_id: fid_h,
            declarations: ast_h,
            comments: vec![],
        },
    );
    modules.insert(
        pace_span::intern("main"),
        pace_ast::Module {
            name: pace_span::intern("main"),
            file_id: fid_m,
            declarations: ast_m,
            comments: vec![],
        },
    );
    let program = pace_ast::Program {
        modules,
        module_order: vec![
            pace_span::intern("traits"),
            pace_span::intern("helpers"),
            pace_span::intern("main"),
        ],
        span: pace_span::Span::DUMMY,
    };
    let hir = LoweringContext::new().lower_program(program).unwrap();
    let mut tc = TypeChecker::new();
    tc.is_lib = false;
    tc.check_program(&hir).expect("typecheck should succeed");

    let unused_msgs: Vec<&str> = tc
        .reporter
        .diagnostics
        .iter()
        .filter(|d| d.code == Some(pace_errors::ErrorCode::UnusedVariable))
        .map(|d| d.message.as_str())
        .collect();

    assert!(
        !unused_msgs.iter().any(|m| m.contains("unusedLibExport")),
        "exported library fn in non-entry module should not warn unused: {:?}",
        unused_msgs
    );
    assert!(
        unused_msgs.iter().any(|m| m.contains("unusedLibPrivate")),
        "private fn in non-entry module should still warn unused: {:?}",
        unused_msgs
    );
    assert!(
        !unused_msgs.iter().any(|m| m.contains("Printable")),
        "import used in `with Trait` should not warn unused: {:?}",
        unused_msgs
    );
    assert!(
        !unused_msgs.iter().any(|m| m.contains("Byteable")),
        "import used in uninstantiated generic fn bound should not warn unused: {:?}",
        unused_msgs
    );
}

#[test]
fn test_exact_width_types_ffi_and_conversions() {
    let check_src = |src: &str| {
        let mut sm = pace_span::SourceMap::new();
        let fid = sm.add_file("test.pace".to_string(), src.to_string());
        let mut p = Parser::new(Lexer::new(src, fid));
        let (decls, pdiags, _) = p.parse_program();
        assert!(pdiags.is_empty(), "parse error: {:?}", pdiags);
        let mut modules = std::collections::BTreeMap::new();
        modules.insert(
            pace_span::intern("main"),
            pace_ast::Module {
                name: pace_span::intern("main"),
                file_id: fid,
                declarations: decls,
                comments: vec![],
            },
        );
        let prog = pace_ast::Program {
            modules,
            module_order: vec![pace_span::intern("main")],
            span: pace_span::Span::DUMMY,
        };
        let hir = LoweringContext::new().lower_program(prog).unwrap();
        let mut tc = TypeChecker::new();
        let res = tc.check_program(&hir);
        (res, tc.reporter.diagnostics)
    };

    let (res_ok, diags_ok) = check_src(
        r#"
@repr(C)
struct Header {
    var magic: u32
    var version: u16
    var flags: i8
    var scale: f32
    var offset: i64
}

extern fn c_open(path: CStr, flags: i32, out: Ptr<i32>) -> i32

fn main() {
    let a: i32 = 42
    let b: u32 = a.toU32()
    let c: f32 = 1.5
    let d: f64 = c.toF64()
    let sum: i32 = a + 1
    let h = Header(magic: b, version: 1, flags: -1, scale: c, offset: 0)
    println("${sum} ${h.magic} ${d}")
}
"#,
    );
    assert!(
        res_ok.is_ok(),
        "expected exact-width types to pass, got {:?}",
        diags_ok
    );

    // Reject mixing distinct exact-width types without explicit conversion
    let (res_bad, _) = check_src(
        r#"
fn main() {
    let a: i32 = 10
    let b: u32 = a
}
"#,
    );
    assert!(res_bad.is_err());
}

#[test]
fn test_rejects_unsafe_and_extern_fn_as_first_class_values() {
    let check_src = |src: &str| {
        let mut sm = pace_span::SourceMap::new();
        let fid = sm.add_file("test.pace".to_string(), src.to_string());
        let mut p = Parser::new(Lexer::new(src, fid));
        let (decls, pdiags, _) = p.parse_program();
        assert!(pdiags.is_empty(), "parse error: {:?}", pdiags);
        let mut modules = std::collections::BTreeMap::new();
        modules.insert(
            pace_span::intern("main"),
            pace_ast::Module {
                name: pace_span::intern("main"),
                file_id: fid,
                declarations: decls,
                comments: vec![],
            },
        );
        let prog = pace_ast::Program {
            modules,
            module_order: vec![pace_span::intern("main")],
            span: pace_span::Span::DUMMY,
        };
        let hir = LoweringContext::new().lower_program(prog).unwrap();
        let mut tc = TypeChecker::new();
        let res = tc.check_program(&hir);
        (res, tc.reporter.diagnostics)
    };

    // 1. Reject assigning extern fn to a variable (even inside unsafe)
    let (res_extern, diags_extern) = check_src(
        r#"
extern fn c_abs(x: i32) -> i32
fn main() {
    unsafe {
        let f = c_abs
        let _ = f(-1)
    }
}
"#,
    );
    assert!(res_extern.is_err());
    assert!(
        diags_extern
            .iter()
            .any(|d| d.message.contains("first-class value"))
    );

    // 2. Reject passing unsafe fn as a callback
    let (res_unsafe, diags_unsafe) = check_src(
        r#"
unsafe fn raw_op(x: int) -> int { return x }
fn apply(f: (int) -> int) -> int { return f(1) }
fn main() {
    let _ = apply(raw_op)
}
"#,
    );
    assert!(res_unsafe.is_err());
    assert!(
        diags_unsafe
            .iter()
            .any(|d| d.message.contains("first-class value"))
    );

    // 3. Direct call inside unsafe still succeeds
    let (res_ok, diags_ok) = check_src(
        r#"
extern fn c_abs(x: i32) -> i32
unsafe fn raw_op(x: int) -> int { return x }
fn main() {
    unsafe {
        let _ = c_abs(-1)
        let _ = raw_op(1)
    }
}
"#,
    );
    assert!(
        res_ok.is_ok(),
        "direct unsafe/extern calls should succeed: {:?}",
        diags_ok
    );
}

#[test]
fn test_json_diagnostics_include_end_spans_and_fixes() {
    let src = "fn my_helper() -> int {\n    let unusedVal = 42\n    return 1\n}\nfn main() {}\n";
    let mut sm = pace_span::SourceMap::new();
    let fid = sm.add_file("test.pace".to_string(), src.to_string());
    let mut p = Parser::new(Lexer::new(src, fid));
    let (decls, pdiags, _) = p.parse_program();
    assert!(pdiags.is_empty(), "parse error: {:?}", pdiags);
    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("main"),
        pace_ast::Module {
            name: pace_span::intern("main"),
            file_id: fid,
            declarations: decls,
            comments: vec![],
        },
    );
    let prog = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("main")],
        span: pace_span::Span::DUMMY,
    };
    let hir = LoweringContext::new().lower_program(prog).unwrap();
    let mut tc = TypeChecker::new();
    let _ = tc.check_program(&hir);
    let json = tc.reporter.to_json(&sm);

    assert!(
        json.contains("\"end_line\":"),
        "missing end_line in JSON: {}",
        json
    );
    assert!(
        json.contains("\"end_column\":"),
        "missing end_column in JSON: {}",
        json
    );
    assert!(
        json.contains("\"replacement\":\"myHelper\""),
        "missing camelCase fix in JSON: {}",
        json
    );
    assert!(
        json.contains("\"replacement\":\"_unusedVal\""),
        "missing underscore fix in JSON: {}",
        json
    );
}

#[test]
fn test_unused_unsafe_lints() {
    let check_src = |src: &str| {
        let mut sm = pace_span::SourceMap::new();
        let fid = sm.add_file("test.pace".to_string(), src.to_string());
        let mut p = Parser::new(Lexer::new(src, fid));
        let (decls, pdiags, _) = p.parse_program();
        assert!(pdiags.is_empty(), "parse error: {:?}", pdiags);
        let mut modules = std::collections::BTreeMap::new();
        modules.insert(
            pace_span::intern("main"),
            pace_ast::Module {
                name: pace_span::intern("main"),
                file_id: fid,
                declarations: decls,
                comments: vec![],
            },
        );
        let prog = pace_ast::Program {
            modules,
            module_order: vec![pace_span::intern("main")],
            span: pace_span::Span::DUMMY,
        };
        let hir = LoweringContext::new().lower_program(prog).unwrap();
        let mut tc = TypeChecker::new();
        let res = tc.check_program(&hir);
        (res, tc.reporter.diagnostics.to_vec())
    };

    // 1. Safe operations inside `unsafe` block warn
    let (res1, diags1) = check_src(
        r#"
fn main() {
    let x = unsafe { 1 + 2 }
    assert(x == 3)
}
"#,
    );
    assert!(res1.is_ok(), "unexpected error: {:?}", diags1);
    assert!(
        diags1
            .iter()
            .any(|d| d.severity == pace_errors::Severity::Warning
                && d.message.contains("unnecessary `unsafe` block")),
        "expected unused_unsafe warning, got: {:?}",
        diags1
    );

    // 2. Nested `unsafe` block inside `unsafe fn` warns
    let (res2, diags2) = check_src(
        r#"
extern fn c_abs(x: i32) -> i32
unsafe fn helper() -> i32 {
    return unsafe { c_abs(-5) }
}
fn main() {
    let _ = unsafe { helper() }
}
"#,
    );
    assert!(res2.is_ok(), "unexpected error: {:?}", diags2);
    assert!(
        diags2
            .iter()
            .any(|d| d.severity == pace_errors::Severity::Warning
                && d.message.contains("unnecessary `unsafe` block")),
        "expected nested unused_unsafe warning, got: {:?}",
        diags2
    );

    // 3. Used `unsafe` block produces no unused_unsafe warning
    let (res3, diags3) = check_src(
        r#"
extern fn c_abs(x: i32) -> i32
fn main() {
    let _ = unsafe { c_abs(-5) }
}
"#,
    );
    assert!(res3.is_ok(), "unexpected error: {:?}", diags3);
    assert!(
        !diags3
            .iter()
            .any(|d| d.message.contains("unnecessary `unsafe` block")),
        "did not expect unused_unsafe warning, got: {:?}",
        diags3
    );
}

#[test]
fn test_link_framework_annotation() {
    let mut sm = pace_span::SourceMap::new();
    let check_src = |src: &str, sm: &mut pace_span::SourceMap| {
        let fid = sm.add_file("test_fw.pace".to_string(), src.to_string());
        let mut p = Parser::new(Lexer::new(src, fid));
        let (decls, pdiags, _) = p.parse_program();
        assert!(pdiags.is_empty(), "parse error: {:?}", pdiags);
        let mut modules = std::collections::BTreeMap::new();
        modules.insert(
            pace_span::intern("main"),
            pace_ast::Module {
                name: pace_span::intern("main"),
                file_id: fid,
                declarations: decls,
                comments: vec![],
            },
        );
        let prog = pace_ast::Program {
            modules,
            module_order: vec![pace_span::intern("main")],
            span: pace_span::Span::DUMMY,
        };
        let hir = LoweringContext::new().lower_program(prog).unwrap();
        let mut tc = TypeChecker::new();
        tc.check_program(&hir)
    };

    assert!(
        check_src(
            "@link(framework: \"CoreFoundation\")\nextern fn CFRelease(cf: Ptr)\nfn main() {}\n",
            &mut sm
        )
        .is_ok()
    );
    assert!(
        check_src(
            "@link(unknown: \"CoreFoundation\")\nextern fn CFRelease(cf: Ptr)\nfn main() {}\n",
            &mut sm
        )
        .is_err()
    );
}

#[test]
fn test_extern_block_and_cname_validation() {
    let mut sm = pace_span::SourceMap::new();
    let check_src = |src: &str, sm: &mut pace_span::SourceMap| {
        let fid = sm.add_file("test_ext_blk.pace".to_string(), src.to_string());
        let mut p = Parser::new(Lexer::new(src, fid));
        let (decls, pdiags, _) = p.parse_program();
        assert!(pdiags.is_empty(), "parse error: {:?}", pdiags);
        let mut modules = std::collections::BTreeMap::new();
        modules.insert(
            pace_span::intern("main"),
            pace_ast::Module {
                name: pace_span::intern("main"),
                file_id: fid,
                declarations: decls,
                comments: vec![],
            },
        );
        let prog = pace_ast::Program {
            modules,
            module_order: vec![pace_span::intern("main")],
            span: pace_span::Span::DUMMY,
        };
        let hir = LoweringContext::new().lower_program(prog).unwrap();
        let mut tc = TypeChecker::new();
        tc.check_program(&hir)
    };

    assert!(
        check_src(
            r#"
@link("m")
extern "C" {
    @cname("cos")
    fn c_cos(x: f64) -> f64
    const M_PI: f64
}
fn main() {
    let _v = unsafe { c_cos(M_PI) }
}
"#,
            &mut sm
        )
        .is_ok()
    );

    // @cname on non-extern fn must be rejected
    assert!(
        check_src(
            r#"
@cname("foo")
fn bar() {}
fn main() { bar() }
"#,
            &mut sm
        )
        .is_err()
    );
}

#[test]
fn test_size_of_and_align_of_intrinsics() {
    let mut sm = pace_span::SourceMap::new();
    let check_src = |src: &str, sm: &mut pace_span::SourceMap| {
        let fid = sm.add_file("test_sizeof.pace".to_string(), src.to_string());
        let mut p = Parser::new(Lexer::new(src, fid));
        let (decls, pdiags, _) = p.parse_program();
        assert!(pdiags.is_empty(), "parse error: {:?}", pdiags);
        let mut modules = std::collections::BTreeMap::new();
        modules.insert(
            pace_span::intern("main"),
            pace_ast::Module {
                name: pace_span::intern("main"),
                file_id: fid,
                declarations: decls,
                comments: vec![],
            },
        );
        let prog = pace_ast::Program {
            modules,
            module_order: vec![pace_span::intern("main")],
            span: pace_span::Span::DUMMY,
        };
        let hir = LoweringContext::new().lower_program(prog).unwrap();
        let mut tc = TypeChecker::new();
        tc.check_program(&hir)
    };

    assert!(
        check_src(
            r#"
@repr(C)
struct Pair {
    let a: i32
    let b: i64
}
fn main() {
    let s: int = sizeOf<Pair>()
    let a: int = alignOf<Pair>()
    assert(s > 0 && a > 0)
}
"#,
            &mut sm
        )
        .is_ok()
    );

    // Missing type argument must fail
    assert!(check_src("fn main() { let _ = sizeOf() }", &mut sm).is_err());
    // Extra value argument must fail
    assert!(check_src("fn main() { let _ = alignOf<int>(1) }", &mut sm).is_err());
}

#[test]
fn test_stack_out_pointer_ergonomics() {
    let mut sm = pace_span::SourceMap::new();
    let check_src = |src: &str, sm: &mut pace_span::SourceMap| {
        let fid = sm.add_file("test_outptr.pace".to_string(), src.to_string());
        let mut p = Parser::new(Lexer::new(src, fid));
        let (decls, pdiags, _) = p.parse_program();
        assert!(pdiags.is_empty(), "parse error: {:?}", pdiags);
        let mut modules = std::collections::BTreeMap::new();
        modules.insert(
            pace_span::intern("main"),
            pace_ast::Module {
                name: pace_span::intern("main"),
                file_id: fid,
                declarations: decls,
                comments: vec![],
            },
        );
        let prog = pace_ast::Program {
            modules,
            module_order: vec![pace_span::intern("main")],
            span: pace_span::Span::DUMMY,
        };
        let hir = LoweringContext::new().lower_program(prog).unwrap();
        let mut tc = TypeChecker::new();
        tc.check_program(&hir)
    };

    assert!(
        check_src(
            r#"
extern fn fill_int(out: Ptr<i32>) -> i32
extern fn fill_void(out: Ptr) -> i32
fn main() {
    var outVal: i32
    let rc = unsafe { fill_int(outVal.addr()) }
    let rc2 = unsafe { fill_void(outVal.addr()) }
    assert(rc == 0 && rc2 == 0 && outVal >= 0)
}
"#,
            &mut sm
        )
        .is_ok()
    );
}

#[test]
fn test_package_version_builtins() {
    let mut sm = pace_span::SourceMap::new();
    let check_src = |src: &str, sm: &mut pace_span::SourceMap| {
        let fid = sm.add_file("test_pkg_ver.pace".to_string(), src.to_string());
        let mut p = Parser::new(Lexer::new(src, fid));
        let (decls, pdiags, _) = p.parse_program();
        assert!(pdiags.is_empty(), "parse error: {:?}", pdiags);
        let mut modules = std::collections::BTreeMap::new();
        modules.insert(
            pace_span::intern("main"),
            pace_ast::Module {
                name: pace_span::intern("main"),
                file_id: fid,
                declarations: decls,
                comments: vec![],
            },
        );
        let prog = pace_ast::Program {
            modules,
            module_order: vec![pace_span::intern("main")],
            span: pace_span::Span::DUMMY,
        };
        let hir = LoweringContext::new().lower_program(prog).unwrap();
        let mut tc = TypeChecker::new();
        tc.check_program(&hir)
    };

    assert!(
        check_src(
            r#"
fn main() {
    let v1: string = packageVersion()
    let v2: string = PACE_PKG_VERSION
    assert(v1 == v2)
}
"#,
            &mut sm
        )
        .is_ok()
    );

    // Passing args to packageVersion() must fail
    assert!(check_src("fn main() { let _ = packageVersion(1) }", &mut sm).is_err());
}

#[test]
fn test_cross_module_generic_field_calls_private_helper() {
    let mut sm = pace_span::SourceMap::new();
    let parse_mod = |name: &str, src: &str, sm: &mut pace_span::SourceMap| {
        let fid = sm.add_file(format!("{name}.pace"), src.to_string());
        let (decls, pdiags, _) = Parser::new(Lexer::new(src, fid)).parse_program();
        assert!(pdiags.is_empty(), "parse error in {name}: {:?}", pdiags);
        pace_ast::Module {
            name: pace_span::intern(name),
            file_id: fid,
            declarations: decls,
            comments: vec![],
        }
    };

    // Module `anim` is ordered BEFORE `signal`, mirroring Pixen's bug where Pass 2
    // monomorphized Signal<float> for Tween's field before signal's helpers were registered.
    let anim_mod = parse_mod(
        "anim",
        r#"
import signal { Cell }
export class Tween {
    var value: Cell<float>
    fn init(initial: float) {
        self.value = Cell<float>(initial)
    }
}
"#,
        &mut sm,
    );
    let signal_mod = parse_mod(
        "signal",
        r#"
fn _helper() -> int {
    return 1
}
export class Cell<T> {
    var inner: T
    fn init(v: T) {
        self.inner = v
    }
    fn get() -> T {
        let _ = _helper()
        return self.inner
    }
}
"#,
        &mut sm,
    );
    let main_mod = parse_mod(
        "main",
        r#"
import anim { Tween }
fn main() {
    let tw = Tween(1.0)
    let _ = tw.value.get()
}
"#,
        &mut sm,
    );

    let mut modules = std::collections::BTreeMap::new();
    modules.insert(pace_span::intern("anim"), anim_mod);
    modules.insert(pace_span::intern("signal"), signal_mod);
    modules.insert(pace_span::intern("main"), main_mod);

    let prog = pace_ast::Program {
        modules,
        module_order: vec![
            pace_span::intern("anim"),
            pace_span::intern("signal"),
            pace_span::intern("main"),
        ],
        span: pace_span::Span::DUMMY,
    };
    let hir = LoweringContext::new().lower_program(prog).unwrap();
    let mut tc = TypeChecker::new();
    tc.check_program(&hir).expect(
        "cross-module generic field referencing defining module's private helper should succeed",
    );
}

fn check_single_module(src: &str) -> Vec<pace_errors::Diagnostic> {
    let mut sm = pace_span::SourceMap::new();
    let fid = sm.add_file("main.pace".to_string(), src.to_string());
    let mut p = pace_parser::Parser::new(pace_lexer::Lexer::new(src, fid));
    let (decls, diags, _) = p.parse_program();
    assert!(diags.is_empty(), "parse error: {:?}", diags);
    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("main"),
        pace_ast::Module {
            name: pace_span::intern("main"),
            file_id: fid,
            declarations: decls,
            comments: vec![],
        },
    );
    let prog = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("main")],
        span: pace_span::Span::DUMMY,
    };
    let hir = LoweringContext::new().lower_program(prog).unwrap();
    let mut tc = TypeChecker::new();
    let _ = tc.check_program(&hir);
    tc.reporter.diagnostics
}

#[test]
fn test_similar_method_signature_hint_on_class_and_struct() {
    let src = r#"
class App {
    fn getResult(path: string, code: int) -> bool {
        return true
    }
}

fn main() {
    let app = App()
    app.getReslt("/ok", 200)
}
"#;
    let diags = check_single_module(src);
    let has_sig_hint = diags.iter().any(|d| {
        d.hint.as_deref().is_some_and(|h| {
            h.contains("Did you mean 'getResult'?")
                && h.contains("Similar: fn getResult(")
                && h.contains("path: string")
                && h.contains("-> bool")
        })
    });
    assert!(
        has_sig_hint,
        "expected similar-signature hint, got: {:?}",
        diags
    );
}

#[test]
fn test_deprecated_warning_with_since_and_fix_suggestion() {
    let src = r#"
@deprecated("Use newAdd()", since: "0.4.0", replace: "newAdd")
fn oldAdd(a: int, b: int) -> int {
    return a + b
}

fn newAdd(a: int, b: int) -> int {
    return a + b
}

fn main() {
    let _ = oldAdd(1, 2)
}
"#;
    let diags = check_single_module(src);
    let dep_diag = diags
        .iter()
        .find(|d| d.severity == pace_errors::Severity::Warning && d.message.contains("oldAdd"))
        .expect("expected deprecation warning");
    assert!(
        dep_diag
            .message
            .contains("is deprecated since 0.4.0: Use newAdd()"),
        "unexpected message: {}",
        dep_diag.message
    );
    assert_eq!(dep_diag.hint.as_deref(), Some("Replace with 'newAdd'"));
    assert_eq!(dep_diag.fixes.len(), 1);
    assert_eq!(dep_diag.fixes[0].replacement, "newAdd");
}
