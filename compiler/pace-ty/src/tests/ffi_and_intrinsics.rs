use super::*;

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
