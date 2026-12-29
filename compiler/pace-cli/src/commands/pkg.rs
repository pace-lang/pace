use crate::{
    ExtraBuildOptions, LockOptions, execute_build_or_run, execute_test, fatal_exit,
    get_project_info,
};

pub async fn execute_publish(dry_run: bool, allow_dirty: bool, yes: bool, json: bool) {
    if !json {
        println!("Verifying package build and tests before publishing...");
    }
    if let Err(e) = execute_build_or_run(
        None,
        false,
        false,
        true,
        &[],
        LockOptions::default(),
        ExtraBuildOptions {
            json_diagnostics: json,
            ..ExtraBuildOptions::default()
        },
    )
    .await
    {
        if json {
            println!(
                "{}",
                serde_json::json!({
                    "ok": false,
                    "command": "publish",
                    "dry_run": dry_run,
                    "stage": "build",
                    "error": e,
                })
            );
            std::process::exit(1);
        }
        fatal_exit(format!("Pre-publish build verification failed: {}", e));
    }

    if let Ok((root, _)) = get_project_info() {
        let test_dir = root.join("test");
        if test_dir.is_dir()
            && let Err(e) = execute_test(
                Some(test_dir.to_string_lossy().to_string()),
                None,
                true,
                false,
                false,
                false,
                LockOptions::default(),
                json,
                false,
            )
            .await
        {
            if json {
                println!(
                    "{}",
                    serde_json::json!({
                        "ok": false,
                        "command": "publish",
                        "dry_run": dry_run,
                        "stage": "test",
                        "error": e,
                    })
                );
                std::process::exit(1);
            }
            fatal_exit(format!("Pre-publish test verification failed: {}", e));
        }
    }

    match pace_pkg::commands::publish_with_options_full(dry_run, allow_dirty, yes, json).await {
        Ok(outcome) => {
            if json {
                println!(
                    "{}",
                    serde_json::json!({
                        "ok": true,
                        "command": "publish",
                        "package": outcome.package,
                        "version": outcome.version,
                        "dry_run": outcome.dry_run,
                        "files": outcome.files,
                        "bytes": outcome.bytes,
                        "url": outcome.url,
                        "warnings": outcome.warnings,
                    })
                );
            }
        }
        Err(e) => {
            if json {
                println!(
                    "{}",
                    serde_json::json!({
                        "ok": false,
                        "command": "publish",
                        "dry_run": dry_run,
                        "error": e,
                    })
                );
                std::process::exit(1);
            }
            fatal_exit(format!("Error: {}", e));
        }
    }
}

pub fn unwrap_pkg_result(res: Result<(), String>) {
    if let Err(e) = res {
        fatal_exit(format!("Error: {}", e));
    }
}
