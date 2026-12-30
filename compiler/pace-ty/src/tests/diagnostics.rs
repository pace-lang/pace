use super::*;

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

