use super::*;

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
