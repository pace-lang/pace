use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn run_pace(cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pace"))
        .current_dir(cwd)
        .args(args)
        .output()
        .expect("failed to invoke pace binary")
}

#[test]
fn test_cli_new_lib_init_and_pkg_commands_e2e() {
    let base = std::env::temp_dir().join(format!("pace_cli_e2e_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();

    // 1. `pace new app_e2e` sets sdk matching installed compiler version
    let new_out = run_pace(&base, &["new", "app_e2e"]);
    assert!(
        new_out.status.success(),
        "pace new failed: {}",
        String::from_utf8_lossy(&new_out.stderr)
    );
    let app_dir = base.join("app_e2e");
    assert!(app_dir.join("test/main.pace").is_file());
    assert!(!app_dir.join("tests").exists());
    let app_toml = fs::read_to_string(app_dir.join("pace.toml")).unwrap();
    let expected_sdk = format!("sdk = \">={}\"", env!("CARGO_PKG_VERSION"));
    assert!(
        app_toml.contains(&expected_sdk),
        "Expected {} in:\n{}",
        expected_sdk,
        app_toml
    );

    // 2. `pace new --lib lib_e2e` also sets installed sdk version
    let lib_out = run_pace(&base, &["new", "--lib", "lib_e2e"]);
    assert!(
        lib_out.status.success(),
        "pace new --lib failed: {}",
        String::from_utf8_lossy(&lib_out.stderr)
    );
    let lib_dir = base.join("lib_e2e");
    assert!(lib_dir.join("test/lib.pace").is_file());
    let lib_toml = fs::read_to_string(lib_dir.join("pace.toml")).unwrap();
    assert!(
        lib_toml.contains(&expected_sdk),
        "Expected {} in lib pace.toml:\n{}",
        expected_sdk,
        lib_toml
    );

    // 3. `pace init` preserves existing files and sets sdk
    let init_dir = base.join("existing_proj");
    fs::create_dir_all(init_dir.join("src")).unwrap();
    fs::write(init_dir.join("README.md"), "# Keep Me\n").unwrap();
    fs::write(init_dir.join("src/main.pace"), "fn main() {}\n").unwrap();
    let init_out = run_pace(&init_dir, &["init"]);
    assert!(
        init_out.status.success(),
        "pace init failed: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );
    assert_eq!(
        fs::read_to_string(init_dir.join("README.md")).unwrap(),
        "# Keep Me\n"
    );
    let init_toml = fs::read_to_string(init_dir.join("pace.toml")).unwrap();
    assert!(init_toml.contains(&expected_sdk));
    assert!(init_dir.join("test/main.pace").is_file());

    // 4. `pace check` does not create/mutate pace.lock; `pace install --locked` fails without pace.lock
    let locked_fail = run_pace(&app_dir, &["install", "--locked"]);
    assert!(!locked_fail.status.success());
    let check_out = run_pace(&app_dir, &["check"]);
    assert!(
        check_out.status.success(),
        "pace check failed: {}",
        String::from_utf8_lossy(&check_out.stderr)
    );
    assert!(!app_dir.join("pace.lock").exists());

    // 5. `pace add --path ../lib_e2e` + `pace install --frozen` + `pace build` + `pace run` + `pace remove`
    let add_out = run_pace(&app_dir, &["add", "lib_e2e", "--path", "../lib_e2e"]);
    assert!(
        add_out.status.success(),
        "pace add --path failed: {}",
        String::from_utf8_lossy(&add_out.stderr)
    );
    assert!(app_dir.join("pace.lock").exists());

    let frozen_out = run_pace(&app_dir, &["install", "--frozen"]);
    assert!(
        frozen_out.status.success(),
        "pace install --frozen failed: {}",
        String::from_utf8_lossy(&frozen_out.stderr)
    );

    let run_out = run_pace(&app_dir, &["run"]);
    assert!(
        run_out.status.success(),
        "pace run failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );

    // Mutate pace.toml manually and ensure --locked fails due to drift
    fs::write(
        lib_dir.join("pace.toml"),
        lib_toml.replace("0.1.0", "0.2.0"),
    )
    .unwrap();
    let drift_fail = run_pace(&app_dir, &["install", "--locked"]);
    assert!(
        !drift_fail.status.success(),
        "install --locked should fail when path dependency version changes"
    );

    let remove_out = run_pace(&app_dir, &["remove", "lib_e2e"]);
    assert!(
        remove_out.status.success(),
        "pace remove failed: {}",
        String::from_utf8_lossy(&remove_out.stderr)
    );

    // 6. `pace test` discovers *.pace entry points inside `test/`, auto-imports std/test, and skips helpers & negative fixtures
    fs::write(
        app_dir.join("test/helper.pace"),
        "fn addTwo(a: int, b: int) -> int {\n    return a + b\n}\n",
    )
    .unwrap();
    fs::write(
        app_dir.join("test/math_check.pace"),
        "import helper\nfn main() {\n    assertEq<int>(addTwo(2, 3), 5)\n    finishTests()\n}\n",
    )
    .unwrap();
    fs::create_dir_all(app_dir.join("test/negative")).unwrap();
    fs::write(
        app_dir.join("test/negative/bad.pace"),
        "// expect-error: [E001]\nfn main() {\n    let x: int = \"bad\"\n}\n",
    )
    .unwrap();
    let test_out = run_pace(&app_dir, &["test"]);
    let test_stdout = String::from_utf8_lossy(&test_out.stdout);
    let test_stderr = String::from_utf8_lossy(&test_out.stderr);
    assert!(
        test_out.status.success(),
        "pace test failed:\nstdout:\n{}\nstderr:\n{}",
        test_stdout,
        test_stderr
    );
    assert!(test_stdout.contains("test/main.pace"));
    assert!(test_stdout.contains("test/math_check.pace"));
    assert!(!test_stdout.contains("helper.pace"));
    assert!(!test_stdout.contains("bad.pace"));

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn test_cli_run_args_build_file_and_cc_override() {
    let base = std::env::temp_dir().join(format!("pace_cli_run_args_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();

    assert!(run_pace(&base, &["new", "--lib", "my_lib"]).status.success());
    assert!(run_pace(&base, &["new", "my_app"]).status.success());

    let app_dir = base.join("my_app");
    assert!(
        run_pace(&app_dir, &["add", "my_lib", "--path", "../my_lib"])
            .status
            .success()
    );

    fs::write(
        app_dir.join("src/main.pace"),
        "import process\nfn main() {\n    for a in args() {\n        println(a)\n    }\n}\n",
    )
    .unwrap();
    fs::write(
        app_dir.join("src/extra.pace"),
        "import my_lib\nimport process\nfn main() {\n    println(add(20, 22))\n    for a in args() {\n        println(a)\n    }\n}\n",
    )
    .unwrap();

    // 1. `pace build src/extra.pace` resolves pace.toml deps and writes into build/ without polluting CWD
    let build_file_out = run_pace(&app_dir, &["build", "src/extra.pace"]);
    assert!(
        build_file_out.status.success(),
        "pace build src/extra.pace failed: {}",
        String::from_utf8_lossy(&build_file_out.stderr)
    );
    assert!(
        app_dir
            .join("build")
            .join(format!("extra{}", std::env::consts::EXE_SUFFIX))
            .is_file()
    );
    assert!(!app_dir.join("extra.c").exists());
    assert!(!app_dir.join(format!("extra{}", std::env::consts::EXE_SUFFIX)).exists());

    // 2. `pace run src/extra.pace -- --flag hello` forwards args and does not pollute CWD
    let run_file_out = run_pace(&app_dir, &["run", "src/extra.pace", "--", "--flag", "hello"]);
    let run_file_stdout = String::from_utf8_lossy(&run_file_out.stdout);
    assert!(
        run_file_out.status.success(),
        "pace run src/extra.pace failed: {}",
        String::from_utf8_lossy(&run_file_out.stderr)
    );
    assert!(run_file_stdout.contains("42"));
    assert!(run_file_stdout.contains("--flag"));
    assert!(run_file_stdout.contains("hello"));
    assert!(!app_dir.join("extra.c").exists());

    // 3. `pace run -- --pkg-arg` forwards args to package main
    let run_pkg_out = run_pace(&app_dir, &["run", "--", "--pkg-arg"]);
    let run_pkg_stdout = String::from_utf8_lossy(&run_pkg_out.stdout);
    assert!(
        run_pkg_out.status.success(),
        "pace run -- failed: {}",
        String::from_utf8_lossy(&run_pkg_out.stderr)
    );
    assert!(run_pkg_stdout.contains("--pkg-arg"));

    // 4. `CC` override is honored and missing compiler reports clear error
    let bad_cc_out = Command::new(env!("CARGO_BIN_EXE_pace"))
        .current_dir(&app_dir)
        .env("CC", "pace-nonexistent-cc-12345")
        .args(["build"])
        .output()
        .unwrap();
    assert!(!bad_cc_out.status.success());
    let bad_cc_err = String::from_utf8_lossy(&bad_cc_out.stderr);
    assert!(
        bad_cc_err.contains("pace-nonexistent-cc-12345"),
        "expected missing CC error, got: {}",
        bad_cc_err
    );

    let _ = fs::remove_dir_all(&base);
}
