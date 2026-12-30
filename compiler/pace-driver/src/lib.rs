pub mod analysis;
pub mod cache;
pub mod compile;
pub mod doc;
pub mod format;
pub mod includes;
mod link;

pub use analysis::{
    ContextAnalysis, TestBatchEntry, analyze_file_in_context, analyze_test_batch,
    analyze_workspace, find_file_id_in_source_map, has_top_level_main, is_compile_fail_fixture,
    is_in_test_dir, is_test_entry_file, sanitize_module_name,
};
pub use compile::{
    BatchCompileOptions, CompileOptions, compile_and_capture, compile_file, compile_test_batch,
    parse_child_exit_code, run_binary_and_capture,
};
pub use format::{format_file, format_source};

pub(crate) use analysis::{collect_pace_files_recursive, find_std_package_root};

const RUNTIME_LIB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/libpace_rt.a.gz"));
const RUNTIME_HEADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/pace_runtime.h"));

#[cfg(test)]
use analysis::DependencyGraph;
#[cfg(test)]
use cache::*;
#[cfg(test)]
use compile::UnitHeaderHasher;
#[cfg(test)]
use pace_hir::LoweringContext;
#[cfg(test)]
use pace_ty::TypeChecker;
#[cfg(test)]
use std::fs;
#[cfg(test)]
use std::path::PathBuf;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_module_name_dots_and_hyphens() {
        assert_eq!(sanitize_module_name("destructors.test"), "destructors_test");
        assert_eq!(sanitize_module_name("my-awesome-lib"), "my_awesome_lib");
        assert_eq!(sanitize_module_name("foo.bar-baz_1"), "foo_bar_baz_1");
    }

    #[test]
    fn test_sanitize_module_name_leading_digit_and_symbols() {
        assert_eq!(sanitize_module_name("123app"), "_123app");
        assert_eq!(sanitize_module_name("@scope/pkg"), "_scope_pkg");
        assert_eq!(sanitize_module_name(""), "unknown");
    }

    #[test]
    fn test_negative_compile_error_suite() {
        let neg_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../test/negative");
        let mut files = Vec::new();
        collect_pace_files_recursive(&neg_dir, &mut files);
        assert!(
            !files.is_empty(),
            "Expected negative tests under {}",
            neg_dir.display()
        );

        let overrides = std::collections::HashMap::new();
        let deps = std::collections::HashMap::new();

        for file in files {
            let src = fs::read_to_string(&file).unwrap();
            let expected_errors: Vec<String> = src
                .lines()
                .filter_map(|line| {
                    line.trim()
                        .strip_prefix("// expect-error:")
                        .map(|s| s.trim().to_string())
                })
                .collect();
            let expected_warnings: Vec<String> = src
                .lines()
                .filter_map(|line| {
                    line.trim()
                        .strip_prefix("// expect-warning:")
                        .map(|s| s.trim().to_string())
                })
                .collect();
            assert!(
                !expected_errors.is_empty() || !expected_warnings.is_empty(),
                "Negative test {} must declare at least one `// expect-error:` or `// expect-warning:` comment",
                file.display()
            );

            let (ast, _sm, parse_diags) =
                analyze_workspace(&file, &overrides, &deps).expect("workspace parse failed");
            let mut rendered = Vec::new();
            let mut failed = false;
            for d in &parse_diags {
                if d.severity == pace_errors::Severity::Error {
                    failed = true;
                }
                rendered.push(match d.code {
                    Some(c) => format!("[{}] {}", c.as_str(), d.message),
                    None => d.message.clone(),
                });
            }

            if parse_diags.is_empty() {
                let mut lowerer = LoweringContext::new();
                match lowerer.lower_program(ast) {
                    Ok(mut hir) => {
                        let mut tc = TypeChecker::new();
                        hir.resolve_traits(&mut tc.reporter);
                        let res = tc.check_program(&hir);
                        if res.is_err() || tc.reporter.has_errors() {
                            failed = true;
                        }
                        for d in &tc.reporter.diagnostics {
                            rendered.push(match d.code {
                                Some(c) => format!("[{}] {}", c.as_str(), d.message),
                                None => d.message.clone(),
                            });
                        }
                        if let Err(err_msg) = res {
                            rendered.push(err_msg);
                        }
                    }
                    Err(err_msg) => {
                        failed = true;
                        rendered.push(err_msg);
                    }
                }
            }

            if !expected_errors.is_empty() {
                assert!(
                    failed,
                    "Negative test {} unexpectedly succeeded; diagnostics={:?}",
                    file.display(),
                    rendered
                );
            }
            let joined = rendered.join("\n");
            for exp in expected_errors.iter().chain(expected_warnings.iter()) {
                assert!(
                    joined.contains(exp.as_str()),
                    "Negative test {} missing expected error '{}'. Actual diagnostics:\n{}",
                    file.display(),
                    exp,
                    joined
                );
            }
        }
    }

    #[test]
    fn test_fmt_roundtrip_all_tests() {
        let tests_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../test");
        let mut files = Vec::new();
        for sub in ["corelib", "language", "runtime"] {
            collect_pace_files_recursive(&tests_root.join(sub), &mut files);
        }
        assert!(
            files.len() >= 30,
            "Expected test files under {}",
            tests_root.display()
        );

        for file in files {
            let src = fs::read_to_string(&file).unwrap();
            let formatted_once = format_source(&src, &file)
                .unwrap_or_else(|e| panic!("First format failed for {}: {}", file.display(), e));
            let formatted_twice = format_source(&formatted_once, &file).unwrap_or_else(|e| {
                panic!(
                    "Formatted output failed to re-parse for {}: {}",
                    file.display(),
                    e
                )
            });
            assert_eq!(
                formatted_twice,
                formatted_once,
                "pace fmt is not idempotent for {}",
                file.display()
            );
        }
    }

    #[test]
    fn test_circular_import_diagnostic() {
        let mut graph = DependencyGraph::default();
        graph.add_edge("a".to_string(), "b".to_string());
        graph.add_edge("b".to_string(), "c".to_string());
        graph.add_edge("c".to_string(), "a".to_string());
        let err = graph
            .topological_sort(&["a".to_string(), "b".to_string(), "c".to_string()])
            .unwrap_err();
        assert_eq!(err, "Circular import detected: a -> b -> c -> a");
    }

    #[test]
    fn test_selective_import_errors() {
        let dir = std::env::temp_dir().join("pace_selective_import_err_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("mod_a.pace"),
            "export fn alpha() -> int { return 1 }\nexport fn beta() -> int { return 2 }\n",
        )
        .unwrap();

        let check_err = |path: &PathBuf| -> String {
            let overrides = std::collections::HashMap::new();
            let deps = std::collections::HashMap::new();
            let (ast, _, _) = analyze_workspace(path, &overrides, &deps).unwrap();
            let mut lowerer = LoweringContext::new();
            let mut hir = lowerer.lower_program(ast).unwrap();
            let mut tc = TypeChecker::new();
            hir.resolve_traits(&mut tc.reporter);
            tc.check_program(&hir).unwrap_err()
        };

        // 1. import non-existent symbol
        let show_missing = dir.join("show_missing.pace");
        fs::write(&show_missing, "import mod_a { nope }\nfn main() {}\n").unwrap();
        let err1 = check_err(&show_missing);
        assert!(
            err1.contains("does not export symbol 'nope'"),
            "unexpected error: {}",
            err1
        );

        // 2. selective import on alias blocks excluded access
        let alias_hidden = dir.join("alias_hidden.pace");
        fs::write(
            &alias_hidden,
            "import mod_a as m { alpha }\nfn main() { let _ = m.beta() }\n",
        )
        .unwrap();
        let err2 = check_err(&alias_hidden);
        assert!(
            err2.contains("type errors") || err2.contains("not included in import filter"),
            "unexpected error: {}",
            err2
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_dir_detection_helpers_and_auto_import_collision_safety() {
        let base = std::env::temp_dir().join(format!("pace_driver_testdir_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let test_dir = base.join("test");
        let neg_dir = test_dir.join("negative");
        let src_dir = base.join("src");
        fs::create_dir_all(&neg_dir).unwrap();
        fs::create_dir_all(&src_dir).unwrap();

        let helper = test_dir.join("helper.pace");
        let entry = test_dir.join("test.pace");
        let pkg_named_entry = test_dir.join("my_pkg.pace");
        let pkg_lib = src_dir.join("lib.pace");
        let neg_file = neg_dir.join("bad.pace");
        let inline_neg = test_dir.join("inline_neg.pace");
        let src_test_named = src_dir.join("test.pace");

        fs::write(&helper, "fn helperFn() -> int { return 1 }\n").unwrap();
        fs::write(&entry, "fn main() {\n    assertEq<int>(1, 1)\n}\n").unwrap();
        fs::write(&pkg_lib, "export fn pkgVal() -> int { return 7 }\n").unwrap();
        fs::write(
            &pkg_named_entry,
            "import my_pkg\nfn main() {\n    assertEq<int>(pkgVal(), 7)\n}\n",
        )
        .unwrap();
        fs::write(&neg_file, "fn main() {}\n").unwrap();
        fs::write(&inline_neg, "// expect-error: [E001]\nfn main() {}\n").unwrap();
        fs::write(&src_test_named, "fn main() {}\n").unwrap();

        assert!(is_in_test_dir(&entry));
        assert!(is_in_test_dir(&helper));
        assert!(!is_in_test_dir(&src_test_named));

        assert!(!is_test_entry_file(&helper));
        assert!(is_test_entry_file(&entry));
        assert!(is_test_entry_file(&pkg_named_entry));
        assert!(!is_test_entry_file(&neg_file));
        assert!(!is_test_entry_file(&inline_neg));
        assert!(!is_test_entry_file(&src_test_named));

        // Verify test/test.pace auto-imports std/test without self-cycle or module collision.
        let overrides = std::collections::HashMap::new();
        let mut deps = std::collections::HashMap::new();
        deps.insert("my_pkg".to_string(), base.clone());
        let (ast_test, _sm1, diags1) = analyze_workspace(&entry, &overrides, &deps).unwrap();
        assert!(diags1.is_empty(), "unexpected diags: {:?}", diags1);
        let mut lower1 = LoweringContext::new();
        let mut hir1 = lower1.lower_program(ast_test).unwrap();
        let mut tc1 = TypeChecker::new();
        hir1.resolve_traits(&mut tc1.reporter);
        tc1.check_program(&hir1).unwrap();

        // Verify test/my_pkg.pace can import package `my_pkg` cleanly.
        let (ast_pkg, _sm2, diags2) =
            analyze_workspace(&pkg_named_entry, &overrides, &deps).unwrap();
        assert!(diags2.is_empty(), "unexpected diags: {:?}", diags2);
        let mut lower2 = LoweringContext::new();
        let mut hir2 = lower2.lower_program(ast_pkg).unwrap();
        let mut tc2 = TypeChecker::new();
        hir2.resolve_traits(&mut tc2.reporter);
        tc2.check_program(&hir2).unwrap();

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_std_namespace_prefix_and_no_collision() {
        let base = std::env::temp_dir().join(format!("pace_std_prefix_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        let main_only_std = base.join("main_bare.pace");
        fs::write(&main_only_std, "import io\nfn main() {}\n").unwrap();
        let (_ast, _sm, diags) = analyze_workspace(
            &main_only_std,
            &std::collections::HashMap::new(),
            &std::collections::HashMap::new(),
        )
        .unwrap();
        assert!(
            diags.iter().any(|d| {
                d.code == Some(pace_errors::ErrorCode::UnresolvedImport)
                    && d.span.is_some()
                    && d.hint
                        .as_deref()
                        .is_some_and(|h| h.contains("import std.io"))
            }),
            "expected spanned UnresolvedImport diagnostic with std.io hint, got: {:?}",
            diags
        );

        // Local `io.pace` coexists with `import std.io`
        fs::write(
            base.join("io.pace"),
            "export fn localIo() -> int { return 99 }\n",
        )
        .unwrap();
        let main_both = base.join("main_both.pace");
        fs::write(
            &main_both,
            "import io\nimport std.io as std_io\nfn main() {\n    let _x = localIo()\n    let _e = std_io.File.exists(\"nope\")\n}\n",
        )
        .unwrap();
        let (ast, _sm, diags) = analyze_workspace(
            &main_both,
            &std::collections::HashMap::new(),
            &std::collections::HashMap::new(),
        )
        .unwrap();
        assert!(diags.is_empty(), "unexpected diags: {:?}", diags);
        let mut lower = LoweringContext::new();
        let mut hir = lower.lower_program(ast).unwrap();
        let mut tc = TypeChecker::new();
        hir.resolve_traits(&mut tc.reporter);
        tc.check_program(&hir).unwrap();

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_multiple_unresolved_imports_all_reported_with_spans() {
        let base =
            std::env::temp_dir().join(format!("pace_multi_import_err_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        let main_path = base.join("main.pace");
        fs::write(
            &main_path,
            "import missing_one\nimport std.does_not_exist\nimport io\nfn main() {}\n",
        )
        .unwrap();

        let (_ast, _sm, diags) = analyze_workspace(
            &main_path,
            &std::collections::HashMap::new(),
            &std::collections::HashMap::new(),
        )
        .unwrap();

        let _ = fs::remove_dir_all(&base);

        let import_errs: Vec<_> = diags
            .iter()
            .filter(|d| d.code == Some(pace_errors::ErrorCode::UnresolvedImport))
            .collect();
        assert_eq!(
            import_errs.len(),
            3,
            "expected all 3 unresolved imports to be reported, got: {:?}",
            diags
        );
        assert!(import_errs.iter().all(|d| d.span.is_some()));
        assert!(import_errs[0].message.contains("missing_one"));
        assert!(import_errs[1].message.contains("std.does_not_exist"));
        assert!(
            import_errs[2]
                .hint
                .as_deref()
                .is_some_and(|h| h.contains("import std.io"))
        );
    }

    #[test]
    fn test_unit_header_hasher_transitive_closure_and_exclusions() {
        let cc = std::path::Path::new("clang");
        let base_hdr = "\
#ifndef PACE_PROGRAM_H
#define PACE_PROGRAM_H
#include \"pace_runtime.h\"
typedef struct PaceStaticString { PaceArcHeader hdr; struct PaceString str; } PaceStaticString;
struct pace_10 { struct pace_20* inner; };
struct pace_20 { long long x; };
struct __Env_99 { long long cap; };
extern long long user_global;
long long unrelated_user_fn(void);
void* pace_make_dyn_trait(void* data, const void* vtable);
#endif
";
        let changed_unrelated_hdr = base_hdr
            .replace(
                "struct __Env_99 { long long cap; };",
                "struct __Env_99 { long long cap; long long extra; };",
            )
            .replace(
                "extern long long user_global;",
                "extern long long user_global_v2;",
            )
            .replace(
                "long long unrelated_user_fn(void);",
                "long long unrelated_user_fn_v2(int x);",
            );
        let changed_transitive_hdr = base_hdr.replace(
            "struct pace_20 { long long x; };",
            "struct pace_20 { double x; };",
        );

        let unit_src = "void f(struct pace_10* p) { (void)p; }\n";
        let h_base = UnitHeaderHasher::new(base_hdr, cc, false);
        let h_unrel = UnitHeaderHasher::new(&changed_unrelated_hdr, cc, false);
        let h_trans = UnitHeaderHasher::new(&changed_transitive_hdr, cc, false);

        // Changes to __Env_*, extern globals, and unrelated fn prototypes must NOT bust unit cache.
        assert_eq!(
            h_base.hash_for_unit("mod_a", unit_src),
            h_unrel.hash_for_unit("mod_a", unit_src)
        );
        // Transitive struct change (pace_10 -> pace_20) MUST bust unit cache.
        assert_ne!(
            h_base.hash_for_unit("mod_a", unit_src),
            h_trans.hash_for_unit("mod_a", unit_src)
        );
        // Unrelated unit that does not reference pace_10/pace_20 stays unchanged.
        let other_src = "void g(void) {}\n";
        assert_eq!(
            h_base.hash_for_unit("mod_b", other_src),
            h_trans.hash_for_unit("mod_b", other_src)
        );
        // __entry always hashes the full header.
        assert_ne!(
            h_base.hash_for_unit("__entry", other_src),
            h_unrel.hash_for_unit("__entry", other_src)
        );
    }

    #[test]
    fn test_prune_obj_cache_bounds_count() {
        let base = std::env::temp_dir().join(format!("pace-prune-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        for i in 0..5 {
            fs::write(base.join(format!("u_{}.o", i)), b"1234").unwrap();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        prune_dir_lru(&base, 2, 1024 * 1024, false, None);
        let remaining = fs::read_dir(&base).unwrap().count();
        let _ = fs::remove_dir_all(&base);
        assert_eq!(remaining, 2);
    }
}
