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
    let app_agents = fs::read_to_string(app_dir.join("AGENTS.md")).unwrap();
    assert!(app_agents.contains("src/main.pace"));
    assert!(app_agents.contains("pace doc --lang"));
    assert!(app_agents.contains("pace check --json"));
    assert!(app_agents.contains("pace test --json"));
    let app_toml = fs::read_to_string(app_dir.join("pace.toml")).unwrap();
    let expected_sdk = format!("sdk = \"{}\"", pace_pkg::resolve::default_sdk_constraint());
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
    let lib_agents = fs::read_to_string(lib_dir.join("AGENTS.md")).unwrap();
    assert!(lib_agents.contains("src/lib.pace"));
    assert!(!lib_dir.join("example/AGENTS.md").exists());
    let lib_paceignore = fs::read_to_string(lib_dir.join(".paceignore")).unwrap();
    assert!(lib_paceignore.contains("/AGENTS.md"));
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
    fs::write(init_dir.join("AGENTS.md"), "# Custom Agents\n").unwrap();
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
    assert_eq!(
        fs::read_to_string(init_dir.join("AGENTS.md")).unwrap(),
        "# Custom Agents\n"
    );
    let init_toml = fs::read_to_string(init_dir.join("pace.toml")).unwrap();
    assert!(init_toml.contains(&expected_sdk));
    assert!(init_dir.join("test/main.pace").is_file());

    // 3b. `pace context` outputs compact text and single-line JSON
    let ctx_out = run_pace(&app_dir, &["context"]);
    assert!(
        ctx_out.status.success(),
        "pace context failed: {}",
        String::from_utf8_lossy(&ctx_out.stderr)
    );
    let ctx_text = String::from_utf8_lossy(&ctx_out.stdout);
    assert!(ctx_text.contains("project: app_e2e@0.1.0 (app)"));
    assert!(ctx_text.contains("entry: src/main.pace"));
    assert!(ctx_text.contains("docs: pace doc --lang | pace doc std"));

    let ctx_json_out = run_pace(&lib_dir, &["context", "--json"]);
    assert!(ctx_json_out.status.success());
    let ctx_json = String::from_utf8_lossy(&ctx_json_out.stdout);
    assert_eq!(ctx_json.lines().count(), 1);
    assert!(ctx_json.contains("\"name\":\"lib_e2e\""));
    assert!(ctx_json.contains("\"kind\":\"lib\""));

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
        "export fn addTwo(a: int, b: int) -> int {\n    return a + b\n}\n",
    )
    .unwrap();
    fs::write(
        app_dir.join("test/math_check.pace"),
        "import helper\nfn main() {\n    assertEq<int>(addTwo(2, 3), 5)\n}\n",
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

    assert!(
        run_pace(&base, &["new", "--lib", "my_lib"])
            .status
            .success()
    );
    assert!(run_pace(&base, &["new", "my_app"]).status.success());

    let app_dir = base.join("my_app");
    assert!(
        run_pace(&app_dir, &["add", "my_lib", "--path", "../my_lib"])
            .status
            .success()
    );

    fs::write(
        app_dir.join("src/main.pace"),
        "import std.process\nfn main() {\n    for a in args() {\n        println(a)\n    }\n}\n",
    )
    .unwrap();
    fs::write(
        app_dir.join("src/extra.pace"),
        "import my_lib\nimport std.process\nfn main() {\n    println(add(20, 22))\n    for a in args() {\n        println(a)\n    }\n}\n",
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
    assert!(
        !app_dir
            .join(format!("extra{}", std::env::consts::EXE_SUFFIX))
            .exists()
    );

    // 2. `pace run src/extra.pace -- --flag hello` forwards args and does not pollute CWD
    let run_file_out = run_pace(
        &app_dir,
        &["run", "src/extra.pace", "--", "--flag", "hello"],
    );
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

#[test]
fn test_fmt_check_stdout_and_test_runner_reliability_e2e() {
    let base = std::env::temp_dir().join(format!("pace_fmt_test_e2e_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();

    let new_out = run_pace(&base, &["new", "fmtapp"]);
    assert!(new_out.status.success());
    let app_dir = base.join("fmtapp");

    // 1. `pace fmt --stdout` emits single trailing newline (no extra blank line)
    let stdout_out = run_pace(&app_dir, &["fmt", "--stdout", "src/main.pace"]);
    assert!(stdout_out.status.success());
    let formatted_stdout = String::from_utf8_lossy(&stdout_out.stdout);
    assert!(formatted_stdout.ends_with("}\n"));
    assert!(!formatted_stdout.ends_with("}\n\n"));

    // 2. Unformatted file in `test/` is caught by `pace fmt --check`, formatted by `pace fmt`, then passes `--check`
    fs::create_dir_all(app_dir.join("test")).unwrap();
    let test_file = app_dir.join("test/basic.pace");
    fs::write(&test_file, "fn main() {\nassertTrue(true)\n}\n").unwrap();
    let check_fail = run_pace(&app_dir, &["fmt", "--check"]);
    assert!(
        !check_fail.status.success(),
        "expected --check to fail on unformatted test/"
    );

    let fmt_all = run_pace(&app_dir, &["fmt"]);
    assert!(fmt_all.status.success());
    let check_ok = run_pace(&app_dir, &["fmt", "--check"]);
    assert!(
        check_ok.status.success(),
        "expected --check to pass after pace fmt"
    );

    // 3. `pace fmt` returns non-zero on parse error
    fs::write(app_dir.join("test/bad_syntax.pace"), "fn broken( {\n").unwrap();
    let fmt_err = run_pace(&app_dir, &["fmt"]);
    assert!(
        !fmt_err.status.success(),
        "expected pace fmt to fail on syntax error"
    );
    let _ = fs::remove_file(app_dir.join("test/bad_syntax.pace"));

    // 4. `pace test` auto-finalizes without finishTests() and fails on failing assertions
    fs::write(&test_file, "fn main() {\n    assertTrue(true)\n}\n").unwrap();
    let auto_pass = run_pace(&app_dir, &["test"]);
    assert!(
        auto_pass.status.success(),
        "expected pace test to pass without finishTests()"
    );
    fs::write(&test_file, "fn main() {\n    assertTrue(false)\n}\n").unwrap();
    let auto_fail = run_pace(&app_dir, &["test"]);
    assert!(
        !auto_fail.status.success(),
        "expected pace test to fail on failing assertion without finishTests()"
    );

    // 5. `pace test` fails on 0 tests (both unfiltered and filtered)
    fs::remove_dir_all(app_dir.join("test")).unwrap();
    let empty_unfiltered = run_pace(&app_dir, &["test"]);
    assert!(!empty_unfiltered.status.success());
    let empty_filtered = run_pace(&app_dir, &["test", "nonexistent_filter"]);
    assert!(!empty_filtered.status.success());

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn test_cli_bin_target_global_install_list_and_uninstall_e2e() {
    let base = std::env::temp_dir().join(format!("pace_global_install_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let pace_home = base.join("pace_home");
    let tool_dir = base.join("husk_cli");
    fs::create_dir_all(tool_dir.join("src")).unwrap();
    fs::write(
        tool_dir.join("pace.toml"),
        "[package]\nname = \"husk_cli\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[[bin]]\nname = \"pace-husk-demo\"\npath = \"src/cli.pace\"\n",
    )
    .unwrap();
    fs::write(
        tool_dir.join("src/cli.pace"),
        "fn main() {\n    println(\"husk-demo-ok\")\n}\n",
    )
    .unwrap();

    let pace = env!("CARGO_BIN_EXE_pace");

    // 1. Local `pace build` outputs build/pace-husk-demo
    let build = Command::new(pace)
        .args(["build"])
        .current_dir(&tool_dir)
        .env("PACE_HOME", &pace_home)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "build failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    let built_exe = tool_dir.join("build").join(if cfg!(windows) {
        "pace-husk-demo.exe"
    } else {
        "pace-husk-demo"
    });
    assert!(built_exe.is_file(), "expected {}", built_exe.display());

    // 2. `pace install --path <dir> --debug` installs into $PACE_HOME/bin/
    let install = Command::new(pace)
        .args(["install", "--path", tool_dir.to_str().unwrap(), "--debug"])
        .current_dir(&base)
        .env("PACE_HOME", &pace_home)
        .output()
        .unwrap();
    assert!(
        install.status.success(),
        "install failed: {}\nstdout: {}",
        String::from_utf8_lossy(&install.stderr),
        String::from_utf8_lossy(&install.stdout)
    );
    let installed_exe = pace_home.join("bin").join(if cfg!(windows) {
        "pace-husk-demo.exe"
    } else {
        "pace-husk-demo"
    });
    assert!(installed_exe.is_file());

    // 3. External subcommand forwarding finds it in $PACE_HOME/bin/
    let run_sub = Command::new(pace)
        .args(["husk-demo"])
        .current_dir(&base)
        .env("PACE_HOME", &pace_home)
        .output()
        .unwrap();
    assert!(
        run_sub.status.success(),
        "forwarding failed: {}",
        String::from_utf8_lossy(&run_sub.stderr)
    );
    assert!(String::from_utf8_lossy(&run_sub.stdout).contains("husk-demo-ok"));

    // 4. `pace install --list` shows installed package and binary
    let list = Command::new(pace)
        .args(["install", "--list"])
        .current_dir(&base)
        .env("PACE_HOME", &pace_home)
        .output()
        .unwrap();
    assert!(list.status.success());
    let list_out = String::from_utf8_lossy(&list.stdout);
    assert!(list_out.contains("husk_cli"), "list output: {}", list_out);
    assert!(
        list_out.contains("pace-husk-demo"),
        "list output: {}",
        list_out
    );

    // 5. `pace uninstall` removes binary and record
    let uninstall = Command::new(pace)
        .args(["uninstall", "husk_cli"])
        .current_dir(&base)
        .env("PACE_HOME", &pace_home)
        .output()
        .unwrap();
    assert!(
        uninstall.status.success(),
        "uninstall failed: {}",
        String::from_utf8_lossy(&uninstall.stderr)
    );
    assert!(!installed_exe.exists());

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn test_cli_workspace_check_test_build_run_and_shared_lockfile_e2e() {
    let base = std::env::temp_dir().join(format!("pace_ws_e2e_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let pace_home = base.join("pace_home");
    let ws_root = base.join("mono");
    let greet_dir = ws_root.join("packages/greet");
    let app_dir = ws_root.join("packages/app");
    fs::create_dir_all(greet_dir.join("src")).unwrap();
    fs::create_dir_all(greet_dir.join("test")).unwrap();
    fs::create_dir_all(app_dir.join("src")).unwrap();

    fs::write(
        ws_root.join("pace.toml"),
        "[workspace]\nmembers = [\"packages/*\"]\n\n[workspace.environment]\nsdk = \">=0.1.0\"\n\n[workspace.dependencies]\nws_greet = { path = \"packages/greet\" }\n",
    )
    .unwrap();
    fs::write(
        greet_dir.join("pace.toml"),
        "[package]\nname = \"ws_greet\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n",
    )
    .unwrap();
    fs::write(
        greet_dir.join("src/lib.pace"),
        "export fn greet(name: string) -> string {\n    return \"hi:${name}\"\n}\n",
    )
    .unwrap();
    fs::write(
        greet_dir.join("test/greet_test.pace"),
        "import ws_greet { greet }\n\nfn main() {\n    test(\"greet\", () => {\n        assertEq(greet(\"ws\"), \"hi:ws\")\n    })\n}\n",
    )
    .unwrap();
    fs::write(
        app_dir.join("pace.toml"),
        "[package]\nname = \"ws_app\"\nversion = \"0.1.0\"\n\n[environment]\nsdk = \">=0.1.0\"\n\n[dependencies]\nws_greet = { workspace = true }\n",
    )
    .unwrap();
    fs::write(
        app_dir.join("src/main.pace"),
        "import ws_greet { greet }\n\nfn main() {\n    println(greet(\"Pace\"))\n}\n",
    )
    .unwrap();

    let pace = env!("CARGO_BIN_EXE_pace");

    let run = |cwd: &Path, args: &[&str]| {
        Command::new(pace)
            .args(args)
            .current_dir(cwd)
            .env("PACE_HOME", &pace_home)
            .output()
            .unwrap()
    };

    // 1. `pace check` from virtual workspace root checks all members
    let chk = run(&ws_root, &["check", "--offline"]);
    assert!(
        chk.status.success(),
        "ws check failed: {}",
        String::from_utf8_lossy(&chk.stderr)
    );

    // 2. `pace test --workspace` runs member tests
    let tst = run(&ws_root, &["test", "--workspace", "--offline"]);
    assert!(
        tst.status.success(),
        "ws test failed: {}\nstdout: {}",
        String::from_utf8_lossy(&tst.stderr),
        String::from_utf8_lossy(&tst.stdout)
    );

    // 3. `pace build --workspace` creates shared root pace.lock (no per-member lockfile)
    let bld = run(&ws_root, &["build", "--workspace", "--debug", "--offline"]);
    assert!(
        bld.status.success(),
        "ws build failed: {}",
        String::from_utf8_lossy(&bld.stderr)
    );
    assert!(
        ws_root.join("pace.lock").is_file(),
        "expected shared root pace.lock"
    );
    assert!(
        !greet_dir.join("pace.lock").exists(),
        "did not expect member pace.lock in greet"
    );
    assert!(
        !app_dir.join("pace.lock").exists(),
        "did not expect member pace.lock in app"
    );

    // 4. `pace run -p ws_app` executes the binary member and prints expected output
    let r = run(&ws_root, &["run", "-p", "ws_app", "--offline"]);
    assert!(
        r.status.success(),
        "ws run failed: {}",
        String::from_utf8_lossy(&r.stderr)
    );
    assert!(
        String::from_utf8_lossy(&r.stdout).contains("hi:Pace"),
        "unexpected stdout: {}",
        String::from_utf8_lossy(&r.stdout)
    );

    // 5. Unknown `-p` member returns clear error
    let bad = run(&ws_root, &["check", "-p", "does_not_exist", "--offline"]);
    assert!(!bad.status.success());
    assert!(
        String::from_utf8_lossy(&bad.stderr).contains("not found"),
        "unexpected stderr: {}",
        String::from_utf8_lossy(&bad.stderr)
    );

    let _ = fs::remove_dir_all(&base);
}
