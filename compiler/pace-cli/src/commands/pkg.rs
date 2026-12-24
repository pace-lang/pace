use crate::{
    ExtraBuildOptions, LockOptions, execute_build_or_run, execute_test, fatal_exit,
    get_project_info,
};

pub async fn execute_publish(dry_run: bool, allow_dirty: bool, yes: bool) {
    println!("Verifying package build and tests before publishing...");
    if let Err(e) = execute_build_or_run(
        None,
        false,
        false,
        true,
        &[],
        LockOptions::default(),
        ExtraBuildOptions::default(),
    )
    .await
    {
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
                false,
                false,
            )
            .await
        {
            fatal_exit(format!("Pre-publish test verification failed: {}", e));
        }
    }

    if let Err(e) = pace_pkg::commands::publish_with_confirmation(dry_run, allow_dirty, yes).await {
        fatal_exit(format!("Error: {}", e));
    }
}

pub fn unwrap_pkg_result(res: Result<(), String>) {
    if let Err(e) = res {
        fatal_exit(format!("Error: {}", e));
    }
}
